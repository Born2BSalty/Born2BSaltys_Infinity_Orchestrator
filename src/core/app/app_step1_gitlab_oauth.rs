// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Deserialize;

use super::{
    GitLabAuthEvent, GitLabAuthEventKind, GitLabAuthOperation, GitLabAuthRuntime, GitLabAuthState,
    GitLabOAuthPrompt, GitLabSession, safe_gitlab_verification_uri,
};

use super::app_step2_update_gitlab_auth::{
    GitLabSessionTicket, GitLabTokenRecord, validate_secret,
};
use super::app_step2_update_gitlab_http::{
    GitLabClient, GitLabClock, GitLabTransport, SystemGitLabClock, UreqGitLabTransport,
};

const DEVICE_URL: &str = "https://gitlab.com/oauth/authorize_device";
const TOKEN_URL: &str = "https://gitlab.com/oauth/token";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const UNAVAILABLE: &str = "GitLab sign-in is unavailable in this build.";
const MAX_RESPONSE: u64 = 64 * 1024;

pub(super) fn require_client_id(client_id: Option<&str>) -> Result<&str, String> {
    client_id
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 1024 && !id.chars().any(char::is_control))
        .ok_or_else(|| UNAVAILABLE.to_string())
}

pub(super) struct GitLabOAuthRequest<'a> {
    pub(super) url: &'a str,
    pub(super) form: &'a [(&'a str, &'a str)],
}

pub(super) struct GitLabOAuthResponse {
    pub(super) status: u16,
    pub(super) body: Vec<u8>,
}

pub(super) trait GitLabOAuthTransport {
    fn post_form(&self, request: &GitLabOAuthRequest<'_>) -> Result<GitLabOAuthResponse, String>;
}

pub(super) struct UreqGitLabOAuthTransport {
    agent: ureq::Agent,
}

impl Default for UreqGitLabOAuthTransport {
    fn default() -> Self {
        Self {
            agent: crate::app::http_agent_config()
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_per_read(Some(Duration::from_secs(20)))
                .timeout_global(Some(Duration::from_secs(30)))
                .build()
                .new_agent(),
        }
    }
}

impl GitLabOAuthTransport for UreqGitLabOAuthTransport {
    fn post_form(&self, request: &GitLabOAuthRequest<'_>) -> Result<GitLabOAuthResponse, String> {
        if !matches!(request.url, DEVICE_URL | TOKEN_URL) {
            return Err("GitLab OAuth requires an approved endpoint".to_string());
        }
        let response = self
            .agent
            .post(request.url)
            .header("User-Agent", "BIO-gitlab-auth")
            .header("Accept", "application/json")
            .send_form(request.form.iter().copied())
            .map_err(|_| "GitLab authorization transport failed".to_string())?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut body)
            .map_err(|_| "GitLab authorization response could not be read".to_string())?;
        if u64::try_from(body.len()).unwrap_or(u64::MAX) > MAX_RESPONSE {
            return Err("GitLab authorization response exceeds the size limit".to_string());
        }
        Ok(GitLabOAuthResponse { status, body })
    }
}

impl GitLabAuthState {
    fn begin(&mut self, generation: u64, operation: GitLabAuthOperation) {
        self.generation = generation;
        self.running = true;
        self.failed = false;
        self.login.clear();
        self.user_code.clear();
        self.verification_uri.clear();
        self.status = match operation {
            GitLabAuthOperation::Connect => "Starting GitLab authorization...",
            GitLabAuthOperation::Restore => "Restoring GitLab account...",
            GitLabAuthOperation::Disconnect => "Disconnecting GitLab...",
        }
        .to_string();
    }

    fn apply(&mut self, event: GitLabAuthEvent) {
        if event.generation != self.generation {
            return;
        }
        match event.kind {
            GitLabAuthEventKind::Prompt(prompt) => {
                self.user_code = prompt.user_code;
                self.verification_uri = prompt.verification_uri;
                self.status = "Enter the code on GitLab to continue.".to_string();
            }
            GitLabAuthEventKind::Pending(status) => self.status = status,
            GitLabAuthEventKind::Ready(login) => {
                self.login = login;
                self.finish();
                self.status.clear();
                self.failed = false;
            }
            GitLabAuthEventKind::Disconnected => {
                self.login.clear();
                self.finish();
                self.status = "GitLab is not connected.".to_string();
                self.failed = false;
            }
            GitLabAuthEventKind::Failed(error) => {
                self.login.clear();
                self.finish();
                self.status = error;
                self.failed = true;
            }
        }
    }

    fn finish(&mut self) {
        self.running = false;
        self.user_code.clear();
        self.verification_uri.clear();
    }

    pub(crate) const fn needs_repaint(&self) -> bool {
        self.running
    }
}

#[derive(Deserialize)]
struct DeviceResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    verification_uri_complete: Option<String>,
    expires_in: u64,
    #[serde(default = "default_interval")]
    interval: u64,
}

const fn default_interval() -> u64 {
    5
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    token_type: Option<String>,
    expires_in: Option<u64>,
    created_at: Option<i64>,
    scope: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct GitLabViewer {
    username: String,
}

fn parse_response<T: serde::de::DeserializeOwned>(
    response: &GitLabOAuthResponse,
) -> Result<T, String> {
    if u64::try_from(response.body.len()).unwrap_or(u64::MAX) > MAX_RESPONSE {
        return Err("GitLab authorization response exceeds the size limit".to_string());
    }
    serde_json::from_slice(&response.body)
        .map_err(|_| "GitLab authorization response is malformed".to_string())
}

fn check_active<C: GitLabClock>(clock: &C, ticket: &GitLabSessionTicket) -> Result<(), String> {
    if ticket.cancelled() || clock.cancelled() {
        return Err("GitLab authorization canceled".to_string());
    }
    Ok(())
}

fn token_record<C: GitLabClock>(
    parsed: TokenResponse,
    clock: &C,
    client_id: &str,
) -> Result<GitLabTokenRecord, String> {
    if parsed.error.is_some() {
        return Err("GitLab authorization was rejected; reconnect".to_string());
    }
    if !parsed
        .token_type
        .as_deref()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("bearer"))
    {
        return Err("GitLab authorization returned an unsupported token type".to_string());
    }
    if let Some(scope) = &parsed.scope
        && !scope.split_whitespace().any(|value| value == "read_api")
    {
        return Err("GitLab authorization did not grant the required read access".to_string());
    }
    let issued_at = parsed.created_at.unwrap_or_else(|| clock.now_unix());
    let lifetime = parsed
        .expires_in
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .ok_or_else(|| "GitLab authorization expiry is missing or invalid".to_string())?;
    let record = GitLabTokenRecord {
        version: 1,
        access_token: parsed
            .access_token
            .ok_or_else(|| "GitLab authorization returned no access token".to_string())?,
        refresh_token: parsed.refresh_token,
        issued_at,
        expires_at: issued_at
            .checked_add(lifetime)
            .ok_or_else(|| "GitLab authorization expiry is invalid".to_string())?,
        client_id: client_id.to_string(),
    };
    record.validate(client_id)?;
    if record.expires_at <= clock.now_unix() || issued_at > clock.now_unix().saturating_add(300) {
        return Err(
            "GitLab authorization is already expired or has an invalid issue time".to_string(),
        );
    }
    Ok(record)
}

pub(super) fn validate_gitlab_identity<A: GitLabTransport, C: GitLabClock>(
    api: &A,
    clock: &C,
    ticket: &GitLabSessionTicket,
    token: &str,
) -> Result<String, String> {
    check_active(clock, ticket)?;
    let viewer: GitLabViewer = GitLabClient::new(api, clock, Some(token))?
        .get_json("/user")
        .map_err(|_| "GitLab account validation failed; reconnect".to_string())?;
    check_active(clock, ticket)?;
    let login = viewer.username.trim();
    if login.is_empty() || login.len() > 255 || login.chars().any(char::is_control) {
        return Err("GitLab authenticated user is missing or invalid".to_string());
    }
    Ok(login.to_string())
}

pub(super) fn refresh_gitlab_token<T: GitLabOAuthTransport, C: GitLabClock>(
    transport: &T,
    clock: &C,
    ticket: &GitLabSessionTicket,
    client_id: &str,
    refresh_token: &str,
) -> Result<GitLabTokenRecord, String> {
    check_active(clock, ticket)?;
    validate_secret(refresh_token)?;
    let response = transport
        .post_form(&GitLabOAuthRequest {
            url: TOKEN_URL,
            form: &[
                ("client_id", client_id),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
            ],
        })
        .map_err(|_| "GitLab refresh transport failed; reconnect".to_string())?;
    check_active(clock, ticket)?;
    if !(200..300).contains(&response.status) {
        return Err("GitLab refresh was rejected; reconnect".to_string());
    }
    token_record(parse_response(&response)?, clock, client_id)
}

#[derive(Deserialize)]
struct DeviceErrorResponse {
    error: String,
}

fn device_authorization_error(response: &GitLabOAuthResponse) -> String {
    let context = format!(
        "GitLab device authorization could not start (HTTP {})",
        response.status
    );
    let parsed = match parse_response::<DeviceErrorResponse>(response) {
        Ok(parsed) => parsed,
        Err(error) => return format!("{context}: {error}"),
    };
    let description = match parsed.error.as_str() {
        "invalid_scope" => {
            "The requested scope is invalid, unknown, or malformed. Check that the GitLab application allows read_api."
        }
        "invalid_client" => {
            "Client authentication failed. Check the Application ID and public client configuration."
        }
        "unauthorized_client" => {
            "The application is not authorized to use device authorization. Check its Device authorization grant setting."
        }
        "invalid_request" => {
            "The device authorization request is missing or has invalid parameters."
        }
        "unsupported_grant_type" => "GitLab does not support this authorization grant.",
        "access_denied" => "GitLab denied the device authorization request.",
        "server_error" => "GitLab could not process the authorization request. Try again later.",
        "temporarily_unavailable" => {
            "GitLab authorization is temporarily unavailable. Try again later."
        }
        _ => return format!("{context}: GitLab returned an unrecognized authorization error"),
    };
    format!("{context}: {}: {description}", parsed.error)
}

fn request_gitlab_device<T: GitLabOAuthTransport, C: GitLabClock>(
    transport: &T,
    clock: &C,
    ticket: &GitLabSessionTicket,
    client_id: &str,
) -> Result<DeviceResponse, String> {
    let response = transport
        .post_form(&GitLabOAuthRequest {
            url: DEVICE_URL,
            form: &[("client_id", client_id), ("scope", "read_api")],
        })
        .map_err(|error| match error.as_str() {
            "GitLab authorization response could not be read"
            | "GitLab authorization response exceeds the size limit" => error,
            _ => "GitLab authorization transport failed".to_string(),
        })?;
    check_active(clock, ticket)?;
    if !(200..300).contains(&response.status) {
        return Err(device_authorization_error(&response));
    }
    let device: DeviceResponse = parse_response(&response)?;
    validate_secret(&device.device_code)?;
    if device.user_code.trim().is_empty()
        || device.user_code.len() > 128
        || device.user_code.chars().any(char::is_control)
        || !safe_gitlab_verification_uri(&device.verification_uri)
        || device
            .verification_uri_complete
            .as_deref()
            .is_some_and(|uri| !safe_gitlab_verification_uri(uri))
        || device.expires_in == 0
        || device.expires_in > 3600
        || device.interval > 300
    {
        return Err("GitLab device authorization prompt is invalid".to_string());
    }
    Ok(device)
}

enum GitLabDevicePoll {
    Pending,
    SlowDown,
    Authorized(GitLabTokenRecord),
}

fn poll_gitlab_device<T: GitLabOAuthTransport, C: GitLabClock>(
    transport: &T,
    clock: &C,
    ticket: &GitLabSessionTicket,
    client_id: &str,
    device_code: &str,
    expires_at: i64,
) -> Result<GitLabDevicePoll, String> {
    let response = transport
        .post_form(&GitLabOAuthRequest {
            url: TOKEN_URL,
            form: &[
                ("client_id", client_id),
                ("device_code", device_code),
                ("grant_type", DEVICE_GRANT),
            ],
        })
        .map_err(|_| "GitLab authorization transport failed".to_string())?;
    check_active(clock, ticket)?;
    if clock.now_unix() >= expires_at {
        return Err("GitLab authorization expired; connect again".to_string());
    }
    let parsed: TokenResponse = parse_response(&response)?;
    match parsed.error.as_deref() {
        Some("authorization_pending") if response.status == 400 || response.status == 200 => {
            Ok(GitLabDevicePoll::Pending)
        }
        Some("slow_down") if response.status == 400 || response.status == 200 => {
            Ok(GitLabDevicePoll::SlowDown)
        }
        Some("access_denied") => Err("GitLab authorization was denied".to_string()),
        Some("expired_token") => Err("GitLab authorization expired; connect again".to_string()),
        Some(_) => Err("GitLab authorization was rejected".to_string()),
        None if (200..300).contains(&response.status) => {
            token_record(parsed, clock, client_id).map(GitLabDevicePoll::Authorized)
        }
        None => Err("GitLab authorization failed".to_string()),
    }
}

fn run_gitlab_device_flow<T: GitLabOAuthTransport, A: GitLabTransport, C: GitLabClock>(
    session: &GitLabSession,
    ticket: &GitLabSessionTicket,
    client_id: Option<&str>,
    transport: &T,
    api: &A,
    clock: &C,
    emit: &mut impl FnMut(GitLabAuthEvent),
) -> Result<String, String> {
    let client_id = require_client_id(client_id)?;
    check_active(clock, ticket)?;
    session.clear_store(ticket)?;
    let device = request_gitlab_device(transport, clock, ticket, client_id)?;
    let prompt = GitLabOAuthPrompt {
        user_code: device.user_code,
        verification_uri: device
            .verification_uri_complete
            .unwrap_or(device.verification_uri),
    };
    emit(GitLabAuthEvent {
        generation: ticket.generation,
        kind: GitLabAuthEventKind::Prompt(prompt),
    });
    let expires_at = clock
        .now_unix()
        .saturating_add(i64::try_from(device.expires_in).unwrap_or(3600));
    let mut interval = device.interval.max(1);
    loop {
        check_active(clock, ticket)?;
        if clock.now_unix() >= expires_at {
            return Err("GitLab authorization expired; connect again".to_string());
        }
        let remaining = u64::try_from(expires_at.saturating_sub(clock.now_unix())).unwrap_or(0);
        if !clock.wait(Duration::from_secs(interval.min(remaining))) {
            return Err("GitLab authorization canceled".to_string());
        }
        check_active(clock, ticket)?;
        if clock.now_unix() >= expires_at {
            return Err("GitLab authorization expired; connect again".to_string());
        }
        let outcome = poll_gitlab_device(
            transport,
            clock,
            ticket,
            client_id,
            &device.device_code,
            expires_at,
        )?;
        let status = match outcome {
            GitLabDevicePoll::Pending => "Waiting for GitLab authorization...",
            GitLabDevicePoll::SlowDown => {
                interval = interval.saturating_add(5).min(3600);
                "Waiting for GitLab; checking less often..."
            }
            GitLabDevicePoll::Authorized(record) => {
                let login = validate_gitlab_identity(api, clock, ticket, &record.access_token)?;
                check_active(clock, ticket)?;
                if record.expires_at <= clock.now_unix() {
                    return Err("GitLab authorization expired; reconnect".to_string());
                }
                session.commit(ticket, record, login.clone(), true)?;
                return Ok(login);
            }
        };
        emit(GitLabAuthEvent {
            generation: ticket.generation,
            kind: GitLabAuthEventKind::Pending(status.to_string()),
        });
    }
}

fn run_gitlab_auth_operation<T: GitLabOAuthTransport, A: GitLabTransport, C: GitLabClock>(
    session: &GitLabSession,
    ticket: &GitLabSessionTicket,
    operation: GitLabAuthOperation,
    client_id: &str,
    dependencies: (&T, &A, &C),
    emit: &mut impl FnMut(GitLabAuthEvent),
) -> Result<Option<String>, String> {
    let (transport, api, clock) = dependencies;
    match operation {
        GitLabAuthOperation::Connect => run_gitlab_device_flow(
            session,
            ticket,
            Some(client_id),
            transport,
            api,
            clock,
            emit,
        )
        .map(Some),
        GitLabAuthOperation::Restore => session
            .restore(ticket, Some(client_id), transport, api, clock)
            .map(|snapshot| snapshot.map(|value| value.login)),
        GitLabAuthOperation::Disconnect => session
            .clear_store(ticket)
            .and_then(|()| session.finish_empty(ticket))
            .map(|()| None),
    }
}

pub(super) struct OwnedWorker {
    ticket: GitLabSessionTicket,
    handle: JoinHandle<()>,
}

struct OwnedGitLabClock {
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

impl GitLabClock for OwnedGitLabClock {
    fn now_unix(&self) -> i64 {
        SystemGitLabClock {
            cancel: &self.cancel,
        }
        .now_unix()
    }
    fn wait(&self, duration: Duration) -> bool {
        SystemGitLabClock {
            cancel: &self.cancel,
        }
        .wait(duration)
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

impl GitLabAuthRuntime {
    pub(crate) fn start(
        &mut self,
        state: &mut GitLabAuthState,
        operation: GitLabAuthOperation,
        client_id: Option<&str>,
    ) {
        self.start_with(
            state,
            operation,
            client_id,
            UreqGitLabOAuthTransport::default(),
            UreqGitLabTransport::default(),
            |cancel| OwnedGitLabClock { cancel },
        );
    }

    fn start_with<T, A, C>(
        &mut self,
        state: &mut GitLabAuthState,
        operation: GitLabAuthOperation,
        client_id: Option<&str>,
        transport: T,
        api: A,
        make_clock: impl FnOnce(Arc<std::sync::atomic::AtomicBool>) -> C + Send + 'static,
    ) where
        T: GitLabOAuthTransport + Send + 'static,
        A: GitLabTransport + Send + 'static,
        C: GitLabClock + 'static,
    {
        let client_id = if matches!(operation, GitLabAuthOperation::Disconnect) {
            String::new()
        } else {
            match require_client_id(client_id) {
                Ok(client_id) => client_id.to_string(),
                Err(error) => {
                    state.available = false;
                    state.running = false;
                    state.failed = true;
                    state.status = error;
                    return;
                }
            }
        };
        let ticket = match self
            .session
            .begin(matches!(operation, GitLabAuthOperation::Restore))
        {
            Ok(ticket) => ticket,
            Err(error) => {
                state.running = false;
                state.failed = true;
                state.status = error;
                return;
            }
        };
        state.begin(ticket.generation, operation);
        if !matches!(operation, GitLabAuthOperation::Disconnect) {
            state.available = true;
        }
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        let session = Arc::clone(&self.session);
        let worker_ticket = ticket.clone();
        let handle = thread::spawn(move || {
            let clock = make_clock(Arc::clone(&worker_ticket.cancel));
            let mut emit = |event| {
                let _ = sender.send(event);
            };
            let result = run_gitlab_auth_operation(
                &session,
                &worker_ticket,
                operation,
                &client_id,
                (&transport, &api, &clock),
                &mut emit,
            );
            let kind = match result {
                Ok(Some(login)) => GitLabAuthEventKind::Ready(login),
                Ok(None) => GitLabAuthEventKind::Disconnected,
                Err(error) => {
                    session.fail(&worker_ticket, &error);
                    GitLabAuthEventKind::Failed(error)
                }
            };
            if session.is_current(&worker_ticket) {
                emit(GitLabAuthEvent {
                    generation: worker_ticket.generation,
                    kind,
                });
            }
        });
        self.workers.push(OwnedWorker { ticket, handle });
    }

    pub(crate) fn poll(&mut self, state: &mut GitLabAuthState) {
        let mut finished = false;
        if let Some(receiver) = &self.receiver {
            loop {
                match receiver.try_recv() {
                    Ok(event) => {
                        finished |= matches!(
                            event.kind,
                            GitLabAuthEventKind::Ready(_)
                                | GitLabAuthEventKind::Disconnected
                                | GitLabAuthEventKind::Failed(_)
                        );
                        state.apply(event);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        if state.running {
                            if let Some(worker) = self
                                .workers
                                .iter()
                                .find(|worker| worker.ticket.generation == state.generation)
                            {
                                self.session
                                    .fail(&worker.ticket, "GitLab authorization worker stopped");
                            }
                            state.apply(GitLabAuthEvent {
                                generation: state.generation,
                                kind: GitLabAuthEventKind::Failed(
                                    "GitLab authorization worker stopped".to_string(),
                                ),
                            });
                        }
                        finished = true;
                        break;
                    }
                }
            }
        }
        if finished {
            self.receiver = None;
        }
        if let Some(view) = self.session.view()
            && view.generation == state.generation
        {
            state.running = view.running && !state.failed;
            if let Some(error) = view.failure {
                state.login.clear();
                state.status = error;
                state.failed = true;
            } else if !view.running {
                state.login = view.login;
            }
        }
        let mut index = 0;
        while index < self.workers.len() {
            if self.workers[index].handle.is_finished() {
                let worker = self.workers.swap_remove(index);
                let _ = worker.handle.join();
            } else {
                index += 1;
            }
        }
    }
}

impl Drop for GitLabAuthRuntime {
    fn drop(&mut self) {
        for worker in &self.workers {
            worker.ticket.cancel.store(true, Ordering::Release);
        }
        for worker in self.workers.drain(..) {
            let _ = worker.handle.join();
        }
    }
}

#[cfg(test)]
pub(super) mod gitlab_auth_tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::*;
    use crate::app::app_step2_update_gitlab_auth::{
        GitLabCredentialSnapshot, GitLabCredentialStore,
    };
    use crate::app::app_step2_update_gitlab_http::{GitLabHttpRequest, GitLabHttpResponse};
    use crate::app::{GitLabAuthTestStore as Store, gitlab_auth_test_session as session};

    pub(in crate::app) const ACCESS: &str = "fixture-access-secret";
    pub(in crate::app) const REFRESH: &str = "fixture-refresh-secret";
    pub(in crate::app) const CLIENT: &str = "fixture-public-client";

    impl GitLabCredentialStore for Store {
        fn load(&self) -> Result<Option<String>, String> {
            self.calls.lock().unwrap().push("load");
            if *self.fail.lock().unwrap() == Some("load") {
                return Err(ACCESS.to_string());
            }
            Ok(self.value.lock().unwrap().clone())
        }

        fn write(&self, value: &str) -> Result<(), String> {
            self.calls.lock().unwrap().push("write");
            if *self.fail.lock().unwrap() == Some("write") {
                return Err(ACCESS.to_string());
            }
            *self.value.lock().unwrap() = Some(value.to_string());
            Ok(())
        }

        fn delete(&self) -> Result<(), String> {
            self.calls.lock().unwrap().push("delete");
            if *self.fail.lock().unwrap() == Some("delete") {
                return Err(ACCESS.to_string());
            }
            *self.value.lock().unwrap() = None;
            Ok(())
        }
    }

    pub(in crate::app) struct Clock {
        pub(in crate::app) now: AtomicI64,
        pub(in crate::app) waits: Mutex<Vec<Duration>>,
        pub(in crate::app) cancel: AtomicBool,
        pub(in crate::app) cancel_wait: AtomicBool,
    }

    impl Default for Clock {
        fn default() -> Self {
            Self {
                now: AtomicI64::new(1_000),
                waits: Mutex::default(),
                cancel: AtomicBool::new(false),
                cancel_wait: AtomicBool::new(false),
            }
        }
    }

    impl GitLabClock for Clock {
        fn now_unix(&self) -> i64 {
            self.now.load(Ordering::Acquire)
        }
        fn wait(&self, duration: Duration) -> bool {
            self.waits.lock().unwrap().push(duration);
            self.now
                .fetch_add(i64::try_from(duration.as_secs()).unwrap(), Ordering::AcqRel);
            if self.cancel_wait.load(Ordering::Acquire) {
                self.cancel.store(true, Ordering::Release);
            }
            !self.cancelled()
        }
        fn cancelled(&self) -> bool {
            self.cancel.load(Ordering::Acquire)
        }
    }

    type FormCall = (String, Vec<(String, String)>);
    type ApiCall = (String, Option<String>);

    #[derive(Default)]
    pub(in crate::app) struct Script {
        pub(in crate::app) replies: Mutex<VecDeque<Result<GitLabOAuthResponse, String>>>,
        pub(in crate::app) calls: Mutex<Vec<FormCall>>,
        pub(in crate::app) users: Mutex<VecDeque<Result<GitLabHttpResponse, String>>>,
        pub(in crate::app) api_calls: Mutex<Vec<ApiCall>>,
        pub(in crate::app) post_hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        pub(in crate::app) user_hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl Script {
        pub(in crate::app) fn reply(&self, status: u16, body: &Value) {
            self.replies
                .lock()
                .unwrap()
                .push_back(Ok(GitLabOAuthResponse {
                    status,
                    body: serde_json::to_vec(body).unwrap(),
                }));
        }
        pub(in crate::app) fn user(&self, status: u16, body: &Value) {
            self.users.lock().unwrap().push_back(Ok(GitLabHttpResponse {
                status,
                headers: vec![],
                body: serde_json::to_vec(body).unwrap(),
            }));
        }
        pub(in crate::app) fn finish(&self) {
            assert!(
                self.replies.lock().unwrap().is_empty(),
                "Unused OAuth response"
            );
            assert!(
                self.users.lock().unwrap().is_empty(),
                "Unused identity response"
            );
        }
    }

    impl GitLabOAuthTransport for Script {
        fn post_form(
            &self,
            request: &GitLabOAuthRequest<'_>,
        ) -> Result<GitLabOAuthResponse, String> {
            self.calls.lock().unwrap().push((
                request.url.to_string(),
                request
                    .form
                    .iter()
                    .map(|(key, value)| (key.to_string(), value.to_string()))
                    .collect(),
            ));
            let reply = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("Unexpected OAuth request");
            let hook = self.post_hook.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
            reply
        }
    }

    impl GitLabTransport for Script {
        fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabHttpResponse, String> {
            self.api_calls
                .lock()
                .unwrap()
                .push((request.url.to_string(), request.bearer.map(str::to_string)));
            assert_eq!(request.url, "https://gitlab.com/api/v4/user");
            let reply = self
                .users
                .lock()
                .unwrap()
                .pop_front()
                .expect("Unexpected identity request");
            let hook = self.user_hook.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
            reply
        }
    }

    pub(super) fn device() -> Value {
        json!({"device_code":"fixture-device-secret","user_code":"ABCD-EFGH",
            "verification_uri":"https://gitlab.com/oauth/device",
            "verification_uri_complete":"https://gitlab.com/oauth/device?user_code=ABCD-EFGH",
            "expires_in":120,"interval":2})
    }

    pub(in crate::app) fn token(access: &str, refresh: Option<&str>) -> Value {
        json!({"access_token":access,"refresh_token":refresh,"token_type":"Bearer",
            "expires_in":3600,"created_at":1000,"scope":"read_api"})
    }

    pub(in crate::app) fn record(expiry: i64, refresh: Option<&str>) -> GitLabTokenRecord {
        GitLabTokenRecord {
            version: 1,
            access_token: ACCESS.to_string(),
            refresh_token: refresh.map(str::to_string),
            issued_at: 100,
            expires_at: expiry,
            client_id: CLIENT.to_string(),
        }
    }

    fn run(
        session: &GitLabSession,
        ticket: &GitLabSessionTicket,
        script: &Script,
        clock: &Clock,
        events: &mut Vec<GitLabAuthEvent>,
    ) -> Result<String, String> {
        run_gitlab_device_flow(
            session,
            ticket,
            Some(CLIENT),
            script,
            script,
            clock,
            &mut |event| events.push(event),
        )
    }

    fn no_secret(value: &str) {
        for secret in [ACCESS, REFRESH, "fixture-device-secret"] {
            assert!(!value.contains(secret), "Credential escaped public output");
        }
    }

    #[test]
    fn device_pending_slowdown_commits_exact_requests_and_redacted_events() {
        let store = Arc::new(Store::default());
        let session = session(&store);
        let ticket = session.begin(false).unwrap();
        let script = Script::default();
        let clock = Clock::default();
        script.reply(200, &device());
        script.reply(400, &json!({"error":"authorization_pending"}));
        script.reply(400, &json!({"error":"slow_down"}));
        script.reply(200, &token(ACCESS, Some(REFRESH)));
        script.user(200, &json!({"username":"gitlab-fixture"}));
        let mut events = vec![];
        assert_eq!(
            run(&session, &ticket, &script, &clock, &mut events).unwrap(),
            "gitlab-fixture"
        );
        let calls = script.calls.lock().unwrap();
        assert_eq!(
            calls[0],
            (
                DEVICE_URL.to_string(),
                vec![
                    ("client_id".to_string(), CLIENT.to_string()),
                    ("scope".to_string(), "read_api".to_string())
                ]
            )
        );
        for call in &calls[1..] {
            assert_eq!(
                call,
                &(
                    TOKEN_URL.to_string(),
                    vec![
                        ("client_id".to_string(), CLIENT.to_string()),
                        (
                            "device_code".to_string(),
                            "fixture-device-secret".to_string()
                        ),
                        ("grant_type".to_string(), DEVICE_GRANT.to_string())
                    ]
                )
            );
        }
        drop(calls);
        assert_eq!(
            *clock.waits.lock().unwrap(),
            vec![
                Duration::from_secs(2),
                Duration::from_secs(2),
                Duration::from_secs(7)
            ]
        );
        assert!(matches!(events[0].kind, GitLabAuthEventKind::Prompt(_)));
        assert_eq!(events.len(), 3);
        assert!(
            events
                .iter()
                .all(|event| event.generation == ticket.generation)
        );
        no_secret(&format!("{events:?}"));
        assert_eq!(
            *script.api_calls.lock().unwrap(),
            vec![(
                "https://gitlab.com/api/v4/user".to_string(),
                Some(ACCESS.to_string())
            )]
        );
        assert_eq!(*store.calls.lock().unwrap(), vec!["delete", "write"]);
        let persisted = store.value.lock().unwrap().clone().unwrap();
        let decoded = GitLabTokenRecord::decode(&persisted, CLIENT).unwrap();
        assert_eq!(decoded.access_token, ACCESS);
        assert_eq!(decoded.refresh_token.as_deref(), Some(REFRESH));
        assert_eq!(decoded.expires_at, 4600);
        assert_eq!(session.view().unwrap().login, "gitlab-fixture");
        no_secret(&format!("{decoded:?}"));
        script.finish();
    }

    #[test]
    fn initial_and_refresh_grants_require_only_read_api_with_legacy_compatibility() {
        for (scope, accepted) in [
            (Some("read_api"), true),
            (Some("read_api read_user"), true),
            (None, true),
            (Some("read_user"), false),
            (Some(""), false),
            (Some("not_read_api read_api_extra"), false),
        ] {
            for refresh in [false, true] {
                let store = Arc::new(Store::default());
                if refresh {
                    *store.value.lock().unwrap() =
                        Some(serde_json::to_string(&record(999, Some(REFRESH))).unwrap());
                }
                let session = session(&store);
                let script = Script::default();
                let clock = Clock::default();
                if !refresh {
                    script.reply(200, &device());
                }
                let mut response = token(ACCESS, Some(REFRESH));
                if let Some(scope) = scope {
                    response["scope"] = json!(scope);
                } else {
                    response.as_object_mut().unwrap().remove("scope");
                }
                script.reply(200, &response);
                if accepted {
                    script.user(200, &json!({"username":"scope-user"}));
                }
                let result = if refresh {
                    session
                        .credentials(Some(CLIENT), &script, &script, &clock)
                        .map(|snapshot| snapshot.unwrap().login)
                } else {
                    let ticket = session.begin(false).unwrap();
                    run(&session, &ticket, &script, &clock, &mut vec![])
                };
                if accepted {
                    assert_eq!(result.unwrap(), "scope-user");
                    assert_eq!(session.view().unwrap().login, "scope-user");
                    let saved = GitLabTokenRecord::decode(
                        store.value.lock().unwrap().as_ref().unwrap(),
                        CLIENT,
                    )
                    .unwrap();
                    assert_eq!(saved.access_token, ACCESS);
                    assert_eq!(saved.expires_at, 4600);
                } else {
                    let error = result.unwrap_err();
                    assert!(error.contains("required read access"));
                    no_secret(&error);
                    assert!(script.api_calls.lock().unwrap().is_empty());
                    assert!(!store.calls.lock().unwrap().contains(&"write"));
                    assert_eq!(session.view().unwrap().login, "");
                }
                assert_eq!(
                    script.calls.lock().unwrap().len(),
                    if refresh { 1 } else { 2 }
                );
                script.finish();
            }
        }
    }

    #[test]
    fn device_start_reports_http_and_known_oauth_errors_without_reflected_credentials() {
        for code in [
            "invalid_scope",
            "invalid_client",
            "unauthorized_client",
            "invalid_request",
            "unsupported_grant_type",
            "access_denied",
            "server_error",
            "temporarily_unavailable",
        ] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            script.reply(
                400,
                &json!({"error":code,"error_description":format!("{ACCESS}\n{REFRESH}"),
                    "access_token":ACCESS,"refresh_token":REFRESH,
                    "device_code":"fixture-device-secret"}),
            );
            let mut events = vec![];
            let error =
                run(&session, &ticket, &script, &Clock::default(), &mut events).unwrap_err();
            assert!(error.contains("HTTP 400"));
            assert!(error.contains(code));
            if code == "invalid_scope" {
                assert!(error.contains("The requested scope is invalid, unknown, or malformed."));
                assert!(error.contains("read_api"));
            }
            no_secret(&error);
            assert!(error.len() < 512);
            assert!(!error.chars().any(char::is_control));
            assert!(events.is_empty());
            assert_eq!(script.calls.lock().unwrap().len(), 1);
            assert!(script.api_calls.lock().unwrap().is_empty());
            assert_eq!(*store.calls.lock().unwrap(), vec!["delete"]);
            assert!(store.value.lock().unwrap().is_none());
            script.finish();
        }
    }

    #[test]
    fn device_start_keeps_http_context_for_untrusted_or_unparseable_errors() {
        let oversized = usize::try_from(MAX_RESPONSE).unwrap() + 1;
        for (status, body) in [
            (503, format!("<html>{ACCESS}</html>").into_bytes()),
            (302, format!("Bearer {ACCESS}").into_bytes()),
            (400, b"{invalid".to_vec()),
            (
                400,
                serde_json::to_vec(&json!({"error":ACCESS,"error_description":REFRESH})).unwrap(),
            ),
            (
                400,
                serde_json::to_vec(&json!({"error":null,"device_code":"fixture-device-secret"}))
                    .unwrap(),
            ),
            (
                400,
                serde_json::to_vec(&json!({"error":"invalid_scope\n","error_description":ACCESS}))
                    .unwrap(),
            ),
            (429, vec![b'x'; oversized]),
        ] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            script
                .replies
                .lock()
                .unwrap()
                .push_back(Ok(GitLabOAuthResponse { status, body }));
            let mut events = vec![];
            let error =
                run(&session, &ticket, &script, &Clock::default(), &mut events).unwrap_err();
            assert!(error.contains(&format!("HTTP {status}")));
            no_secret(&error);
            assert!(error.len() < 512);
            assert!(!error.chars().any(char::is_control));
            assert!(events.is_empty());
            assert_eq!(script.calls.lock().unwrap().len(), 1);
            assert!(script.api_calls.lock().unwrap().is_empty());
            assert_eq!(*store.calls.lock().unwrap(), vec!["delete"]);
            assert!(store.value.lock().unwrap().is_none());
            script.finish();
        }
    }

    #[test]
    fn missing_public_id_never_requests_or_touches_store() {
        for id in [None, Some(""), Some(" \t "), Some("bad\nclient")] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            let error = run_gitlab_device_flow(
                &session,
                &ticket,
                id,
                &script,
                &script,
                &Clock::default(),
                &mut |_| {},
            )
            .unwrap_err();
            assert_eq!(error, UNAVAILABLE);
            assert!(store.calls.lock().unwrap().is_empty());
            assert!(script.calls.lock().unwrap().is_empty());
            assert!(script.api_calls.lock().unwrap().is_empty());
            script.finish();
        }
    }

    #[test]
    fn denied_expired_and_unknown_poll_errors_do_not_validate_or_persist() {
        for kind in ["access_denied", "expired_token", "unknown"] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            script.reply(200, &device());
            script.reply(400, &json!({"error":kind,"error_description":ACCESS}));
            let error =
                run(&session, &ticket, &script, &Clock::default(), &mut vec![]).unwrap_err();
            no_secret(&error);
            assert!(store.value.lock().unwrap().is_none());
            assert_eq!(*store.calls.lock().unwrap(), vec!["delete"]);
            assert!(script.api_calls.lock().unwrap().is_empty());
            script.finish();
        }
    }

    #[test]
    fn device_local_expiry_bounds_wait_and_never_polls_after_expiry() {
        let store = Arc::new(Store::default());
        let session = session(&store);
        let ticket = session.begin(false).unwrap();
        let script = Script::default();
        let clock = Clock::default();
        let mut prompt = device();
        prompt["expires_in"] = json!(1);
        script.reply(200, &prompt);
        assert!(
            run(&session, &ticket, &script, &clock, &mut vec![])
                .unwrap_err()
                .contains("expired")
        );
        assert_eq!(*clock.waits.lock().unwrap(), vec![Duration::from_secs(1)]);
        assert_eq!(script.calls.lock().unwrap().len(), 1);
        assert!(store.value.lock().unwrap().is_none());
        script.finish();
    }

    #[test]
    fn prompt_validation_rejects_malformed_and_unsafe_fields() {
        let mut invalid = vec![json!({}), json!({"device_code":ACCESS})];
        for (field, value) in [
            ("device_code", json!("")),
            ("user_code", json!("\n")),
            (
                "verification_uri",
                json!("https://gitlab.com.evil.invalid/oauth/device"),
            ),
            (
                "verification_uri_complete",
                json!("https://gitlab.com/oauth/device?access_token=secret"),
            ),
            ("expires_in", json!(0)),
            ("interval", json!(301)),
        ] {
            let mut prompt = device();
            prompt[field] = value;
            invalid.push(prompt);
        }
        for prompt in invalid {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            script.reply(200, &prompt);
            let mut events = vec![];
            no_secret(
                &run(&session, &ticket, &script, &Clock::default(), &mut events).unwrap_err(),
            );
            assert!(events.is_empty());
            assert_eq!(script.calls.lock().unwrap().len(), 1);
            assert!(store.value.lock().unwrap().is_none());
            script.finish();
        }
    }

    #[test]
    fn token_validation_requires_access_type_expiry_and_granted_scope() {
        for (field, value) in [
            ("access_token", Value::Null),
            ("access_token", json!("bad secret")),
            ("token_type", json!("MAC")),
            ("expires_in", json!(0)),
            ("created_at", json!(5000)),
            ("scope", json!("read_user")),
        ] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            script.reply(200, &device());
            let mut response = token(ACCESS, Some(REFRESH));
            response[field] = value;
            script.reply(200, &response);
            no_secret(
                &run(&session, &ticket, &script, &Clock::default(), &mut vec![]).unwrap_err(),
            );
            assert!(script.api_calls.lock().unwrap().is_empty());
            assert!(store.value.lock().unwrap().is_none());
            script.finish();
        }
    }

    #[test]
    fn malformed_oversized_status_and_transport_responses_are_redacted() {
        for response in [
            Ok(GitLabOAuthResponse {
                status: 200,
                body: b"{invalid".to_vec(),
            }),
            Ok(GitLabOAuthResponse {
                status: 200,
                body: vec![b'x'; usize::try_from(MAX_RESPONSE).unwrap() + 1],
            }),
            Ok(GitLabOAuthResponse {
                status: 302,
                body: ACCESS.as_bytes().to_vec(),
            }),
            Err(ACCESS.to_string()),
        ] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            script.replies.lock().unwrap().push_back(response);
            no_secret(
                &run(&session, &ticket, &script, &Clock::default(), &mut vec![]).unwrap_err(),
            );
            assert!(store.value.lock().unwrap().is_none());
            script.finish();
        }
    }

    #[test]
    fn identity_rejection_and_storage_failures_never_connect() {
        for status in [401, 403, 200] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            script.reply(200, &device());
            script.reply(200, &token(ACCESS, None));
            script.user(status, &json!({"username":""}));
            no_secret(
                &run(&session, &ticket, &script, &Clock::default(), &mut vec![]).unwrap_err(),
            );
            assert_eq!(session.view().unwrap().login, "");
            assert!(store.value.lock().unwrap().is_none());
            script.finish();
        }
        for failure in ["delete", "write"] {
            let store = Arc::new(Store::default());
            *store.fail.lock().unwrap() = Some(failure);
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            if failure == "write" {
                script.reply(200, &device());
                script.reply(200, &token(ACCESS, None));
                script.user(200, &json!({"username":"gitlab-fixture"}));
            }
            no_secret(
                &run(&session, &ticket, &script, &Clock::default(), &mut vec![]).unwrap_err(),
            );
            assert_eq!(session.view().unwrap().login, "");
            assert!(store.value.lock().unwrap().is_none());
            script.finish();
        }
    }

    #[test]
    fn cancellation_before_during_request_and_wait_prevents_commit() {
        for stage in ["before", "request", "wait"] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            let clock = Clock::default();
            if stage == "before" {
                ticket.cancel.store(true, Ordering::Release);
            } else {
                script.reply(200, &device());
            }
            if stage == "request" {
                let cancel = ticket.cancel.clone();
                *script.post_hook.lock().unwrap() =
                    Some(Box::new(move || cancel.store(true, Ordering::Release)));
            }
            if stage == "wait" {
                clock.cancel_wait.store(true, Ordering::Release);
            }
            assert!(
                run(&session, &ticket, &script, &clock, &mut vec![])
                    .unwrap_err()
                    .contains("canceled")
            );
            assert!(store.value.lock().unwrap().is_none());
            assert!(script.api_calls.lock().unwrap().is_empty());
            script.finish();
        }
    }

    #[test]
    fn device_disconnect_reconnect_and_cancel_fence_actual_identity_commit() {
        for action in ["disconnect", "reconnect", "cancel"] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            let script = Script::default();
            script.reply(200, &device());
            script.reply(200, &token(ACCESS, Some(REFRESH)));
            script.user(200, &json!({"username":"late-user"}));
            let current = session.clone();
            let cancel = ticket.cancel.clone();
            *script.user_hook.lock().unwrap() = Some(Box::new(move || {
                if action == "cancel" {
                    cancel.store(true, Ordering::Release);
                } else {
                    let replacement = current.begin(false).unwrap();
                    if action == "disconnect" {
                        current.clear_store(&replacement).unwrap();
                        current.finish_empty(&replacement).unwrap();
                    }
                }
            }));
            assert!(
                run(&session, &ticket, &script, &Clock::default(), &mut vec![])
                    .unwrap_err()
                    .contains("canceled")
            );
            assert!(!store.calls.lock().unwrap().contains(&"write"));
            assert!(store.value.lock().unwrap().is_none());
            assert_eq!(session.view().unwrap().login, "");
            script.finish();
        }
    }

    #[test]
    fn verification_uri_transport_guard_rejects_unsafe_urls_without_network() {
        let transport = UreqGitLabOAuthTransport::default();
        for url in [
            "http://gitlab.com/oauth/token",
            "https://gitlab.com.evil.invalid/oauth/token",
            "https://user@gitlab.com/oauth/token",
            "https://gitlab.com/oauth/token?access_token=secret",
            "https://gitlab.com/api/v4/user",
        ] {
            assert!(
                transport
                    .post_form(&GitLabOAuthRequest { url, form: &[] })
                    .err()
                    .unwrap()
                    .contains("approved endpoint")
            );
        }
        for uri in [
            "https://gitlab.com/oauth/device?access_token=secret",
            "https://user@gitlab.com/oauth/device",
            "http://gitlab.com/oauth/device",
            "https://gitlab.com:444/oauth/device",
            "https://gitlab.com/oauth/device#fragment",
            "https://gitlab.com/x/../oauth/device",
        ] {
            assert!(!safe_gitlab_verification_uri(uri));
        }
        assert!(safe_gitlab_verification_uri(
            "https://gitlab.com/oauth/device?user_code=ABCD"
        ));
    }

    pub(in crate::app) fn snapshot_is_redacted(snapshot: &GitLabCredentialSnapshot) {
        no_secret(&format!("{snapshot:?}"));
    }
}

#[cfg(test)]
mod gitlab_auth_runtime_tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use super::gitlab_auth_tests::{ACCESS, CLIENT, Clock, Script, device, token};
    use super::*;
    use crate::app::app_step2_update_gitlab_http::{GitLabHttpRequest, GitLabHttpResponse};
    use crate::app::{GitLabAuthTestStore as Store, gitlab_auth_test_session as session};

    #[derive(Clone)]
    struct Shared(Arc<Script>);
    impl GitLabOAuthTransport for Shared {
        fn post_form(
            &self,
            request: &GitLabOAuthRequest<'_>,
        ) -> Result<GitLabOAuthResponse, String> {
            self.0.post_form(request)
        }
    }
    impl GitLabTransport for Shared {
        fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabHttpResponse, String> {
            self.0.get(request)
        }
    }

    struct CancellableClock {
        inner: Clock,
        cancel: Arc<AtomicBool>,
    }
    impl GitLabClock for CancellableClock {
        fn now_unix(&self) -> i64 {
            self.inner.now_unix()
        }
        fn wait(&self, duration: Duration) -> bool {
            self.inner.wait(duration) && !self.cancelled()
        }
        fn cancelled(&self) -> bool {
            self.cancel.load(Ordering::Acquire)
        }
    }

    struct RuntimeGuard {
        runtime: Option<GitLabAuthRuntime>,
        release: Option<mpsc::Sender<()>>,
        clock_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    }
    impl Drop for RuntimeGuard {
        fn drop(&mut self) {
            drop(self.runtime.take());
            if let Some(release) = self.release.take() {
                let _ = release.send(());
            }
        }
    }

    fn prepared() -> (Arc<Store>, Arc<Script>, RuntimeGuard, mpsc::Receiver<()>) {
        let store = Arc::new(Store::default());
        let script = Arc::new(Script::default());
        script.reply(200, &device());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let clock_cancel = Arc::new(Mutex::new(None::<Arc<AtomicBool>>));
        let worker_cancel = clock_cancel.clone();
        *script.post_hook.lock().unwrap() = Some(Box::new(move || {
            entered_tx.send(()).unwrap();
            let cancel = worker_cancel.lock().unwrap().clone().unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !cancel.load(Ordering::Acquire)
                && release_rx.try_recv().is_err()
                && Instant::now() < deadline
            {
                std::thread::yield_now();
            }
        }));
        let runtime = GitLabAuthRuntime {
            session: session(&store),
            receiver: None,
            workers: vec![],
        };
        (
            store,
            script,
            RuntimeGuard {
                runtime: Some(runtime),
                release: Some(release_tx),
                clock_cancel,
            },
            entered_rx,
        )
    }

    #[test]
    fn actual_worker_device_rejection_surfaces_safe_detail_in_popup_state() {
        let store = Arc::new(Store::default());
        let script = Arc::new(Script::default());
        script.reply(
            400,
            &serde_json::json!({"error":"invalid_scope","error_description":ACCESS}),
        );
        let mut runtime = GitLabAuthRuntime {
            session: session(&store),
            receiver: None,
            workers: vec![],
        };
        let mut state = GitLabAuthState {
            available: true,
            popup_open: true,
            ..Default::default()
        };
        runtime.start_with(
            &mut state,
            GitLabAuthOperation::Connect,
            Some(CLIENT),
            Shared(script.clone()),
            Shared(script.clone()),
            |cancel| CancellableClock {
                inner: Clock::default(),
                cancel,
            },
        );
        runtime.workers.pop().unwrap().handle.join().unwrap();
        runtime.poll(&mut state);
        assert!(state.failed);
        assert!(state.popup_open);
        assert!(!state.running);
        assert_eq!(state.login, "");
        assert_eq!(state.user_code, "");
        assert_eq!(state.verification_uri, "");
        assert!(state.status.contains("HTTP 400"));
        assert!(state.status.contains("invalid_scope"));
        assert!(state.status.contains("read_api"));
        assert!(!state.status.contains(ACCESS));
        assert!(runtime.receiver.is_none());
        assert_eq!(script.calls.lock().unwrap().len(), 1);
        assert!(script.api_calls.lock().unwrap().is_empty());
        assert!(store.value.lock().unwrap().is_none());
        script.finish();
    }

    #[test]
    fn actual_worker_returns_before_initial_request_and_finishes_without_repaint() {
        let (store, script, mut guard, entered) = prepared();
        script.reply(200, &token(ACCESS, None));
        script.user(200, &serde_json::json!({"username":"worker-user"}));
        let mut state = GitLabAuthState {
            available: true,
            ..Default::default()
        };
        let clock_cancel = guard.clock_cancel.clone();
        guard.runtime.as_mut().unwrap().start_with(
            &mut state,
            GitLabAuthOperation::Connect,
            Some(CLIENT),
            Shared(script.clone()),
            Shared(script.clone()),
            move |cancel| {
                *clock_cancel.lock().unwrap() = Some(cancel.clone());
                CancellableClock {
                    inner: Clock::default(),
                    cancel,
                }
            },
        );
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(state.running);
        assert!(state.needs_repaint());
        assert_eq!(state.user_code, "");
        state.popup_open = true;
        guard.runtime.as_mut().unwrap().poll(&mut state);
        assert!(state.popup_open);
        assert!(state.running);
        let ctx = eframe::egui::Context::default();
        crate::ui::shared::redesign_fonts::install_redesign_fonts(&ctx);
        let mut output = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
            eframe::egui::CentralPanel::default().show(ui, |ui| {
                crate::ui::settings::tab_accounts::render_accounts(
                    ui,
                    "github-sentinel",
                    &state,
                    crate::ui::shared::redesign_tokens::ThemePalette::Dark,
                );
            });
        });
        output.textures_delta.clear();
        assert_ne!(
            output.shapes,
            Vec::<eframe::egui::epaint::ClippedShape>::new()
        );
        guard.release.take().unwrap().send(()).unwrap();
        let worker = guard.runtime.as_mut().unwrap().workers.pop().unwrap();
        worker.handle.join().unwrap();
        guard.runtime.as_mut().unwrap().poll(&mut state);
        assert_eq!(state.login, "worker-user");
        assert!(!state.needs_repaint());
        assert!(!state.failed);
        assert!(guard.runtime.as_ref().unwrap().receiver.is_none());
        assert!(store.value.lock().unwrap().is_some());
        script.finish();
    }

    #[test]
    fn actual_worker_drop_cancels_and_joins_on_success_and_controlled_unwind() {
        for unwind in [false, true] {
            let (store, script, mut guard, entered) = prepared();
            let mut state = GitLabAuthState {
                available: true,
                ..Default::default()
            };
            let clock_cancel = guard.clock_cancel.clone();
            guard.runtime.as_mut().unwrap().start_with(
                &mut state,
                GitLabAuthOperation::Connect,
                Some(CLIENT),
                Shared(script.clone()),
                Shared(script.clone()),
                move |cancel| {
                    *clock_cancel.lock().unwrap() = Some(cancel.clone());
                    CancellableClock {
                        inner: Clock::default(),
                        cancel,
                    }
                },
            );
            entered.recv_timeout(Duration::from_secs(5)).unwrap();
            let ticket = guard.runtime.as_ref().unwrap().workers[0].ticket.clone();
            if unwind {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    let _owned = guard;
                    panic!("controlled runtime unwind");
                }));
                assert!(result.is_err());
            } else {
                drop(guard);
            }
            assert!(ticket.cancelled());
            assert!(store.value.lock().unwrap().is_none());
            assert_eq!(script.calls.lock().unwrap().len(), 1);
            script.finish();
        }
    }

    #[test]
    fn runtime_missing_id_creates_no_worker_or_storage_request() {
        let store = Arc::new(Store::default());
        let script = Arc::new(Script::default());
        let mut runtime = GitLabAuthRuntime {
            session: session(&store),
            receiver: None,
            workers: vec![],
        };
        let mut state = GitLabAuthState::default();
        runtime.start_with(
            &mut state,
            GitLabAuthOperation::Connect,
            None,
            Shared(script.clone()),
            Shared(script.clone()),
            |cancel| CancellableClock {
                inner: Clock::default(),
                cancel,
            },
        );
        assert!(runtime.workers.is_empty());
        assert!(runtime.receiver.is_none());
        assert!(!state.running);
        assert!(!state.available);
        assert!(state.failed);
        assert_eq!(state.status, UNAVAILABLE);
        assert!(store.calls.lock().unwrap().is_empty());
        script.finish();
    }

    #[test]
    fn reducer_rejects_stale_events_and_clears_public_prompt_on_terminal_states() {
        let mut state = GitLabAuthState {
            generation: 4,
            running: true,
            ..Default::default()
        };
        for kind in [
            GitLabAuthEventKind::Ready("stale-user".to_string()),
            GitLabAuthEventKind::Failed("stale-error".to_string()),
        ] {
            state.apply(GitLabAuthEvent {
                generation: 3,
                kind,
            });
            assert!(state.running);
            assert_eq!(state.login, "");
            assert_eq!(state.status, "");
        }
        state.apply(GitLabAuthEvent {
            generation: 4,
            kind: GitLabAuthEventKind::Prompt(GitLabOAuthPrompt {
                user_code: "ABCD".to_string(),
                verification_uri: "https://gitlab.com/oauth/device".to_string(),
            }),
        });
        assert_eq!(state.user_code, "ABCD");
        assert!(state.needs_repaint());
        state.apply(GitLabAuthEvent {
            generation: 4,
            kind: GitLabAuthEventKind::Ready("gitlab-user".to_string()),
        });
        assert_eq!(state.login, "gitlab-user");
        assert!(!state.needs_repaint());
        assert_eq!(state.user_code, "");
        assert_eq!(state.verification_uri, "");
        state.running = true;
        state.apply(GitLabAuthEvent {
            generation: 4,
            kind: GitLabAuthEventKind::Failed("denied".to_string()),
        });
        assert!(state.failed);
        assert_eq!(state.login, "");
        assert!(!state.needs_repaint());
    }

    #[test]
    fn disconnected_worker_channel_is_terminal_and_stops_repaint() {
        let store = Arc::new(Store::default());
        let mut runtime = GitLabAuthRuntime {
            session: session(&store),
            receiver: None,
            workers: vec![],
        };
        let ticket = runtime.session.begin(false).unwrap();
        let mut state = GitLabAuthState {
            generation: ticket.generation,
            running: true,
            ..Default::default()
        };
        let (sender, receiver) = mpsc::channel();
        runtime.receiver = Some(receiver);
        drop(sender);
        runtime.poll(&mut state);
        assert!(state.failed);
        assert!(!state.needs_repaint());
        assert!(state.status.contains("worker stopped"));
        assert!(runtime.receiver.is_none());
    }
}
