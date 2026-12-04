// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;

const API_ROOT: &str = "https://gitlab.com/api/v4";
const MAX_BODY_BYTES: u64 = 2 * 1024 * 1024;
const PAGE_SIZE: usize = 100;
const MAX_RETRIES: usize = 2;

pub(crate) struct GitLabHttpRequest<'a> {
    pub(crate) url: &'a str,
    pub(crate) bearer: Option<&'a str>,
}

#[derive(Debug)]
pub(crate) struct GitLabHttpResponse {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl GitLabHttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(value.as_str()))
    }
}

pub(crate) trait GitLabTransport {
    fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabHttpResponse, String>;
}

pub(crate) struct UreqGitLabTransport {
    agent: ureq::Agent,
}

impl Default for UreqGitLabTransport {
    fn default() -> Self {
        Self {
            agent: ureq::AgentBuilder::new()
                .redirects(0)
                .timeout_connect(Duration::from_secs(10))
                .timeout_read(Duration::from_secs(20))
                .timeout(Duration::from_secs(30))
                .build(),
        }
    }
}

impl GitLabTransport for UreqGitLabTransport {
    fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabHttpResponse, String> {
        if request.bearer.is_some() && !gitlab_bearer_allowed(request.url) {
            return Err("GitLab credentials require an approved API endpoint".to_string());
        }
        let mut outgoing = self
            .agent
            .get(request.url)
            .set("User-Agent", "BIO-update-check")
            .set("Accept", "application/json");
        if let Some(token) = request.bearer {
            validate_token(token)?;
            outgoing = outgoing.set("Authorization", &format!("Bearer {token}"));
        }
        let response = match outgoing.call() {
            Ok(response) | Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(_)) => return Err("GitLab transport failed".to_string()),
        };
        let status = response.status();
        let headers = ["X-Next-Page", "Retry-After"]
            .into_iter()
            .filter_map(|name| {
                response
                    .header(name)
                    .map(|value| (name.to_string(), value.to_string()))
            })
            .collect();
        let mut body = Vec::new();
        response
            .into_reader()
            .take(MAX_BODY_BYTES + 1)
            .read_to_end(&mut body)
            .map_err(|_| "GitLab response could not be read".to_string())?;
        if u64::try_from(body.len()).unwrap_or(u64::MAX) > MAX_BODY_BYTES {
            return Err("GitLab response exceeds the size limit".to_string());
        }
        Ok(GitLabHttpResponse {
            status,
            headers,
            body,
        })
    }
}

pub(crate) trait GitLabClock {
    fn now_unix(&self) -> i64;
    fn wait(&self, duration: Duration) -> bool;
    fn cancelled(&self) -> bool;
}

pub(crate) struct SystemGitLabClock<'a> {
    pub(crate) cancel: &'a AtomicBool,
}

impl GitLabClock for SystemGitLabClock<'_> {
    fn now_unix(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_secs()).ok())
            .unwrap_or(0)
    }

    fn wait(&self, duration: Duration) -> bool {
        let mut remaining = duration;
        while !remaining.is_zero() {
            if self.cancelled() {
                return false;
            }
            let step = remaining.min(Duration::from_millis(100));
            std::thread::sleep(step);
            remaining = remaining.saturating_sub(step);
        }
        !self.cancelled()
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

pub(crate) struct GitLabClient<'a, T, C> {
    transport: &'a T,
    clock: &'a C,
    token: Option<&'a str>,
}

impl<'a, T: GitLabTransport, C: GitLabClock> GitLabClient<'a, T, C> {
    pub(crate) fn new(
        transport: &'a T,
        clock: &'a C,
        token: Option<&'a str>,
    ) -> Result<Self, String> {
        if let Some(token) = token {
            validate_token(token)?;
        }
        Ok(Self {
            transport,
            clock,
            token,
        })
    }

    pub(crate) fn now_unix(&self) -> i64 {
        self.clock.now_unix()
    }

    pub(crate) fn get_json<V: DeserializeOwned>(&self, path: &str) -> Result<V, String> {
        let response = self.get(path)?;
        require_success(response.status)?;
        parse_json(&response.body)
    }

    pub(crate) fn get_optional_json<V: DeserializeOwned>(
        &self,
        path: &str,
    ) -> Result<Option<V>, String> {
        let response = self.get(path)?;
        if response.status == 404 {
            return Ok(None);
        }
        require_success(response.status)?;
        parse_json(&response.body).map(Some)
    }

    pub(crate) fn get_text(&self, path: &str, max_bytes: usize) -> Result<String, String> {
        let response = self.get(path)?;
        require_success(response.status)?;
        if response.body.len() > max_bytes {
            return Err("GitLab source file exceeds the size limit".to_string());
        }
        String::from_utf8(response.body).map_err(|_| "GitLab source file is not UTF-8".to_string())
    }

    pub(crate) fn collect<V: DeserializeOwned>(
        &self,
        path: &str,
        max_pages: usize,
    ) -> Result<Vec<V>, String> {
        if max_pages == 0 || max_pages > 10 || path.contains("page=") {
            return Err("Invalid GitLab pagination bound".to_string());
        }
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut result = Vec::new();
        for page in 1..=max_pages {
            let response = self.get(&format!(
                "{path}{separator}per_page={PAGE_SIZE}&page={page}"
            ))?;
            require_success(response.status)?;
            let values: Vec<V> = parse_json(&response.body)?;
            if values.len() > PAGE_SIZE {
                return Err("GitLab page exceeds the item limit".to_string());
            }
            let has_next = match response.header("X-Next-Page") {
                Some("") => false,
                Some(value) => {
                    if value.parse::<usize>().ok() != Some(page + 1) {
                        return Err("Invalid GitLab pagination continuation".to_string());
                    }
                    true
                }
                None => values.len() == PAGE_SIZE,
            };
            result.extend(values);
            if !has_next {
                return Ok(result);
            }
        }
        Err("GitLab pagination limit reached; narrow the selection".to_string())
    }

    fn get(&self, path: &str) -> Result<GitLabHttpResponse, String> {
        let url = format!("{API_ROOT}{path}");
        if !gitlab_bearer_allowed(&url) {
            return Err("Unapproved GitLab API endpoint".to_string());
        }
        for attempt in 0..=MAX_RETRIES {
            if self.clock.cancelled() {
                return Err("GitLab request canceled".to_string());
            }
            let response = self.transport.get(&GitLabHttpRequest {
                url: &url,
                bearer: self.token,
            })?;
            if self.clock.cancelled() {
                return Err("GitLab request canceled".to_string());
            }
            if u64::try_from(response.body.len()).unwrap_or(u64::MAX) > MAX_BODY_BYTES {
                return Err("GitLab response exceeds the size limit".to_string());
            }
            if response.status != 429 || attempt == MAX_RETRIES {
                return Ok(response);
            }
            let seconds = retry_after(response.header("Retry-After"), self.clock.now_unix())?;
            if !self.clock.wait(Duration::from_secs(seconds)) {
                return Err("GitLab request canceled".to_string());
            }
        }
        Err("GitLab rate limit exceeded".to_string())
    }
}

fn validate_token(token: &str) -> Result<(), String> {
    if token.is_empty()
        || token
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
    {
        Err("GitLab authentication is invalid; reconnect".to_string())
    } else {
        Ok(())
    }
}

fn parse_json<V: DeserializeOwned>(body: &[u8]) -> Result<V, String> {
    serde_json::from_slice(body).map_err(|_| "Invalid GitLab API response".to_string())
}

pub(crate) fn retry_after(value: Option<&str>, now: i64) -> Result<u64, String> {
    let seconds = value
        .map_or(Some(60), |value| {
            value.trim().parse::<u64>().ok().or_else(|| {
                chrono::DateTime::parse_from_rfc2822(value)
                    .ok()
                    .and_then(|date| {
                        u64::try_from(date.timestamp().saturating_sub(now).max(0)).ok()
                    })
            })
        })
        .ok_or_else(|| "GitLab returned an invalid retry delay".to_string())?;
    if seconds > 60 {
        return Err("GitLab rate limit requires waiting longer; try again later".to_string());
    }
    Ok(seconds.max(1))
}

fn require_success(status: u16) -> Result<(), String> {
    match status {
        200 => Ok(()),
        300..=399 => Err("GitLab API redirect refused".to_string()),
        401 => Err("GitLab authentication expired or was rejected; reconnect".to_string()),
        403 => Err("GitLab access denied; check account permissions".to_string()),
        404 => Err("GitLab resource not found or inaccessible to this account".to_string()),
        429 => Err("GitLab rate limit exceeded; try again later".to_string()),
        _ => Err(format!("GitLab API returned status {status}")),
    }
}

pub(crate) fn encode_component(value: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

pub(crate) fn project_path(repo: &str) -> Result<String, String> {
    let normalized =
        super::mod_downloads::normalize_gitlab_repository(repo).map_err(str::to_string)?;
    Ok(format!("/projects/{}", encode_component(&normalized)))
}

pub(crate) fn gitlab_bearer_allowed(url: &str) -> bool {
    if !url.starts_with("https://gitlab.com/api/v4/")
        || url
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return false;
    }
    let Ok(parsed) = ureq::get(url).request_url() else {
        return false;
    };
    let parsed = parsed.as_url();
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("gitlab.com")
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || parsed.query_pairs().any(|(key, _)| {
            !matches!(
                key.as_ref(),
                "page" | "per_page" | "ref" | "sha" | "recursive" | "order_by" | "sort"
            )
        })
    {
        return false;
    }
    let Some(path) = parsed.path().strip_prefix("/api/v4/") else {
        return false;
    };
    let raw_path = url.split_once('?').map_or(url, |(path, _)| path);
    if raw_path.strip_prefix("https://gitlab.com") != Some(parsed.path()) {
        return false;
    }
    let parts: Vec<_> = path.split('/').collect();
    if parts
        .iter()
        .any(|part| part.is_empty() || matches!(*part, "." | ".."))
    {
        return false;
    }
    match parts.as_slice() {
        ["user"]
        | ["projects", _]
        | ["projects", _, "forks" | "releases"]
        | ["projects", _, "releases", _]
        | ["projects", _, "repository", "tree" | "tags" | "archive.zip"]
        | [
            "projects",
            _,
            "repository",
            "branches" | "tags" | "commits",
            _,
        ]
        | ["projects", _, "repository", "files", _, "raw"] => true,
        ["projects", _, "releases", _, "downloads", ..] => parts.len() >= 6,
        _ => false,
    }
}

pub(crate) fn gitlab_download_bearer_allowed(url: &str) -> bool {
    if !gitlab_bearer_allowed(url) {
        return false;
    }
    let Ok(parsed) = ureq::get(url).request_url() else {
        return false;
    };
    let parsed = parsed.as_url();
    let parts = parsed
        .path()
        .trim_start_matches("/api/v4/")
        .split('/')
        .collect::<Vec<_>>();
    match parts.as_slice() {
        ["projects", _, "repository", "archive.zip"] => {
            let pairs = parsed.query_pairs().collect::<Vec<_>>();
            pairs.len() == 1
                && pairs[0].0 == "sha"
                && pairs[0].1.len() == 40
                && pairs[0].1.bytes().all(|byte| byte.is_ascii_hexdigit())
        }
        ["projects", _, "releases", _, "downloads", ..] => {
            parts.len() >= 6 && parsed.query().is_none()
        }
        _ => false,
    }
}

pub(crate) fn safe_download_url(url: &str) -> bool {
    if url
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return false;
    }
    let Ok(parsed) = ureq::get(url).request_url() else {
        return false;
    };
    let parsed = parsed.as_url();
    parsed.scheme() == "https"
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.fragment().is_none()
        && !parsed.query_pairs().any(|(key, _)| {
            let key = key.to_ascii_lowercase();
            key.contains("token")
                || key.contains("authorization")
                || key.contains("credential")
                || key == "password"
                || key == "access_key"
                || key == "api_key"
        })
}

#[cfg(test)]
pub(super) mod gitlab_backend {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::{
        GitLabClient, GitLabClock, GitLabHttpRequest, GitLabHttpResponse, GitLabTransport,
        UreqGitLabTransport, project_path,
    };

    struct Expected {
        path: String,
        result: Result<GitLabHttpResponse, String>,
    }

    #[derive(Default)]
    pub(in crate::app) struct Fixture {
        pending: RefCell<VecDeque<Expected>>,
        pub(in crate::app) calls: RefCell<Vec<(String, Option<String>)>>,
    }

    impl Fixture {
        pub(in crate::app) fn reply(
            &self,
            path: &str,
            status: u16,
            body: &[u8],
            headers: &[(&str, &str)],
        ) {
            self.pending.borrow_mut().push_back(Expected {
                path: path.to_string(),
                result: Ok(GitLabHttpResponse {
                    status,
                    headers: headers
                        .iter()
                        .map(|(key, value)| (key.to_string(), value.to_string()))
                        .collect(),
                    body: body.to_vec(),
                }),
            });
        }

        pub(in crate::app) fn json(&self, path: &str, body: &Value) {
            self.reply(path, 200, &serde_json::to_vec(body).unwrap(), &[]);
        }

        pub(in crate::app) fn finish(&self) {
            assert!(
                self.pending.borrow().is_empty(),
                "Unconsumed mock responses"
            );
        }
    }

    impl GitLabTransport for Fixture {
        fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabHttpResponse, String> {
            self.calls
                .borrow_mut()
                .push((request.url.to_string(), request.bearer.map(str::to_string)));
            let expected = self
                .pending
                .borrow_mut()
                .pop_front()
                .expect("Unexpected request");
            assert_eq!(
                request.url,
                format!("https://gitlab.com/api/v4{}", expected.path)
            );
            expected.result
        }
    }

    pub(in crate::app) struct Clock {
        pub(in crate::app) canceled: Cell<bool>,
        pub(in crate::app) cancel_wait: Cell<bool>,
        pub(in crate::app) waits: RefCell<Vec<Duration>>,
    }

    impl Default for Clock {
        fn default() -> Self {
            Self {
                canceled: Cell::new(false),
                cancel_wait: Cell::new(false),
                waits: RefCell::new(Vec::new()),
            }
        }
    }

    impl GitLabClock for Clock {
        fn now_unix(&self) -> i64 {
            1_000
        }

        fn wait(&self, duration: Duration) -> bool {
            self.waits.borrow_mut().push(duration);
            if self.cancel_wait.get() {
                self.canceled.set(true);
            }
            !self.canceled.get()
        }

        fn cancelled(&self) -> bool {
            self.canceled.get()
        }
    }

    #[test]
    fn client_encodes_subgroup_and_uses_only_explicit_gitlab_token() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        let path = project_path("Group/子/Project").unwrap();
        assert_eq!(path, "/projects/Group%2F%E5%AD%90%2FProject");
        for token in [None, Some("gitlab-fixture-token")] {
            fixture.json(&path, &json!({"id": 12}));
            let client = GitLabClient::new(&fixture, &clock, token).unwrap();
            assert_eq!(client.get_json::<Value>(&path).unwrap()["id"], 12);
            assert_eq!(fixture.calls.borrow().last().unwrap().1.as_deref(), token);
        }
        fixture.finish();
    }

    #[test]
    fn rejected_endpoints_and_token_inputs_never_reach_transport() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        let client = GitLabClient::new(&fixture, &clock, Some("gitlab-fixture-token")).unwrap();
        for path in [
            "https://evil.invalid/api/v4/user",
            "//evil.invalid/user",
            "/projects/g%2Fp/packages",
            "/projects/g%2Fp/releases?private_token=secret",
            "/projects/g%2Fp#fragment",
            "/oauth/token",
        ] {
            assert!(client.get_json::<Value>(path).is_err(), "{path}");
        }
        for token in ["", "has space", "line\nbreak", "tab\tvalue"] {
            assert!(GitLabClient::new(&fixture, &clock, Some(token)).is_err());
        }
        let transport = UreqGitLabTransport::default();
        for url in [
            "https://gitlab.com.evil.invalid/api/v4/user",
            "https://user@gitlab.com/api/v4/user",
            "http://gitlab.com/api/v4/user",
            "https://gitlab.com/group/project",
            "https://gitlab.com/api/v4/projects/1/packages",
            "https://gitlab.com/api/v4/user?access_token=secret",
        ] {
            let error = transport
                .get(&GitLabHttpRequest {
                    url,
                    bearer: Some("fixture-secret"),
                })
                .unwrap_err();
            assert_eq!(error, "GitLab credentials require an approved API endpoint");
            assert!(!error.contains("fixture-secret"));
        }
        assert!(fixture.calls.borrow().is_empty());
    }

    #[test]
    fn client_distinguishes_status_redirect_missing_and_network_failure() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        let client = GitLabClient::new(&fixture, &clock, Some("fixture-secret")).unwrap();
        for (status, message) in [
            (302, "redirect refused"),
            (401, "authentication expired"),
            (403, "access denied"),
            (404, "not found or inaccessible"),
            (500, "status 500"),
        ] {
            fixture.reply(
                "/user",
                status,
                b"fixture-secret",
                &[("Location", "https://evil.invalid/")],
            );
            let error = client.get_json::<Value>("/user").unwrap_err();
            assert!(error.contains(message), "{error}");
            assert!(!error.contains("fixture-secret"));
        }
        fixture.reply("/user", 404, b"", &[]);
        assert!(
            client
                .get_optional_json::<Value>("/user")
                .unwrap()
                .is_none()
        );
        fixture.reply("/user", 403, b"", &[]);
        assert!(client.get_optional_json::<Value>("/user").is_err());
        fixture.pending.borrow_mut().push_back(Expected {
            path: "/user".to_string(),
            result: Err("mock offline".to_string()),
        });
        assert_eq!(
            client.get_json::<Value>("/user").unwrap_err(),
            "mock offline"
        );
        assert_eq!(fixture.calls.borrow().len(), 8);
        fixture.finish();
    }

    #[test]
    fn collection_follows_only_numeric_pages_and_preserves_query() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        let client = GitLabClient::new(&fixture, &clock, None).unwrap();
        let path = "/projects/g%2Fp/repository/tree?recursive=true&ref=Case%2FRef";
        fixture.reply(
            &format!("{path}&per_page=100&page=1"),
            200,
            b"[1]",
            &[("x-next-page", "2")],
        );
        fixture.reply(
            &format!("{path}&per_page=100&page=2"),
            200,
            b"[2]",
            &[("X-Next-Page", "")],
        );
        assert_eq!(client.collect::<u32>(path, 3).unwrap(), vec![1, 2]);
        fixture.finish();
    }

    #[test]
    fn collection_handles_headerless_full_page_and_rejects_bad_continuations() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        let client = GitLabClient::new(&fixture, &clock, None).unwrap();
        let path = "/projects/g%2Fp/releases";
        fixture.json(&format!("{path}?per_page=100&page=1"), &json!(vec![1; 100]));
        fixture.json(&format!("{path}?per_page=100&page=2"), &json!([]));
        assert_eq!(client.collect::<u32>(path, 2).unwrap().len(), 100);
        for next in ["1", "3", "https://evil.invalid/page", "-1"] {
            fixture.reply(
                &format!("{path}?per_page=100&page=1"),
                200,
                b"[]",
                &[("X-Next-Page", next)],
            );
            assert!(
                client
                    .collect::<Value>(path, 2)
                    .unwrap_err()
                    .contains("continuation")
            );
        }
        fixture.reply(
            &format!("{path}?per_page=100&page=1"),
            200,
            b"[]",
            &[("X-Next-Page", "2")],
        );
        assert!(
            client
                .collect::<Value>(path, 1)
                .unwrap_err()
                .contains("pagination limit")
        );
        fixture.json(&format!("{path}?per_page=100&page=1"), &json!(vec![1; 101]));
        assert!(
            client
                .collect::<u32>(path, 2)
                .unwrap_err()
                .contains("item limit")
        );
        for bound in [0, 11] {
            assert!(client.collect::<Value>(path, bound).is_err());
        }
        fixture.finish();
    }

    #[test]
    fn malformed_and_oversized_responses_are_rejected() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        let client = GitLabClient::new(&fixture, &clock, None).unwrap();
        fixture.reply("/user", 200, b"{bad", &[]);
        assert_eq!(
            client.get_json::<Value>("/user").unwrap_err(),
            "Invalid GitLab API response"
        );
        fixture.reply("/user", 200, &vec![b'x'; 2 * 1024 * 1024 + 1], &[]);
        assert!(
            client
                .get_json::<Value>("/user")
                .unwrap_err()
                .contains("size limit")
        );
        fixture.reply(
            "/projects/g%2Fp/repository/files/setup.tp2/raw?ref=abc",
            200,
            b"VERSION ~v1~",
            &[],
        );
        assert!(
            client
                .get_text("/projects/g%2Fp/repository/files/setup.tp2/raw?ref=abc", 3)
                .unwrap_err()
                .contains("source file exceeds")
        );
        fixture.finish();
    }

    #[test]
    fn retry_after_numeric_date_and_missing_use_fake_clock() {
        for (header, expected) in [
            (Some("3"), 3),
            (Some("Thu, 01 Jan 1970 00:17:00 GMT"), 20),
            (None, 60),
        ] {
            let fixture = Fixture::default();
            let clock = Clock::default();
            let headers = header.map_or_default(|value| vec![("Retry-After", value)]);
            fixture.reply("/user", 429, b"", &headers);
            fixture.json("/user", &json!({"id": 1}));
            let client = GitLabClient::new(&fixture, &clock, None).unwrap();
            assert!(client.get_json::<Value>("/user").is_ok());
            assert_eq!(*clock.waits.borrow(), vec![Duration::from_secs(expected)]);
            assert_eq!(fixture.calls.borrow().len(), 2);
            fixture.finish();
        }
    }

    #[test]
    fn retry_limits_and_invalid_delays_stop_without_real_waits() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        let client = GitLabClient::new(&fixture, &clock, None).unwrap();
        for _ in 0..3 {
            fixture.reply("/user", 429, b"", &[("Retry-After", "1")]);
        }
        assert!(
            client
                .get_json::<Value>("/user")
                .unwrap_err()
                .contains("rate limit exceeded")
        );
        assert_eq!(clock.waits.borrow().len(), 2);
        for delay in ["61", "invalid"] {
            fixture.reply("/user", 429, b"", &[("Retry-After", delay)]);
            assert!(client.get_json::<Value>("/user").is_err());
        }
        assert_eq!(fixture.calls.borrow().len(), 5);
        assert_eq!(clock.waits.borrow().len(), 2);
        fixture.finish();
    }

    #[test]
    fn cancellation_before_request_and_during_retry_prevents_further_requests() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        let client = GitLabClient::new(&fixture, &clock, None).unwrap();
        clock.canceled.set(true);
        assert!(
            client
                .get_json::<Value>("/user")
                .unwrap_err()
                .contains("canceled")
        );
        assert!(fixture.calls.borrow().is_empty());
        clock.canceled.set(false);
        clock.cancel_wait.set(true);
        fixture.reply("/user", 429, b"", &[("Retry-After", "1")]);
        assert!(
            client
                .get_json::<Value>("/user")
                .unwrap_err()
                .contains("canceled")
        );
        assert_eq!(fixture.calls.borrow().len(), 1);
        assert_eq!(clock.waits.borrow().len(), 1);
        fixture.finish();
    }

    #[test]
    fn cancellation_during_transport_discards_successful_response() {
        struct CancelOnReply<'a> {
            fixture: &'a Fixture,
            clock: &'a Clock,
        }
        impl GitLabTransport for CancelOnReply<'_> {
            fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabHttpResponse, String> {
                let result = self.fixture.get(request);
                self.clock.canceled.set(true);
                result
            }
        }
        let fixture = Fixture::default();
        let clock = Clock::default();
        fixture.json("/user", &json!({"id": 1}));
        let transport = CancelOnReply {
            fixture: &fixture,
            clock: &clock,
        };
        let client = GitLabClient::new(&transport, &clock, None).unwrap();
        assert!(
            client
                .get_json::<Value>("/user")
                .unwrap_err()
                .contains("canceled")
        );
        fixture.finish();
    }
}
