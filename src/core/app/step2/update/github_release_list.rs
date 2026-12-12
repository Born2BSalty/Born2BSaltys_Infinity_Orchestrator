// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::app::state::WizardState;
use crate::platform_defaults::app_config_file;

const RELEASE_LIST_QUERY: &str = "query($owner: String!, $repo: String!) {\n  repository(owner: $owner, name: $repo) {\n    releases(first: 100, orderBy: {field: CREATED_AT, direction: DESC}) {\n      nodes {\n        tagName\n        name\n        isPrerelease\n        isDraft\n        publishedAt\n        releaseAssets(first: 50) {\n          nodes {\n            name\n            size\n            contentType\n            downloadUrl\n          }\n        }\n      }\n    }\n  }\n}";

const RELEASE_CACHE_FILE_NAME: &str = "github_release_cache.json";
const RELEASE_CACHE_FRESH_SECONDS: u64 = 24 * 60 * 60;

static CACHE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CachedAsset {
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) download_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CachedRelease {
    pub(crate) tag: String,
    pub(crate) name: String,
    pub(crate) prerelease: bool,
    pub(crate) published_at: String,
    pub(crate) assets: Vec<CachedAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum ReleaseListStatus {
    #[default]
    Idle,
    Loading,
    Ready(Vec<CachedRelease>),
    RepositoryReady(Vec<super::gitlab_release_list::RepositoryReleaseChoice>),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ReleaseListState {
    pub(crate) provider: Option<super::mod_downloads::RepositoryProvider>,
    pub(crate) context: Option<RepositorySession>,
    pub(crate) request_id: u64,
    pub(crate) repo: String,
    pub(crate) status: ReleaseListStatus,
}

pub(crate) struct ReleaseListFetch {
    pub(crate) key: super::gitlab_release_list::RepositoryResultKey,
    pub(crate) request_id: u64,
    pub(crate) rx: Receiver<ReleaseListStatus>,
}

impl ReleaseListState {
    pub(crate) fn begin(
        repo: String,
        provider: super::mod_downloads::RepositoryProvider,
        context: Option<RepositorySession>,
    ) -> Self {
        Self {
            repo,
            provider: Some(provider),
            context,
            request_id: next_request_id(),
            status: ReleaseListStatus::Loading,
        }
    }
    pub(crate) fn key(&self) -> super::gitlab_release_list::RepositoryResultKey {
        super::gitlab_release_list::RepositoryResultKey {
            provider: self
                .provider
                .unwrap_or(super::mod_downloads::RepositoryProvider::GitHub),
            repo: self.repo.clone(),
            account_generation: self
                .context
                .as_ref()
                .map_or(0, |context| context.generation),
        }
    }
}

pub(crate) fn fetch_is_stale(fetch: &ReleaseListFetch, wanted: &ReleaseListState) -> bool {
    fetch.key != wanted.key() || fetch.request_id != wanted.request_id
}

pub(crate) fn poll_release_list(state: &mut WizardState, fetch: &mut Option<ReleaseListFetch>) {
    let list = &mut state.step2.versions_ui.release_list;
    if state
        .step2
        .versions_ui
        .source_form
        .as_ref()
        .is_some_and(|form| {
            form.repo.trim() != list.repo || source_form_provider(form) != Some(list.key().provider)
        })
    {
        *list = ReleaseListState::default();
        *fetch = None;
    }
    poll_release_list_state(list, fetch);
}

pub(crate) const fn source_form_provider(
    form: &super::source_form::SourceForm,
) -> Option<super::mod_downloads::RepositoryProvider> {
    match form.kind {
        super::source_form::SourceKind::GitHub => {
            Some(super::mod_downloads::RepositoryProvider::GitHub)
        }
        super::source_form::SourceKind::GitLab => {
            Some(super::mod_downloads::RepositoryProvider::GitLab)
        }
        _ => None,
    }
}

pub(crate) fn poll_release_list_state(
    list: &mut ReleaseListState,
    fetch: &mut Option<ReleaseListFetch>,
) {
    if list.provider == Some(super::mod_downloads::RepositoryProvider::GitLab)
        && list
            .context
            .as_ref()
            .is_none_or(|context| !context.is_current())
    {
        *list = ReleaseListState::default();
        *fetch = None;
        return;
    }
    if list.status == ReleaseListStatus::Loading
        && fetch
            .as_ref()
            .is_none_or(|active| fetch_is_stale(active, list))
    {
        let (tx, rx) = mpsc::channel();
        let key = list.key();
        let context = list.context.clone();
        let worker_repo = list.repo.clone();
        thread::spawn(move || {
            let result = match key.provider {
                super::mod_downloads::RepositoryProvider::GitHub => {
                    fetch_release_list_cached(&worker_repo, false).map(ReleaseListStatus::Ready)
                }
                super::mod_downloads::RepositoryProvider::GitLab => context
                    .ok_or_else(|| "GitLab session is unavailable".to_string())
                    .and_then(|context| {
                        context.run(|client| {
                            super::gitlab_release_list::fetch_gitlab_release_choices(
                                client,
                                &worker_repo,
                            )
                        })
                    })
                    .map(ReleaseListStatus::RepositoryReady),
            };
            let _ = tx.send(result.unwrap_or_else(ReleaseListStatus::Failed));
        });
        *fetch = Some(ReleaseListFetch {
            key: list.key(),
            request_id: list.request_id,
            rx,
        });
        return;
    }
    let Some(active) = fetch.as_ref() else {
        return;
    };
    match active.rx.try_recv() {
        Ok(status) => {
            if !fetch_is_stale(active, list) && list.status == ReleaseListStatus::Loading {
                list.status = status;
            }
            *fetch = None;
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            if !fetch_is_stale(active, list) && list.status == ReleaseListStatus::Loading {
                list.status = ReleaseListStatus::Failed("The release lookup stopped".to_string());
            }
            *fetch = None;
        }
    }
}

fn fetch_release_list_cached(owner_repo: &str, force: bool) -> Result<Vec<CachedRelease>, String> {
    if !force
        && let Some(entry) = load_cache_entry(owner_repo)
        && release_cache_is_fresh(now_unix(), entry.fetched_at)
    {
        return Ok(entry.releases);
    }
    let (owner, repo) = split_owner_repo(owner_repo)?;
    let token = super::app_step2_update_github_auth::load_github_token()
        .ok_or_else(|| "Not connected to GitHub".to_string())?;
    let agent = crate::app::http_agent_config()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(20)))
        .build()
        .new_agent();
    let releases = fetch_release_list(&agent, &owner, &repo, &token)?;
    store_cache_entry(owner_repo, &releases);
    Ok(releases)
}

pub(crate) fn fetch_release_list(
    agent: &ureq::Agent,
    owner: &str,
    repo: &str,
    token: &str,
) -> Result<Vec<CachedRelease>, String> {
    let response = agent
        .post("https://api.github.com/graphql")
        .header("Authorization", format!("Bearer {token}"))
        .header("User-Agent", "BIO-update-check")
        .header("Content-Type", "application/json")
        .send_json(serde_json::json!({
            "query": RELEASE_LIST_QUERY,
            "variables": { "owner": owner, "repo": repo },
        }))
        .map_err(|err| err.to_string())?;
    let text =
        crate::app::http_response_text(response.into_body()).map_err(|err| err.to_string())?;
    parse_release_list_response(&text)
}

fn split_owner_repo(owner_repo: &str) -> Result<(String, String), String> {
    let trimmed = owner_repo.trim();
    let mut parts = trimmed.splitn(2, '/');
    match (parts.next(), parts.next()) {
        (Some(owner), Some(repo)) if !owner.is_empty() && !repo.is_empty() => {
            Ok((owner.to_string(), repo.to_string()))
        }
        _ => Err(format!("Invalid repository \"{trimmed}\"")),
    }
}

#[derive(Debug, Deserialize)]
struct GraphQlEnvelope {
    #[serde(default)]
    data: Option<GraphQlData>,
    #[serde(default)]
    errors: Option<Vec<GraphQlError>>,
}

#[derive(Debug, Deserialize)]
struct GraphQlError {
    message: String,
}

#[derive(Debug, Deserialize)]
struct GraphQlData {
    repository: Option<GraphQlRepository>,
}

#[derive(Debug, Deserialize)]
struct GraphQlRepository {
    releases: GraphQlReleases,
}

#[derive(Debug, Deserialize)]
struct GraphQlReleases {
    nodes: Vec<GraphQlReleaseNode>,
}

#[derive(Debug, Deserialize)]
struct GraphQlReleaseNode {
    #[serde(rename = "tagName", default)]
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "isPrerelease", default)]
    is_prerelease: bool,
    #[serde(rename = "isDraft", default)]
    is_draft: bool,
    #[serde(rename = "publishedAt", default)]
    published_at: Option<String>,
    #[serde(rename = "releaseAssets", default)]
    release_assets: GraphQlAssets,
}

#[derive(Debug, Default, Deserialize)]
struct GraphQlAssets {
    #[serde(default)]
    nodes: Vec<GraphQlAssetNode>,
}

#[derive(Debug, Deserialize)]
struct GraphQlAssetNode {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(rename = "downloadUrl", default)]
    download_url: String,
}

fn parse_release_list_response(text: &str) -> Result<Vec<CachedRelease>, String> {
    let envelope = serde_json::from_str::<GraphQlEnvelope>(text).map_err(|err| err.to_string())?;
    if let Some(message) = envelope
        .errors
        .and_then(|errors| errors.into_iter().next())
        .map(|error| error.message)
    {
        return Err(message);
    }
    let nodes = envelope
        .data
        .and_then(|data| data.repository)
        .map_or_else(Default::default, |repository| repository.releases.nodes);
    Ok(nodes
        .into_iter()
        .filter(|node| !node.is_draft)
        .map(|node| CachedRelease {
            tag: node.tag_name,
            name: node.name.unwrap_or_default(),
            prerelease: node.is_prerelease,
            published_at: node.published_at.unwrap_or_default(),
            assets: node
                .release_assets
                .nodes
                .into_iter()
                .map(|asset| CachedAsset {
                    name: asset.name,
                    size: asset.size,
                    download_url: asset.download_url,
                })
                .collect(),
        })
        .collect())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ReleaseCacheDisk {
    #[serde(default)]
    entries: BTreeMap<String, ReleaseCacheEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleaseCacheEntry {
    fetched_at: u64,
    releases: Vec<CachedRelease>,
}

fn release_cache_path() -> PathBuf {
    app_config_file(RELEASE_CACHE_FILE_NAME, ".")
}

fn load_release_cache() -> ReleaseCacheDisk {
    let path = release_cache_path();
    fs::read_to_string(&path)
        .ok()
        .and_then(|content| serde_json::from_str(&content).ok())
        .unwrap_or_default()
}

fn save_release_cache(cache: &ReleaseCacheDisk) {
    let path = release_cache_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cache) {
        let _ = fs::write(path, json);
    }
}

fn load_cache_entry(owner_repo: &str) -> Option<ReleaseCacheEntry> {
    load_release_cache()
        .entries
        .get(&normalize_repo_key(owner_repo))
        .cloned()
}

fn store_cache_entry(owner_repo: &str, releases: &[CachedRelease]) {
    let _held = CACHE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut cache = load_release_cache();
    cache.entries.insert(
        normalize_repo_key(owner_repo),
        ReleaseCacheEntry {
            fetched_at: now_unix(),
            releases: releases.to_vec(),
        },
    );
    save_release_cache(&cache);
}

pub(crate) fn drop_cached_release_lists(repos: &[String]) {
    let _held = CACHE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut cache = load_release_cache();
    let mut changed = false;
    for repo in repos {
        if cache.entries.remove(&normalize_repo_key(repo)).is_some() {
            changed = true;
        }
    }
    if changed {
        save_release_cache(&cache);
    }
}

fn normalize_repo_key(owner_repo: &str) -> String {
    owner_repo.trim().to_ascii_lowercase()
}

pub(crate) const fn release_cache_is_fresh(now: u64, fetched_at: u64) -> bool {
    now.saturating_sub(fetched_at) < RELEASE_CACHE_FRESH_SECONDS
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

#[derive(Clone)]
pub(crate) struct RepositorySession {
    pub(crate) session: std::sync::Arc<super::GitLabSession>,
    pub(crate) generation: u64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl std::fmt::Debug for RepositorySession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RepositorySession")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl PartialEq for RepositorySession {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation && std::sync::Arc::ptr_eq(&self.session, &other.session)
    }
}

impl Eq for RepositorySession {}

impl RepositorySession {
    pub(crate) fn new(session: std::sync::Arc<super::GitLabSession>) -> Option<Self> {
        let generation = session.view()?.generation;
        Some(Self {
            session,
            generation,
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    pub(crate) fn is_current(&self) -> bool {
        !self.cancel.load(std::sync::atomic::Ordering::Acquire)
            && self.session.generation_is_current(self.generation)
    }

    pub(crate) fn has_changed(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Acquire)
            || self
                .session
                .view()
                .is_some_and(|view| view.generation != self.generation)
    }

    pub(crate) fn invalidate(&self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn with_client<T, A, C, R>(
        &self,
        client_id: Option<&str>,
        oauth: &T,
        api: &A,
        clock: &C,
        operation: impl FnOnce(
            &super::app_step2_update_gitlab_http::GitLabClient<'_, A, SessionClock<'_, C>>,
        ) -> Result<R, String>,
    ) -> Result<R, String>
    where
        T: super::app_step1_gitlab_oauth::GitLabOAuthTransport,
        A: super::app_step2_update_gitlab_http::GitLabTransport,
        C: super::app_step2_update_gitlab_http::GitLabClock,
    {
        self.with_credentials(client_id, oauth, api, clock, |token, guarded_clock| {
            let client =
                super::app_step2_update_gitlab_http::GitLabClient::new(api, guarded_clock, token)?;
            operation(&client)
        })
    }

    pub(super) fn with_credentials<T, A, C, R>(
        &self,
        client_id: Option<&str>,
        oauth: &T,
        api: &A,
        clock: &C,
        operation: impl FnOnce(Option<&str>, &SessionClock<'_, C>) -> Result<R, String>,
    ) -> Result<R, String>
    where
        T: super::app_step1_gitlab_oauth::GitLabOAuthTransport,
        A: super::app_step2_update_gitlab_http::GitLabTransport,
        C: super::app_step2_update_gitlab_http::GitLabClock,
    {
        if !self.is_current() {
            return Err("GitLab account changed; retry".to_string());
        }
        let view = self
            .session
            .view()
            .ok_or_else(|| "GitLab authorization is busy; retry".to_string())?;
        let signed_out = view.anonymous_allowed && (view.running || view.failure.is_some());
        if !signed_out {
            if view.running {
                return Err("GitLab authorization is pending".to_string());
            }
            if let Some(error) = view.failure {
                return Err(error);
            }
        }
        let snapshot = if signed_out || (client_id.is_none() && view.login.is_empty()) {
            None
        } else {
            self.session.credentials(client_id, oauth, api, clock)?
        };
        let guarded_clock = SessionClock {
            context: self,
            inner: clock,
            snapshot: snapshot.as_ref(),
        };
        let result = operation(
            snapshot.as_ref().map(|value| value.token.as_str()),
            &guarded_clock,
        )?;
        if !self.is_current()
            || snapshot
                .as_ref()
                .is_some_and(|value| !self.session.snapshot_is_current(value))
        {
            return Err("GitLab account changed; retry".to_string());
        }
        Ok(result)
    }

    pub(crate) fn run<R>(
        &self,
        operation: impl FnOnce(
            &super::app_step2_update_gitlab_http::GitLabClient<
                '_,
                super::app_step2_update_gitlab_http::UreqGitLabTransport,
                SessionClock<'_, super::app_step2_update_gitlab_http::SystemGitLabClock<'_>>,
            >,
        ) -> Result<R, String>,
    ) -> Result<R, String> {
        let api = super::app_step2_update_gitlab_http::UreqGitLabTransport::default();
        let oauth = super::app_step1_gitlab_oauth::UreqGitLabOAuthTransport::default();
        let clock = super::app_step2_update_gitlab_http::SystemGitLabClock {
            cancel: &self.cancel,
        };
        self.with_client(super::public_client_id(), &oauth, &api, &clock, operation)
    }
}

pub(crate) struct SessionClock<'a, C> {
    context: &'a RepositorySession,
    inner: &'a C,
    snapshot: Option<&'a super::app_step2_update_gitlab_auth::GitLabCredentialSnapshot>,
}

impl<C: super::app_step2_update_gitlab_http::GitLabClock>
    super::app_step2_update_gitlab_http::GitLabClock for SessionClock<'_, C>
{
    fn now_unix(&self) -> i64 {
        self.inner.now_unix()
    }
    fn cancelled(&self) -> bool {
        self.inner.cancelled()
            || !self.context.is_current()
            || self
                .snapshot
                .is_some_and(|value| !self.context.session.snapshot_is_current(value))
    }
    fn wait(&self, duration: Duration) -> bool {
        let mut remaining = duration;
        while !remaining.is_zero() {
            let step = remaining.min(Duration::from_millis(100));
            if self.cancelled() || !self.inner.wait(step) {
                return false;
            }
            remaining = remaining.saturating_sub(step);
        }
        !self.cancelled()
    }
}

pub(crate) fn synchronize_session(
    step2: &mut crate::app::state::Step2State,
    session: &std::sync::Arc<super::GitLabSession>,
) {
    let Some(view) = session.view() else {
        return;
    };
    if step2.repository_session.as_ref().is_none_or(|context| {
        context.generation != view.generation || !std::sync::Arc::ptr_eq(&context.session, session)
    }) {
        if let Some(previous) = &step2.repository_session {
            previous.invalidate();
        }
        if step2.versions_ui.release_list.provider
            == Some(super::mod_downloads::RepositoryProvider::GitLab)
        {
            step2.versions_ui.release_list = ReleaseListState::default();
        }
        if step2.forks_list.provider == Some(super::mod_downloads::RepositoryProvider::GitLab) {
            step2.forks_list = super::github_forks_list::ForksListState::default();
            step2.mod_download_forks.clear();
            step2.mod_download_forks_popup_error = None;
        }
        step2.repository_session = RepositorySession::new(std::sync::Arc::clone(session));
    }
}

static REQUEST_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn next_request_id() -> u64 {
    REQUEST_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    struct TempConfigDir {
        root: PathBuf,
    }

    impl TempConfigDir {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "bio_github_release_list_test_{}_{}_{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst),
                label
            ));
            let guard = Self { root };
            fs::create_dir_all(&guard.root).expect("create temp config dir");
            crate::platform_defaults::set_config_dir_override(Some(guard.root.clone()));
            guard
        }
    }

    impl Drop for TempConfigDir {
        fn drop(&mut self) {
            crate::platform_defaults::clear_config_dir_override_if(&self.root);
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn sample_release(tag: &str) -> CachedRelease {
        CachedRelease {
            tag: tag.to_string(),
            name: tag.to_string(),
            prerelease: false,
            published_at: "2026-09-27T00:00:00Z".to_string(),
            assets: vec![CachedAsset {
                name: format!("{tag}.zip"),
                size: 10,
                download_url: format!("https://example.test/{tag}.zip"),
            }],
        }
    }

    #[test]
    fn fetch_is_stale_when_repo_differs() {
        let (_tx, rx) = mpsc::channel::<ReleaseListStatus>();
        let wanted = ReleaseListState::begin(
            "owner/first".to_string(),
            super::super::mod_downloads::RepositoryProvider::GitHub,
            None,
        );
        let fetch = ReleaseListFetch {
            key: wanted.key(),
            request_id: wanted.request_id,
            rx,
        };
        assert!(!fetch_is_stale(&fetch, &wanted));
        assert!(fetch_is_stale(
            &fetch,
            &ReleaseListState {
                repo: "owner/second".to_string(),
                ..wanted
            }
        ));
    }

    #[test]
    fn graphql_response_parse_drops_drafts() {
        let text = r#"{
            "data": {
                "repository": {
                    "releases": {
                        "nodes": [
                            {"tagName": "v1.0", "name": "v1.0", "isPrerelease": false, "isDraft": false, "publishedAt": "2026-01-01T00:00:00Z", "releaseAssets": {"nodes": []}},
                            {"tagName": "v1.1-draft", "name": "draft", "isPrerelease": false, "isDraft": true, "publishedAt": "2026-01-02T00:00:00Z", "releaseAssets": {"nodes": []}}
                        ]
                    }
                }
            }
        }"#;
        let releases = parse_release_list_response(text).expect("parse succeeds");
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].tag, "v1.0");
    }

    #[test]
    fn graphql_errors_become_err() {
        let text = r#"{"errors": [{"message": "bad credentials"}]}"#;
        let err = parse_release_list_response(text).expect_err("should fail");
        assert_eq!(err, "bad credentials");
    }

    #[test]
    fn release_cache_is_fresh_for_24_hours() {
        assert!(release_cache_is_fresh(1_000_000, 1_000_000));
        assert!(release_cache_is_fresh(1_000_000 + 86_399, 1_000_000));
        assert!(!release_cache_is_fresh(1_000_000 + 86_400, 1_000_000));
        assert!(!release_cache_is_fresh(1_000_000 + 90_000, 1_000_000));
    }

    #[test]
    fn gitlab_gl6_cache_fixture_cleanup_normal_error_and_unwind() {
        for unwind in [false, true] {
            let path = std::cell::RefCell::new(None);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let guard = TempConfigDir::new("gl6-lifecycle");
                *path.borrow_mut() = Some(guard.root.clone());
                fs::write(guard.root.join("partial"), b"partial").unwrap();
                assert!(!unwind, "controlled cache fixture unwind");
                Err::<(), _>(std::io::Error::other("controlled cache error"))
            }));
            assert_eq!(result.is_err(), unwind);
            let root = path.into_inner().unwrap();
            assert!(!root.exists());
            assert_ne!(crate::platform_defaults::app_config_dir(), Some(root));
        }
    }

    #[test]
    fn gitlab_gl6_private_release_client_and_poll_do_not_write_github_cache() {
        use super::gitlab_gl4_tests::{NoOAuth, session};
        use crate::app::app_step2_update_gitlab_http::gitlab_backend::{Clock, Fixture};
        use crate::app::mod_downloads::RepositoryProvider;
        let _guard = TempConfigDir::new("gl6-private-cache");
        store_cache_entry("owner/keep", &[sample_release("v1")]);
        let original = fs::read(release_cache_path()).unwrap();
        let session = session();
        let ticket = session.begin(false).unwrap();
        session
            .commit(
                &ticket,
                crate::app::app_step2_update_gitlab_auth::GitLabTokenRecord {
                    version: 1,
                    access_token: "gl6-private-fixture".to_string(),
                    refresh_token: None,
                    issued_at: 100,
                    expires_at: 2000,
                    client_id: "fixture-public-id".to_string(),
                },
                "private-fixture".to_string(),
                false,
            )
            .unwrap();
        let context = RepositorySession::new(session).unwrap();
        let api = Fixture::default();
        api.json(
            "/projects/Group%2FSub%2FMod",
            &serde_json::json!({"path_with_namespace":"Group/Sub/Mod"}),
        );
        api.json("/projects/Group%2FSub%2FMod/releases?order_by=released_at&sort=desc&per_page=100&page=1", &serde_json::json!([{"tag_name":"v-private","name":"Private title","released_at":"1970-01-01T00:01:00Z","assets":{"links":[]}}]));
        let choices = context
            .with_client(
                Some("fixture-public-id"),
                &NoOAuth,
                &api,
                &Clock::default(),
                |client| {
                    crate::app::gitlab_release_list::fetch_gitlab_release_choices(
                        client,
                        "Group/Sub/Mod",
                    )
                },
            )
            .unwrap();
        assert_eq!(
            api.calls.borrow()[0].1.as_deref(),
            Some("gl6-private-fixture")
        );
        let mut list = ReleaseListState::begin(
            "Group/Sub/Mod".to_string(),
            RepositoryProvider::GitLab,
            Some(context),
        );
        let (tx, rx) = mpsc::channel();
        tx.send(ReleaseListStatus::RepositoryReady(choices))
            .unwrap();
        let mut fetch = Some(ReleaseListFetch {
            key: list.key(),
            request_id: list.request_id,
            rx,
        });
        poll_release_list_state(&mut list, &mut fetch);
        assert!(fetch.is_none());
        assert!(
            matches!(&list.status, ReleaseListStatus::RepositoryReady(choices) if choices[0].title == "Private title")
        );
        assert_eq!(fs::read(release_cache_path()).unwrap(), original);
        assert!(
            !String::from_utf8(original)
                .unwrap()
                .contains("Private title")
        );
        api.finish();
    }

    #[test]
    fn release_cache_round_trips() {
        let _guard = TempConfigDir::new("round-trip");
        assert!(load_cache_entry("owner/repo").is_none());
        store_cache_entry("Owner/Repo", &[sample_release("v1.0")]);
        let entry = load_cache_entry("owner/repo").expect("entry present");
        assert_eq!(entry.releases.len(), 1);
        assert_eq!(entry.releases[0].tag, "v1.0");
    }

    #[test]
    fn drop_cached_release_lists_removes_only_named_repos() {
        let _guard = TempConfigDir::new("drop-only-named");
        store_cache_entry("owner/keep", &[sample_release("v1.0")]);
        store_cache_entry("owner/drop", &[sample_release("v2.0")]);

        drop_cached_release_lists(&["owner/drop".to_string()]);

        assert!(load_cache_entry("owner/keep").is_some());
        assert!(load_cache_entry("owner/drop").is_none());
    }
}

#[cfg(test)]
pub(super) mod gitlab_gl4_tests {
    use super::*;
    use crate::app::GitLabSession;
    use crate::app::app_step1_gitlab_oauth::{
        GitLabOAuthRequest, GitLabOAuthResponse, GitLabOAuthTransport,
    };
    use crate::app::app_step2_update_check::{Step2UpdateCheckRequest, check_gitlab_for_worker};
    use crate::app::app_step2_update_gitlab_auth::{GitLabCredentialStore, GitLabTokenRecord};
    use crate::app::app_step2_update_gitlab_http::gitlab_backend::{Clock, Fixture};
    use crate::app::mod_downloads::RepositoryProvider;
    use std::sync::Arc;

    struct Store {
        fail_load: bool,
    }
    impl GitLabCredentialStore for Store {
        fn load(&self) -> Result<Option<String>, String> {
            if self.fail_load {
                Err("fixture store unavailable".to_string())
            } else {
                Ok(None)
            }
        }
        fn write(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self) -> Result<(), String> {
            Ok(())
        }
    }
    pub(in crate::app) struct NoOAuth;
    impl GitLabOAuthTransport for NoOAuth {
        fn post_form(&self, _: &GitLabOAuthRequest<'_>) -> Result<GitLabOAuthResponse, String> {
            panic!("unexpected OAuth request")
        }
    }
    pub(in crate::app) fn session() -> Arc<GitLabSession> {
        Arc::new(GitLabSession::new(Arc::new(Store { fail_load: false })))
    }
    pub(in crate::app) fn context(session: &Arc<GitLabSession>) -> RepositorySession {
        RepositorySession::new(Arc::clone(session)).unwrap()
    }
    pub(in crate::app) fn request() -> Step2UpdateCheckRequest {
        Step2UpdateCheckRequest {
            provider: Some(RepositoryProvider::GitLab),
            exact_gitlab: vec!["Other/Sub/Mod".to_string()],
            gitlab_context: None,
            game_tab: "BGEE".to_string(),
            tp_file: "setup-mod.tp2".to_string(),
            label: "Chosen name".to_string(),
            source_id: "kept-id".to_string(),
            repo: "Group/Sub/Mod".to_string(),
            exact_github: Vec::new(),
            source_url: String::new(),
            channel: None,
            tag: None,
            commit: Some("abcdef1234567890abcdef1234567890abcdef12".to_string()),
            branch: None,
            release: None,
            asset: None,
            pkg: None,
            requested_version: None,
        }
    }
    fn commit_response(api: &Fixture) {
        api.json("/projects/Group%2FSub%2FMod/repository/commits/abcdef1234567890abcdef1234567890abcdef12", &serde_json::json!({"id":"abcdef1234567890abcdef1234567890abcdef12"}));
    }
    #[test]
    fn gitlab_actual_dispatch_public_and_authenticated_preserve_identity() {
        for authenticated in [false, true] {
            let session = session();
            if authenticated {
                let ticket = session.begin(false).unwrap();
                session
                    .commit(
                        &ticket,
                        GitLabTokenRecord {
                            version: 1,
                            access_token: "gl4-fixture-bearer".to_string(),
                            refresh_token: None,
                            issued_at: 100,
                            expires_at: 2000,
                            client_id: "fixture-public-id".to_string(),
                        },
                        "fixture-user".to_string(),
                        false,
                    )
                    .unwrap();
            }
            let api = Fixture::default();
            commit_response(&api);
            let mut request = request();
            request.gitlab_context = Some(context(&session));
            let outcome = check_gitlab_for_worker(
                request,
                authenticated.then_some("fixture-public-id"),
                &NoOAuth,
                &api,
                &Clock::default(),
            );
            assert!(outcome.error.is_none(), "{:?}", outcome.error);
            assert_eq!(outcome.source_id, "kept-id");
            assert_eq!(outcome.label, "Chosen name");
            assert_eq!(
                outcome.source_ref.as_deref(),
                Some("commit@abcdef1234567890abcdef1234567890abcdef12")
            );
            assert!(outcome.asset_url.unwrap().starts_with(
                "https://gitlab.com/api/v4/projects/Group%2FSub%2FMod/repository/archive.zip?sha="
            ));
            assert_eq!(
                api.calls.borrow()[0].1.as_deref(),
                authenticated.then_some("gl4-fixture-bearer")
            );
            api.finish();
        }
    }
    #[test]
    fn gitlab_actual_dispatch_goes_signed_out_only_without_a_saved_account() {
        for mode in ["load", "pending", "failure", "expired", "restore"] {
            let session = Arc::new(GitLabSession::new(Arc::new(Store {
                fail_load: mode == "load",
            })));
            if mode != "load" {
                let ticket = session.begin(mode == "restore").unwrap();
                if mode == "failure" {
                    session.fail(&ticket, "fixture denied");
                }
                if mode == "expired" {
                    session
                        .commit(
                            &ticket,
                            GitLabTokenRecord {
                                version: 1,
                                access_token: "expired-fixture".to_string(),
                                refresh_token: None,
                                issued_at: 100,
                                expires_at: 900,
                                client_id: "fixture-public-id".to_string(),
                            },
                            "fixture-user".to_string(),
                            false,
                        )
                        .unwrap();
                }
            }
            let signed_out = matches!(mode, "load" | "pending" | "failure");
            let api = Fixture::default();
            if signed_out {
                commit_response(&api);
            }
            let mut request = request();
            request.gitlab_context = Some(context(&session));
            let outcome = check_gitlab_for_worker(
                request,
                Some("fixture-public-id"),
                &NoOAuth,
                &api,
                &Clock::default(),
            );
            assert_eq!(outcome.error.is_none(), signed_out, "{mode}");
            assert_eq!(api.calls.borrow().len(), usize::from(signed_out), "{mode}");
            if signed_out {
                assert_eq!(api.calls.borrow()[0].1, None, "{mode}");
            }
            if mode == "restore" {
                assert_eq!(
                    outcome.error.as_deref(),
                    Some("GitLab authorization is pending")
                );
            }
            api.finish();
        }
    }
    #[test]
    fn gitlab_session_change_during_actual_transport_discards_response() {
        use crate::app::app_step2_update_gitlab_http::{
            GitLabHttpRequest, GitLabHttpResponse, GitLabTransport,
        };
        struct ChangeDuringGet(Arc<GitLabSession>);
        impl GitLabTransport for ChangeDuringGet {
            fn get(&self, _: &GitLabHttpRequest<'_>) -> Result<GitLabHttpResponse, String> {
                let ticket = self.0.begin(false).unwrap();
                self.0.finish_empty(&ticket).unwrap();
                Ok(GitLabHttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: br#"{"id":"abcdef1234567890abcdef1234567890abcdef12"}"#.to_vec(),
                })
            }
        }
        let session = session();
        let old = context(&session);
        let mut request = request();
        request.gitlab_context = Some(old.clone());
        let outcome = check_gitlab_for_worker(
            request,
            None,
            &NoOAuth,
            &ChangeDuringGet(session),
            &Clock::default(),
        );
        assert!(outcome.error.is_some());
        assert!(outcome.asset_url.is_none());
        assert!(!old.is_current());
    }
    fn choice() -> super::super::gitlab_release_list::RepositoryReleaseChoice {
        super::super::gitlab_release_list::RepositoryReleaseChoice {
            provider: RepositoryProvider::GitLab,
            tag: "v1".to_string(),
            title: "Private title".to_string(),
            published_at: None,
            prerelease: None,
            assets: vec![super::super::gitlab_release_list::RepositoryAssetChoice {
                name: "mod.zip".to_string(),
                download_url: "https://example.invalid/mod.zip".to_string(),
                size: None,
                content_type: None,
                source_archive: false,
            }],
        }
    }
    #[test]
    fn gitlab_actual_release_poll_accepts_optional_metadata_and_rejects_stale_completions() {
        let session = session();
        let mut list = ReleaseListState::begin(
            "Group/Sub/Mod".to_string(),
            RepositoryProvider::GitLab,
            Some(context(&session)),
        );
        let status = ReleaseListStatus::RepositoryReady(vec![choice()]);
        let (tx, rx) = mpsc::channel();
        tx.send(status.clone()).unwrap();
        let mut fetch = Some(ReleaseListFetch {
            key: list.key(),
            request_id: list.request_id,
            rx,
        });
        poll_release_list_state(&mut list, &mut fetch);
        assert_eq!(list.status, status);
        for mode in ["provider", "repo", "generation", "incarnation"] {
            let (tx, rx) = mpsc::channel();
            tx.send(ReleaseListStatus::Failed("late private error".to_string()))
                .unwrap();
            let mut key = list.key();
            let mut request_id = list.request_id;
            match mode {
                "provider" => key.provider = RepositoryProvider::GitHub,
                "repo" => key.repo = "Other/Mod".to_string(),
                "generation" => key.account_generation += 1,
                _ => request_id += 1,
            }
            let mut fetch = Some(ReleaseListFetch {
                key,
                request_id,
                rx,
            });
            poll_release_list_state(&mut list, &mut fetch);
            assert_eq!(list.status, status, "{mode}");
            assert!(fetch.is_none());
        }
        let ticket = session.begin(false).unwrap();
        session.finish_empty(&ticket).unwrap();
        poll_release_list_state(&mut list, &mut None);
        assert_eq!(list, ReleaseListState::default());
    }
    #[test]
    fn gitlab_actual_account_synchronization_clears_private_payloads() {
        let session = session();
        let mut state = crate::app::state::Step2State::default();
        synchronize_session(&mut state, &session);
        let old = state.repository_session.clone().unwrap();
        state.versions_ui.release_list = ReleaseListState::begin(
            "Group/Sub/Mod".to_string(),
            RepositoryProvider::GitLab,
            Some(old.clone()),
        );
        state.versions_ui.release_list.status = ReleaseListStatus::RepositoryReady(vec![choice()]);
        state.forks_list = super::super::github_forks_list::ForksListState::begin(
            "Group/Sub/Mod".to_string(),
            RepositoryProvider::GitLab,
            Some(old.clone()),
        );
        let ticket = session.begin(false).unwrap();
        session.finish_empty(&ticket).unwrap();
        synchronize_session(&mut state, &session);
        assert!(!old.is_current());
        assert_eq!(state.versions_ui.release_list, ReleaseListState::default());
        assert_eq!(
            state.mod_download_forks,
            Vec::<crate::app::state::Step2DiscoveredFork>::new()
        );
        assert_eq!(
            state.forks_list,
            super::super::github_forks_list::ForksListState::default()
        );
        assert_ne!(state.repository_session.unwrap().generation, old.generation);
    }
}

#[cfg(test)]
mod gitlab_gl5_tests {
    use super::*;
    use crate::app::app_step1_gitlab_oauth::gitlab_auth_tests::{CLIENT, Clock, Script, record};
    use crate::app::app_step2_update_gitlab_http::GitLabClock;
    use crate::app::{GitLabAuthTestStore as Store, gitlab_auth_test_session as session};
    use std::sync::Arc;

    #[test]
    fn active_download_clock_waits_for_busy_account_state_without_cancelling() {
        let store = Arc::new(Store::default());
        let session = session(&store);
        let ticket = session.begin(false).unwrap();
        session
            .commit(
                &ticket,
                record(2000, None),
                "fixture-user".to_string(),
                false,
            )
            .unwrap();
        let context = RepositorySession::new(Arc::clone(&session)).unwrap();
        let script = Script::default();
        let clock = Clock::default();
        context
            .with_credentials(Some(CLIENT), &script, &script, &clock, |_, guarded| {
                let held = session.state.lock().unwrap();
                let busy = session.view().is_none();
                let (started_tx, started_rx) = mpsc::channel();
                let (done_tx, done_rx) = mpsc::channel();
                let (started, early, cancelled) = std::thread::scope(|scope| {
                    let worker = scope.spawn(|| {
                        started_tx.send(()).unwrap();
                        let cancelled = guarded.cancelled();
                        done_tx.send(cancelled).unwrap();
                        cancelled
                    });
                    let started = started_rx.recv_timeout(Duration::from_secs(2));
                    let early = done_rx.recv_timeout(Duration::from_millis(100));
                    drop(held);
                    (started, early, worker.join())
                });
                assert!(busy);
                started.unwrap();
                assert!(matches!(early, Err(mpsc::RecvTimeoutError::Timeout)));
                assert!(!cancelled.unwrap());
                clock
                    .cancel
                    .store(true, std::sync::atomic::Ordering::Release);
                assert!(guarded.cancelled());
                Ok(())
            })
            .unwrap();
        script.finish();
    }

    #[test]
    fn gitlab_shared_credentials_and_client_clock_preserve_same_account_token_rotation() {
        for client_path in [false, true] {
            let store = Arc::new(Store::default());
            let session = session(&store);
            let ticket = session.begin(false).unwrap();
            session
                .commit(
                    &ticket,
                    record(2000, None),
                    "fixture-user".to_string(),
                    false,
                )
                .unwrap();
            let context = RepositorySession::new(Arc::clone(&session)).unwrap();
            let script = Script::default();
            let clock = Clock::default();
            if client_path {
                let snapshot = session
                    .credentials(Some(CLIENT), &script, &script, &clock)
                    .unwrap();
                let guarded = SessionClock {
                    context: &context,
                    inner: &clock,
                    snapshot: snapshot.as_ref(),
                };
                let mut replacement = record(2000, None);
                replacement.access_token = "rotated-in-same-generation".to_string();
                session
                    .commit(&ticket, replacement, "fixture-user".to_string(), false)
                    .unwrap();
                assert!(!guarded.cancelled());
                assert!(guarded.wait(Duration::from_secs(1)));
                session
                    .commit(
                        &ticket,
                        record(2000, None),
                        "replacement-user".to_string(),
                        false,
                    )
                    .unwrap();
                assert!(guarded.cancelled());
            } else {
                let result = context.with_credentials(
                    Some(CLIENT),
                    &script,
                    &script,
                    &clock,
                    |bearer, guarded| {
                        assert!(bearer.is_some());
                        assert!(!guarded.cancelled());
                        let mut replacement = record(2000, None);
                        replacement.access_token = "rotated-in-same-generation".to_string();
                        session
                            .commit(&ticket, replacement, "fixture-user".to_string(), false)
                            .unwrap();
                        assert!(!guarded.cancelled());
                        Ok(())
                    },
                );
                result.unwrap();
            }
            script.finish();
        }
    }
}

#[cfg(test)]
mod gitlab_gl6_tests {
    use super::*;

    #[test]
    fn gitlab_gl6_loading_replacement_rejects_pending_account_without_disk_cache() {
        let session = super::gitlab_gl4_tests::session();
        let ticket = session.begin(true).unwrap();
        let context = RepositorySession::new(session).unwrap();
        let mut list = ReleaseListState::begin(
            "Group/Sub/Mod".to_string(),
            super::super::mod_downloads::RepositoryProvider::GitLab,
            Some(context),
        );
        let (old_tx, old_rx) = mpsc::channel();
        old_tx
            .send(ReleaseListStatus::Failed("obsolete payload".to_string()))
            .unwrap();
        let mut fetch = Some(ReleaseListFetch {
            key: list.key(),
            request_id: list.request_id.wrapping_add(1),
            rx: old_rx,
        });
        poll_release_list_state(&mut list, &mut fetch);
        assert_eq!(list.status, ReleaseListStatus::Loading);
        assert_eq!(fetch.as_ref().unwrap().request_id, list.request_id);
        let received = fetch
            .as_ref()
            .unwrap()
            .rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert!(matches!(&received, ReleaseListStatus::Failed(error) if error.contains("pending")));
        let (tx, rx) = mpsc::channel();
        tx.send(received).unwrap();
        fetch.as_mut().unwrap().rx = rx;
        poll_release_list_state(&mut list, &mut fetch);
        assert!(fetch.is_none());
        assert!(
            matches!(&list.status, ReleaseListStatus::Failed(error) if error.contains("pending"))
        );
        assert!(!ticket.cancelled());
    }
}
