// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};

use super::GitLabSession;

use super::app_step1_gitlab_oauth::{self as oauth, GitLabOAuthTransport};
use super::app_step2_update_gitlab_http::{GitLabClock, GitLabTransport};

pub(super) trait GitLabCredentialStore: Send + Sync {
    fn load(&self) -> Result<Option<String>, String>;
    fn write(&self, record: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

#[derive(Default)]
struct KeyringGitLabStore {
    entry: OnceLock<keyring::Entry>,
}

impl KeyringGitLabStore {
    fn entry(&self) -> Result<&keyring::Entry, String> {
        if let Some(entry) = self.entry.get() {
            return Ok(entry);
        }
        #[cfg(not(test))]
        let entry = keyring::Entry::new("BIO", "gitlab-oauth");
        #[cfg(test)]
        let entry = keyring::mock::default_credential_builder()
            .build(None, "BIO", "gitlab-oauth")
            .map(keyring::Entry::new_with_credential);
        let entry = entry.map_err(|_| "GitLab secure storage is unavailable".to_string())?;
        let _ = self.entry.set(entry);
        self.entry
            .get()
            .ok_or_else(|| "GitLab secure storage is unavailable".to_string())
    }
}

impl GitLabCredentialStore for KeyringGitLabStore {
    fn load(&self) -> Result<Option<String>, String> {
        match self.entry()?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err("GitLab secure storage could not be read".to_string()),
        }
    }

    fn write(&self, record: &str) -> Result<(), String> {
        self.entry()?
            .set_password(record)
            .map_err(|_| "GitLab secure storage could not be updated".to_string())
    }

    fn delete(&self) -> Result<(), String> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err("GitLab secure storage could not be cleared".to_string()),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GitLabTokenRecord {
    pub(super) version: u8,
    pub(super) access_token: String,
    pub(super) refresh_token: Option<String>,
    pub(super) issued_at: i64,
    pub(super) expires_at: i64,
    pub(super) client_id: String,
}

impl fmt::Debug for GitLabTokenRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GitLabTokenRecord")
            .field("version", &self.version)
            .field("issued_at", &self.issued_at)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl GitLabTokenRecord {
    pub(super) fn decode(value: &str, client_id: &str) -> Result<Self, String> {
        let record: Self = serde_json::from_str(value)
            .map_err(|_| "GitLab stored authorization is malformed; reconnect".to_string())?;
        record.validate(client_id)?;
        Ok(record)
    }

    pub(super) fn validate(&self, client_id: &str) -> Result<(), String> {
        if self.version != 1 {
            return Err(
                "GitLab stored authorization version is unsupported; reconnect".to_string(),
            );
        }
        if self.client_id != client_id {
            return Err(
                "GitLab authorization belongs to a different application; reconnect".to_string(),
            );
        }
        validate_secret(&self.access_token)?;
        if let Some(token) = &self.refresh_token {
            validate_secret(token)?;
        }
        if self.issued_at < 0 || self.expires_at <= self.issued_at {
            return Err("GitLab authorization expiry is invalid; reconnect".to_string());
        }
        Ok(())
    }
}

pub(super) fn validate_secret(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 8192
        || value.chars().any(char::is_whitespace)
        || value.chars().any(char::is_control)
    {
        return Err("GitLab authorization contains an invalid credential; reconnect".to_string());
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct GitLabSessionTicket {
    pub(super) generation: u64,
    pub(super) cancel: Arc<AtomicBool>,
}

impl GitLabSessionTicket {
    pub(super) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

#[derive(Clone)]
pub(super) struct GitLabCredentialSnapshot {
    pub(super) token: String,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) generation: u64,
    pub(super) login: String,
}

impl fmt::Debug for GitLabCredentialSnapshot {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GitLabCredentialSnapshot")
            .field("generation", &self.generation)
            .field("login", &self.login)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct GitLabSessionView {
    pub(super) generation: u64,
    pub(super) login: String,
    pub(super) running: bool,
    pub(super) failure: Option<String>,
    pub(super) anonymous_allowed: bool,
}

pub(super) struct SessionState {
    view: GitLabSessionView,
    cancel: Arc<AtomicBool>,
    loaded: bool,
    record: Option<GitLabTokenRecord>,
    saved_account: bool,
}

impl SessionState {
    const fn set_saved_account(&mut self, saved: bool) {
        self.saved_account = saved;
        self.view.anonymous_allowed = !saved;
    }
}

impl Default for GitLabSession {
    fn default() -> Self {
        Self::new(Arc::new(KeyringGitLabStore::default()))
    }
}

impl GitLabSession {
    pub(in crate::app) fn new(store: Arc<dyn GitLabCredentialStore>) -> Self {
        Self {
            store,
            state: Mutex::new(SessionState {
                view: GitLabSessionView {
                    anonymous_allowed: true,
                    ..GitLabSessionView::default()
                },
                cancel: Arc::new(AtomicBool::new(false)),
                loaded: false,
                record: None,
                saved_account: false,
            }),
            refresh: Mutex::new(()),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, SessionState>, String> {
        self.state
            .lock()
            .map_err(|_| "GitLab session is unavailable".to_string())
    }

    pub(in crate::app) fn view(&self) -> Option<GitLabSessionView> {
        self.state.try_lock().ok().map(|state| state.view.clone())
    }

    pub(in crate::app) fn begin(&self, restore: bool) -> Result<GitLabSessionTicket, String> {
        let mut state = self.lock()?;
        state.cancel.store(true, Ordering::Release);
        state.cancel = Arc::new(AtomicBool::new(false));
        state.view.generation = state.view.generation.wrapping_add(1).max(1);
        state.view.login.clear();
        state.view.failure = None;
        state.view.running = true;
        state.loaded = !restore;
        state.record = None;
        let saved = restore || state.saved_account;
        state.set_saved_account(saved);
        Ok(GitLabSessionTicket {
            generation: state.view.generation,
            cancel: Arc::clone(&state.cancel),
        })
    }

    fn require_current(state: &SessionState, ticket: &GitLabSessionTicket) -> Result<(), String> {
        if state.view.generation != ticket.generation || ticket.cancelled() {
            return Err("GitLab authorization canceled".to_string());
        }
        Ok(())
    }

    pub(in crate::app) fn is_current(&self, ticket: &GitLabSessionTicket) -> bool {
        self.lock()
            .is_ok_and(|state| Self::require_current(&state, ticket).is_ok())
    }

    pub(in crate::app) fn generation_is_current(&self, generation: u64) -> bool {
        self.lock()
            .is_ok_and(|state| state.view.generation == generation)
    }

    pub(in crate::app) fn snapshot_is_current(&self, snapshot: &GitLabCredentialSnapshot) -> bool {
        self.lock().is_ok_and(|state| {
            !snapshot.cancel.load(Ordering::Acquire)
                && state.view.generation == snapshot.generation
                && state.view.failure.is_none()
                && state.view.login == snapshot.login
                && state.record.is_some()
        })
    }

    pub(in crate::app) fn clear_store(&self, ticket: &GitLabSessionTicket) -> Result<(), String> {
        let mut state = self.lock()?;
        Self::require_current(&state, ticket)?;
        self.store
            .delete()
            .map_err(|_| "GitLab secure storage could not be cleared".to_string())?;
        state.set_saved_account(false);
        drop(state);
        Ok(())
    }

    pub(in crate::app) fn finish_empty(&self, ticket: &GitLabSessionTicket) -> Result<(), String> {
        let mut state = self.lock()?;
        Self::require_current(&state, ticket)?;
        state.loaded = true;
        state.record = None;
        state.set_saved_account(false);
        state.view.login.clear();
        state.view.running = false;
        drop(state);
        Ok(())
    }

    pub(in crate::app) fn fail(&self, ticket: &GitLabSessionTicket, error: &str) {
        if let Ok(mut state) = self.lock()
            && Self::require_current(&state, ticket).is_ok()
        {
            state.record = None;
            state.loaded = true;
            state.view.running = false;
            state.view.login.clear();
            state.view.failure = Some(error.to_string());
        }
    }

    pub(in crate::app) fn commit(
        &self,
        ticket: &GitLabSessionTicket,
        record: GitLabTokenRecord,
        login: String,
        persist: bool,
    ) -> Result<GitLabCredentialSnapshot, String> {
        let serialized = serde_json::to_string(&record)
            .map_err(|_| "GitLab authorization could not be encoded".to_string())?;
        let mut state = self.lock()?;
        Self::require_current(&state, ticket)?;
        if persist {
            self.store
                .write(&serialized)
                .map_err(|_| "GitLab secure storage could not be updated".to_string())?;
        }
        let snapshot = GitLabCredentialSnapshot {
            token: record.access_token.clone(),
            cancel: Arc::clone(&ticket.cancel),
            generation: ticket.generation,
            login: login.clone(),
        };
        state.record = Some(record);
        state.loaded = true;
        state.set_saved_account(true);
        state.view.running = false;
        state.view.login = login;
        state.view.failure = None;
        drop(state);
        Ok(snapshot)
    }

    pub(in crate::app) fn credentials<
        T: GitLabOAuthTransport,
        A: GitLabTransport,
        C: GitLabClock,
    >(
        &self,
        client_id: Option<&str>,
        transport: &T,
        api: &A,
        clock: &C,
    ) -> Result<Option<GitLabCredentialSnapshot>, String> {
        let client_id = oauth::require_client_id(client_id)?;
        let _flight = self
            .refresh
            .lock()
            .map_err(|_| "GitLab refresh is unavailable".to_string())?;
        let ticket = {
            let state = self.lock()?;
            if state.view.running {
                if !state.saved_account {
                    return Ok(None);
                }
                return Err("GitLab authorization is pending".to_string());
            }
            GitLabSessionTicket {
                generation: state.view.generation,
                cancel: Arc::clone(&state.cancel),
            }
        };
        let result = self.resolve(&ticket, client_id, transport, api, clock);
        if result.is_err() && self.anonymous_allowed_for(&ticket) {
            return Ok(None);
        }
        result
    }

    fn anonymous_allowed_for(&self, ticket: &GitLabSessionTicket) -> bool {
        self.lock()
            .is_ok_and(|state| state.view.generation == ticket.generation && !state.saved_account)
    }

    pub(in crate::app) fn restore<T: GitLabOAuthTransport, A: GitLabTransport, C: GitLabClock>(
        &self,
        ticket: &GitLabSessionTicket,
        client_id: Option<&str>,
        transport: &T,
        api: &A,
        clock: &C,
    ) -> Result<Option<GitLabCredentialSnapshot>, String> {
        let client_id = oauth::require_client_id(client_id)?;
        let _flight = self
            .refresh
            .lock()
            .map_err(|_| "GitLab refresh is unavailable".to_string())?;
        self.resolve(ticket, client_id, transport, api, clock)
    }

    fn resolve<T: GitLabOAuthTransport, A: GitLabTransport, C: GitLabClock>(
        &self,
        ticket: &GitLabSessionTicket,
        client_id: &str,
        transport: &T,
        api: &A,
        clock: &C,
    ) -> Result<Option<GitLabCredentialSnapshot>, String> {
        let result = self.resolve_inner(ticket, client_id, transport, api, clock);
        if let Err(error) = &result {
            self.fail(ticket, error);
        }
        result
    }

    fn resolve_inner<T: GitLabOAuthTransport, A: GitLabTransport, C: GitLabClock>(
        &self,
        ticket: &GitLabSessionTicket,
        client_id: &str,
        transport: &T,
        api: &A,
        clock: &C,
    ) -> Result<Option<GitLabCredentialSnapshot>, String> {
        let (loaded, record, login) = {
            let state = self.lock()?;
            Self::require_current(&state, ticket)?;
            if let Some(error) = &state.view.failure {
                if !state.saved_account {
                    return Ok(None);
                }
                return Err(error.clone());
            }
            (state.loaded, state.record.clone(), state.view.login.clone())
        };
        let record = if loaded {
            record
        } else {
            let stored = self.store.load();
            {
                let mut state = self.lock()?;
                Self::require_current(&state, ticket)?;
                state.set_saved_account(matches!(stored, Ok(Some(_))));
            }
            stored
                .map_err(|_| "GitLab secure storage could not be read".to_string())?
                .map(|value| GitLabTokenRecord::decode(&value, client_id))
                .transpose()?
        };
        let Some(mut record) = record else {
            self.finish_empty(ticket)?;
            return Ok(None);
        };
        record.validate(client_id)?;
        if record.issued_at > clock.now_unix().saturating_add(300) {
            return Err(
                "GitLab stored authorization has an invalid issue time; reconnect".to_string(),
            );
        }
        if !self.is_current(ticket) || clock.cancelled() {
            return Err("GitLab authorization canceled".to_string());
        }
        let refresh = clock.now_unix() >= record.expires_at;
        if loaded && !refresh && !login.is_empty() {
            return Ok(Some(GitLabCredentialSnapshot {
                token: record.access_token,
                cancel: Arc::clone(&ticket.cancel),
                generation: ticket.generation,
                login,
            }));
        }
        {
            let mut state = self.lock()?;
            Self::require_current(&state, ticket)?;
            state.view.running = true;
        }
        if refresh {
            let refresh_token = record
                .refresh_token
                .as_deref()
                .ok_or_else(|| "GitLab authorization expired; reconnect".to_string())?;
            record =
                oauth::refresh_gitlab_token(transport, clock, ticket, client_id, refresh_token)?;
        }
        let login = oauth::validate_gitlab_identity(api, clock, ticket, &record.access_token)?;
        if record.expires_at <= clock.now_unix() {
            return Err("GitLab authorization expired; reconnect".to_string());
        }
        self.commit(ticket, record, login, refresh).map(Some)
    }
}

impl Drop for GitLabSession {
    fn drop(&mut self) {
        if let Ok(state) = self.state.get_mut() {
            state.cancel.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod gitlab_auth_tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::app::app_step1_gitlab_oauth::gitlab_auth_tests::{
        ACCESS, CLIENT, Clock, REFRESH, Script, record, snapshot_is_redacted, token,
    };
    use crate::app::{GitLabAuthTestStore as Store, gitlab_auth_test_session as make_session};

    fn seed(store: &Store, value: &GitLabTokenRecord) {
        *store.value.lock().unwrap() = Some(serde_json::to_string(value).unwrap());
    }

    #[test]
    fn versioned_record_roundtrip_rejects_bad_version_context_expiry_and_secrets() {
        for refresh in [None, Some(REFRESH)] {
            let original = record(2000, refresh);
            let encoded = serde_json::to_string(&original).unwrap();
            let decoded = GitLabTokenRecord::decode(&encoded, CLIENT).unwrap();
            assert_eq!(decoded.access_token, ACCESS);
            assert_eq!(decoded.refresh_token.as_deref(), refresh);
            assert_eq!(
                serde_json::to_value(&decoded).unwrap(),
                json!({"version":1,"access_token":ACCESS,
                "refresh_token":refresh,"issued_at":100,"expires_at":2000,"client_id":CLIENT})
            );
            assert!(!format!("{decoded:?}").contains(ACCESS));
            assert!(!format!("{decoded:?}").contains(REFRESH));
        }
        for (field, value) in [
            ("version", json!(2)),
            ("client_id", json!("other-client")),
            ("access_token", json!("")),
            ("refresh_token", json!("line\nbreak")),
            ("issued_at", json!(-1)),
            ("expires_at", json!(100)),
            ("extra", json!(ACCESS)),
        ] {
            let mut value_record = serde_json::to_value(record(2000, Some(REFRESH))).unwrap();
            value_record[field] = value;
            let error = GitLabTokenRecord::decode(&value_record.to_string(), CLIENT).unwrap_err();
            assert!(!error.contains(ACCESS));
            assert!(!error.contains(REFRESH));
        }
        assert!(GitLabTokenRecord::decode("{broken", CLIENT).is_err());
    }

    #[test]
    fn missing_and_unreadable_store_are_public_none_but_corrupt_store_is_an_error() {
        let store = Arc::new(Store::default());
        let session = make_session(&store);
        let script = Script::default();
        let clock = Clock::default();
        assert!(
            session
                .credentials(Some(CLIENT), &script, &script, &clock)
                .unwrap()
                .is_none()
        );
        assert_eq!(*store.calls.lock().unwrap(), vec!["load"]);
        assert!(
            session
                .credentials(Some(CLIENT), &script, &script, &clock)
                .unwrap()
                .is_none()
        );
        assert_eq!(*store.calls.lock().unwrap(), vec!["load"]);
        script.finish();
        for failure in ["load", "corrupt"] {
            let store = Arc::new(Store::default());
            if failure == "load" {
                *store.fail.lock().unwrap() = Some("load");
            } else {
                *store.value.lock().unwrap() = Some("{broken".to_string());
            }
            let session = make_session(&store);
            let script = Script::default();
            for _ in 0..2 {
                let result = session.credentials(Some(CLIENT), &script, &script, &clock);
                if failure == "load" {
                    assert!(result.unwrap().is_none());
                } else {
                    assert!(!result.unwrap_err().contains(ACCESS));
                }
            }
            let view = session.view().unwrap();
            assert!(!view.failure.unwrap().contains(ACCESS));
            assert_eq!(view.anonymous_allowed, failure == "load");
            assert_eq!(*store.calls.lock().unwrap(), vec!["load"]);
            assert!(script.calls.lock().unwrap().is_empty());
            assert!(script.api_calls.lock().unwrap().is_empty());
            script.finish();
        }
    }

    #[test]
    fn restore_load_error_reports_failure_then_requests_go_signed_out() {
        let store = Arc::new(Store::default());
        *store.fail.lock().unwrap() = Some("load");
        let session = make_session(&store);
        let script = Script::default();
        let clock = Clock::default();
        let ticket = session.begin(true).unwrap();
        let error = session
            .restore(&ticket, Some(CLIENT), &script, &script, &clock)
            .unwrap_err();
        assert_eq!(error, "GitLab secure storage could not be read");
        let view = session.view().unwrap();
        assert_eq!(view.failure.as_deref(), Some(error.as_str()));
        assert!(view.anonymous_allowed);
        assert!(!view.running);
        assert!(
            session
                .credentials(Some(CLIENT), &script, &script, &clock)
                .unwrap()
                .is_none()
        );
        assert_eq!(*store.calls.lock().unwrap(), vec!["load"]);
        script.finish();
    }

    #[test]
    fn restore_pending_with_saved_account_still_waits() {
        let store = Arc::new(Store::default());
        seed(&store, &record(2000, Some(REFRESH)));
        let session = make_session(&store);
        let script = Script::default();
        session.begin(true).unwrap();
        let view = session.view().unwrap();
        assert!(view.running);
        assert!(!view.anonymous_allowed);
        assert_eq!(
            session
                .credentials(Some(CLIENT), &script, &script, &Clock::default())
                .unwrap_err(),
            "GitLab authorization is pending"
        );
        assert!(store.calls.lock().unwrap().is_empty());
        assert!(script.calls.lock().unwrap().is_empty());
        assert!(script.api_calls.lock().unwrap().is_empty());
        script.finish();
    }

    #[test]
    fn interactive_sign_in_pending_or_failed_without_saved_account_is_signed_out() {
        for failed in [false, true] {
            let store = Arc::new(Store::default());
            let session = make_session(&store);
            let script = Script::default();
            let ticket = session.begin(false).unwrap();
            session.clear_store(&ticket).unwrap();
            if failed {
                session.fail(&ticket, "GitLab authorization was denied");
            }
            let view = session.view().unwrap();
            assert!(view.anonymous_allowed);
            assert_eq!(view.running, !failed);
            assert!(
                session
                    .credentials(Some(CLIENT), &script, &script, &Clock::default())
                    .unwrap()
                    .is_none()
            );
            assert_eq!(*store.calls.lock().unwrap(), vec!["delete"]);
            script.finish();
        }
    }

    #[test]
    fn restore_validates_once_and_reuses_same_shared_persistent_record() {
        let store = Arc::new(Store::default());
        seed(&store, &record(2000, Some(REFRESH)));
        let script = Script::default();
        let clock = Clock::default();
        script.user(200, &json!({"username":"gitlab-only"}));
        let first = make_session(&store);
        let ticket = first.begin(true).unwrap();
        let snapshot = first
            .restore(&ticket, Some(CLIENT), &script, &script, &clock)
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.login, "gitlab-only");
        assert_eq!(snapshot.token, ACCESS);
        snapshot_is_redacted(&snapshot);
        let reused = first
            .credentials(Some(CLIENT), &script, &script, &clock)
            .unwrap()
            .unwrap();
        assert_eq!(reused.generation, ticket.generation);
        assert_eq!(script.api_calls.lock().unwrap().len(), 1);
        script.user(200, &json!({"username":"gitlab-only"}));
        let second = make_session(&store);
        let ticket = second.begin(true).unwrap();
        assert_eq!(
            second
                .restore(&ticket, Some(CLIENT), &script, &script, &clock)
                .unwrap()
                .unwrap()
                .token,
            ACCESS
        );
        assert_eq!(*store.calls.lock().unwrap(), vec!["load", "load"]);
        assert!(script.calls.lock().unwrap().is_empty());
        script.finish();
    }

    #[test]
    fn expired_without_refresh_requires_reconnect_never_anonymous() {
        let store = Arc::new(Store::default());
        seed(&store, &record(999, None));
        let session = make_session(&store);
        let script = Script::default();
        let error = session
            .credentials(Some(CLIENT), &script, &script, &Clock::default())
            .unwrap_err();
        assert!(error.contains("expired; reconnect"));
        assert_eq!(session.view().unwrap().login, "");
        assert!(script.calls.lock().unwrap().is_empty());
        assert!(script.api_calls.lock().unwrap().is_empty());
        script.finish();
    }

    #[test]
    fn refresh_grant_rotates_atomically_and_drops_omitted_old_refresh() {
        for rotated in [None, Some("rotated-refresh-secret")] {
            let store = Arc::new(Store::default());
            seed(&store, &record(999, Some(REFRESH)));
            let session = make_session(&store);
            let script = Script::default();
            let clock = Clock::default();
            script.reply(200, &token("rotated-access-secret", rotated));
            script.user(200, &json!({"username":"gitlab-only"}));
            let snapshot = session
                .credentials(Some(CLIENT), &script, &script, &clock)
                .unwrap()
                .unwrap();
            assert_eq!(snapshot.token, "rotated-access-secret");
            assert_eq!(
                *script.calls.lock().unwrap(),
                vec![(
                    "https://gitlab.com/oauth/token".to_string(),
                    vec![
                        ("client_id".to_string(), CLIENT.to_string()),
                        ("grant_type".to_string(), "refresh_token".to_string()),
                        ("refresh_token".to_string(), REFRESH.to_string())
                    ]
                )]
            );
            assert_eq!(
                *script.api_calls.lock().unwrap(),
                vec![(
                    "https://gitlab.com/api/v4/user".to_string(),
                    Some("rotated-access-secret".to_string())
                )]
            );
            let saved =
                GitLabTokenRecord::decode(store.value.lock().unwrap().as_ref().unwrap(), CLIENT)
                    .unwrap();
            assert_eq!(saved.access_token, "rotated-access-secret");
            assert_eq!(saved.refresh_token.as_deref(), rotated);
            assert_eq!(*store.calls.lock().unwrap(), vec!["load", "write"]);
            assert_eq!(
                session
                    .credentials(Some(CLIENT), &script, &script, &clock)
                    .unwrap()
                    .unwrap()
                    .token,
                snapshot.token
            );
            assert_eq!(script.calls.lock().unwrap().len(), 1);
            script.finish();
        }
    }

    #[test]
    fn refresh_rejection_malformed_identity_and_write_failures_stay_errors() {
        for failure in ["revoked", "malformed", "identity", "write"] {
            let store = Arc::new(Store::default());
            seed(&store, &record(999, Some(REFRESH)));
            let original = store.value.lock().unwrap().clone();
            let session = make_session(&store);
            let script = Script::default();
            match failure {
                "revoked" => script.reply(
                    400,
                    &json!({"error":"invalid_grant","error_description":REFRESH}),
                ),
                "malformed" => script.reply(200, &json!({"access_token":ACCESS})),
                _ => {
                    script.reply(200, &token("new-secret", Some("new-refresh-secret")));
                    script.user(
                        if failure == "identity" { 401 } else { 200 },
                        &json!({"username":"gitlab-only"}),
                    );
                }
            }
            if failure == "write" {
                *store.fail.lock().unwrap() = Some("write");
            }
            let error = session
                .credentials(Some(CLIENT), &script, &script, &Clock::default())
                .unwrap_err();
            assert!(!error.contains(ACCESS));
            assert!(!error.contains(REFRESH));
            assert_eq!(*store.value.lock().unwrap(), original);
            assert_eq!(session.view().unwrap().login, "");
            assert!(
                session
                    .credentials(Some(CLIENT), &script, &script, &Clock::default())
                    .is_err()
            );
            assert_eq!(script.calls.lock().unwrap().len(), 1);
            script.finish();
        }
    }

    #[test]
    fn restore_and_refresh_disconnect_before_commit_cannot_resurrect() {
        for expired in [false, true] {
            let store = Arc::new(Store::default());
            seed(
                &store,
                &record(if expired { 999 } else { 2000 }, Some(REFRESH)),
            );
            let session = make_session(&store);
            let ticket = session.begin(true).unwrap();
            let script = Script::default();
            if expired {
                script.reply(
                    200,
                    &token("late-access-secret", Some("late-refresh-secret")),
                );
            }
            script.user(200, &json!({"username":"late-user"}));
            let current = session.clone();
            *script.user_hook.lock().unwrap() = Some(Box::new(move || {
                let disconnect = current.begin(false).unwrap();
                current.clear_store(&disconnect).unwrap();
                current.finish_empty(&disconnect).unwrap();
            }));
            assert!(
                session
                    .restore(&ticket, Some(CLIENT), &script, &script, &Clock::default())
                    .unwrap_err()
                    .contains("canceled")
            );
            assert_eq!(*store.calls.lock().unwrap(), vec!["load", "delete"]);
            assert!(store.value.lock().unwrap().is_none());
            assert!(
                session
                    .credentials(Some(CLIENT), &script, &script, &Clock::default())
                    .unwrap()
                    .is_none()
            );
            assert_eq!(session.view().unwrap().login, "");
            script.finish();
        }
    }

    #[test]
    fn gitlab_gl6_restore_refresh_cancel_reconnect_before_commit_cannot_resurrect() {
        for expired in [false, true] {
            for reconnect in [false, true] {
                let store = Arc::new(Store::default());
                seed(
                    &store,
                    &record(if expired { 999 } else { 2000 }, Some(REFRESH)),
                );
                let original = store.value.lock().unwrap().clone();
                let session = make_session(&store);
                let ticket = session.begin(true).unwrap();
                let script = Script::default();
                if expired {
                    script.reply(
                        200,
                        &token("late-access-secret", Some("late-refresh-secret")),
                    );
                }
                script.user(200, &json!({"username":"late-user"}));
                let current = Arc::clone(&session);
                let cancel = Arc::clone(&ticket.cancel);
                *script.user_hook.lock().unwrap() = Some(Box::new(move || {
                    if reconnect {
                        current.begin(false).unwrap();
                    } else {
                        cancel.store(true, Ordering::Release);
                    }
                }));
                assert!(
                    session
                        .restore(&ticket, Some(CLIENT), &script, &script, &Clock::default())
                        .unwrap_err()
                        .contains("canceled")
                );
                assert_eq!(*store.calls.lock().unwrap(), vec!["load"]);
                assert_eq!(*store.value.lock().unwrap(), original);
                assert_eq!(session.view().unwrap().login, "");
                assert!(!session.is_current(&ticket));
                script.finish();
            }
        }
    }

    #[test]
    fn active_snapshot_survives_refresh_only_for_the_same_account() {
        for login in ["fixture-user", "replacement-user"] {
            let store = Arc::new(Store::default());
            let session = make_session(&store);
            let ticket = session.begin(false).unwrap();
            let snapshot = session
                .commit(
                    &ticket,
                    record(900, Some(REFRESH)),
                    "fixture-user".to_string(),
                    false,
                )
                .unwrap();
            let script = Script::default();
            script.reply(200, &token("rotated-access", Some("rotated-refresh")));
            script.user(200, &json!({"username":login}));
            let current = Arc::clone(&session);
            let active = snapshot.clone();
            *script.post_hook.lock().unwrap() = Some(Box::new(move || {
                assert!(current.view().unwrap().running);
                assert!(current.snapshot_is_current(&active));
            }));
            session
                .credentials(Some(CLIENT), &script, &script, &Clock::default())
                .unwrap();
            assert_eq!(
                session.snapshot_is_current(&snapshot),
                login == "fixture-user"
            );
            script.finish();
        }
    }

    #[test]
    fn commit_then_disconnect_deletes_record_and_invalidates_old_ticket() {
        let store = Arc::new(Store::default());
        let session = make_session(&store);
        let connected = session.begin(false).unwrap();
        let snapshot = session
            .commit(
                &connected,
                record(2000, Some(REFRESH)),
                "gitlab-only".to_string(),
                true,
            )
            .unwrap();
        assert!(session.snapshot_is_current(&snapshot));
        let disconnected = session.begin(false).unwrap();
        assert_ne!(snapshot.generation, disconnected.generation);
        assert!(snapshot.cancel.load(Ordering::Acquire));
        assert!(!session.snapshot_is_current(&snapshot));
        session.clear_store(&disconnected).unwrap();
        session.finish_empty(&disconnected).unwrap();
        assert!(!session.is_current(&connected));
        assert!(
            session
                .commit(
                    &connected,
                    record(2000, None),
                    "late-user".to_string(),
                    true
                )
                .is_err()
        );
        assert_eq!(*store.calls.lock().unwrap(), vec!["write", "delete"]);
        assert!(store.value.lock().unwrap().is_none());
    }

    #[test]
    fn disconnect_delete_failure_invalidates_memory_and_reports_honestly() {
        let store = Arc::new(Store::default());
        let session = make_session(&store);
        let connected = session.begin(false).unwrap();
        session
            .commit(
                &connected,
                record(2000, None),
                "gitlab-only".to_string(),
                true,
            )
            .unwrap();
        *store.fail.lock().unwrap() = Some("delete");
        let disconnected = session.begin(false).unwrap();
        let error = session.clear_store(&disconnected).unwrap_err();
        session.fail(&disconnected, &error);
        assert!(!error.contains(ACCESS));
        assert!(
            session
                .view()
                .unwrap()
                .failure
                .unwrap()
                .contains("could not be cleared")
        );
        assert_eq!(session.view().unwrap().login, "");
        let script = Script::default();
        assert!(
            session
                .credentials(Some(CLIENT), &script, &script, &Clock::default())
                .is_err()
        );
        assert!(store.value.lock().unwrap().is_some());
        script.finish();
    }

    type CredentialResult = Result<Option<GitLabCredentialSnapshot>, String>;

    struct Workers {
        release: Option<mpsc::Sender<()>>,
        handles: Vec<JoinHandle<CredentialResult>>,
    }

    impl Drop for Workers {
        fn drop(&mut self) {
            if let Some(release) = self.release.take() {
                let _ = release.send(());
            }
            for handle in self.handles.drain(..) {
                let _ = handle.join();
            }
        }
    }

    #[test]
    fn simultaneous_credentials_share_one_refresh_and_coherent_generation() {
        let store = Arc::new(Store::default());
        seed(&store, &record(999, Some(REFRESH)));
        let session = make_session(&store);
        let script = Arc::new(Script::default());
        script.reply(200, &token("single-refresh-secret", None));
        script.user(200, &json!({"username":"gitlab-only"}));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *script.post_hook.lock().unwrap() = Some(Box::new(move || {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }));
        let (ready_tx, ready_rx) = mpsc::channel();
        let mut workers = Workers {
            release: Some(release_tx),
            handles: vec![],
        };
        for _ in 0..2 {
            let session = session.clone();
            let script = script.clone();
            let ready = ready_tx.clone();
            workers.handles.push(thread::spawn(move || {
                ready.send(()).unwrap();
                session.credentials(
                    Some(CLIENT),
                    script.as_ref(),
                    script.as_ref(),
                    &Clock::default(),
                )
            }));
        }
        for _ in 0..2 {
            ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        workers.release.take().unwrap().send(()).unwrap();
        let results: Vec<_> = workers
            .handles
            .drain(..)
            .map(|handle| handle.join().unwrap().unwrap().unwrap())
            .collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].generation, results[1].generation);
        assert!(
            results
                .iter()
                .all(|snapshot| snapshot.token == "single-refresh-secret")
        );
        assert_eq!(script.calls.lock().unwrap().len(), 1);
        assert_eq!(script.api_calls.lock().unwrap().len(), 1);
        assert_eq!(*store.calls.lock().unwrap(), vec!["load", "write"]);
        script.finish();
    }

    #[test]
    fn worker_guard_releases_and_joins_during_controlled_unwind() {
        let completed = Arc::new(AtomicBool::new(false));
        let observed = completed.clone();
        let result = std::panic::catch_unwind(move || {
            let (release_tx, release_rx) = mpsc::channel();
            let handle = thread::spawn(move || {
                let _ = release_rx.recv_timeout(Duration::from_secs(5));
                observed.store(true, Ordering::Release);
                Ok(None)
            });
            let _workers = Workers {
                release: Some(release_tx),
                handles: vec![handle],
            };
            panic!("controlled fixture unwind");
        });
        assert!(result.is_err());
        assert!(completed.load(Ordering::Acquire));
    }
}
