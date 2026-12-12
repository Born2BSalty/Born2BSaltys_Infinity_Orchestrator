// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

pub mod added_mods;
pub mod answer_sets;
pub mod app_bootstrap_init;
#[path = "navigation/app_nav.rs"]
pub mod app_nav;
pub mod app_step1_github_oauth;
pub(crate) mod app_step1_gitlab_oauth;
pub mod app_step2_log;
pub mod app_step2_router;
pub mod app_step2_saved_log_flow;
pub mod app_step2_scan;
#[path = "step2/update/app_step2_update_asset_pick.rs"]
pub mod app_step2_update_asset_pick;
#[path = "step2/update/app_step2_update_check.rs"]
pub mod app_step2_update_check;
#[path = "step2/update/app_step2_update_check_worker.rs"]
pub mod app_step2_update_check_worker;
#[path = "step2/update/app_step2_update_direct_archive.rs"]
pub mod app_step2_update_direct_archive;
#[path = "step2/update/app_step2_update_download.rs"]
pub mod app_step2_update_download;
#[path = "step2/update/app_step2_update_extract.rs"]
pub mod app_step2_update_extract;
#[path = "step2/update/app_step2_update_github.rs"]
pub mod app_step2_update_github;
#[path = "step2/update/app_step2_update_github_auth.rs"]
pub mod app_step2_update_github_auth;
#[path = "step2/update/app_step2_update_github_forks.rs"]
pub mod app_step2_update_github_forks;
#[path = "step2/update/app_step2_update_github_http.rs"]
pub mod app_step2_update_github_http;
#[path = "step2/update/app_step2_update_github_ref.rs"]
pub mod app_step2_update_github_ref;
#[path = "step2/update/app_step2_update_gitlab.rs"]
pub mod app_step2_update_gitlab;
#[path = "step2/update/app_step2_update_gitlab_auth.rs"]
pub(crate) mod app_step2_update_gitlab_auth;
#[path = "step2/update/app_step2_update_gitlab_forks.rs"]
pub mod app_step2_update_gitlab_forks;
#[path = "step2/update/app_step2_update_gitlab_http.rs"]
pub mod app_step2_update_gitlab_http;
#[path = "step2/update/app_step2_update_morpheus_mart.rs"]
pub mod app_step2_update_morpheus_mart;
#[path = "step2/update/app_step2_update_policy.rs"]
pub mod app_step2_update_policy;
#[path = "step2/update/app_step2_update_preview.rs"]
pub mod app_step2_update_preview;
#[path = "step2/update/app_step2_update_sentrizeal.rs"]
pub mod app_step2_update_sentrizeal;
#[path = "step2/update/app_step2_update_source_refs.rs"]
pub mod app_step2_update_source_refs;
#[path = "step2/update/app_step2_update_weaselmods.rs"]
pub mod app_step2_update_weaselmods;
pub mod app_step3_sync_flow;
pub mod app_step4_flow;
pub mod app_step5_flow;
#[path = "compat/compat_conflict_parse.rs"]
pub mod compat_conflict_parse;
#[path = "compat/compat_conflict_runtime.rs"]
pub mod compat_conflict_runtime;
#[path = "compat/compat_conflict_scan.rs"]
pub mod compat_conflict_scan;
#[path = "compat/compat_dependency_parse.rs"]
pub mod compat_dependency_parse;
#[path = "compat/compat_dependency_runtime.rs"]
pub mod compat_dependency_runtime;
#[path = "compat/compat_deprecated_scan.rs"]
pub mod compat_deprecated_scan;
#[path = "compat/compat_dlc_source.rs"]
pub mod compat_dlc_source;
#[path = "compat/compat_issue.rs"]
pub mod compat_issue;
#[path = "compat/compat_issue_text.rs"]
pub mod compat_issue_text;
#[path = "compat/compat_logic.rs"]
pub mod compat_logic;
#[path = "compat/compat_mismatch_eval.rs"]
pub mod compat_mismatch_eval;
#[path = "compat/compat_mismatch_scan.rs"]
pub mod compat_mismatch_scan;
#[path = "compat/compat_missing_dep_scan.rs"]
pub mod compat_missing_dep_scan;
#[path = "compat/compat_path_eval.rs"]
pub mod compat_path_eval;
#[path = "compat/compat_path_runtime.rs"]
pub mod compat_path_runtime;
#[path = "compat/compat_path_scan.rs"]
pub mod compat_path_scan;
#[path = "compat/compat_popup_nav.rs"]
pub mod compat_popup_nav;
#[path = "compat/compat_popup_targets.rs"]
pub mod compat_popup_targets;
#[path = "compat/compat_predicate_constraints.rs"]
pub(crate) mod compat_predicate_constraints;
#[path = "compat/compat_rule_runtime.rs"]
pub mod compat_rule_runtime;
#[path = "compat/compat_rules.rs"]
pub mod compat_rules;
#[path = "compat/compat_rules_model.rs"]
pub mod compat_rules_model;
#[path = "compat/compat_setup_tra.rs"]
pub mod compat_setup_tra;
#[path = "compat/compat_step3_rules.rs"]
pub mod compat_step3_rules;
#[path = "compat/compat_text.rs"]
pub(crate) mod compat_text;
#[path = "compat/compat_tp2_blocks.rs"]
pub mod compat_tp2_blocks;
pub mod component_block_preview;
pub mod component_details;
pub mod config_folders_migrate;
#[cfg(test)]
#[path = "compat/continuous_order_tests.rs"]
mod continuous_order_tests;
pub mod controller;
pub mod game_authority;
pub mod game_version;
#[path = "step2/update/github_forks_list.rs"]
pub mod github_forks_list;
#[path = "step2/update/github_release_list.rs"]
pub mod github_release_list;
#[path = "step2/update/gitlab_release_list.rs"]
pub mod gitlab_release_list;
pub mod install_language_rewrite;
pub mod language_names;
pub mod mod_display_name;
pub mod mod_downloads;
pub mod mod_downloads_migrate;
pub mod mod_installer_parser;
pub mod mod_rename;
pub mod mod_source_history;
#[path = "step2/update/mod_update_locks.rs"]
pub mod mod_update_locks;
pub mod modlist_biolist;
pub mod modlist_config_files;
pub mod modlist_share;
#[path = "step2/update/platform_asset_target.rs"]
pub mod platform_asset_target;
pub mod prompt_eval_context;
pub mod prompt_eval_summary;
pub mod prompt_eval_summary_step3;
pub mod prompt_eval_vars;
pub mod prompt_jump_targets;
pub mod prompt_popup_nav;
pub mod prompt_popup_text;
#[path = "step2/scan/mod.rs"]
pub mod scan;
pub mod selected_details;
pub mod selection_jump;
pub mod selection_refs;
pub mod share_answers;
pub mod source_check;
#[path = "step2/update/source_form.rs"]
pub mod source_form;
pub mod state;
#[path = "state/state_convert.rs"]
pub mod state_convert;
#[path = "state/state_nav.rs"]
pub mod state_nav;
#[path = "state/state_validation.rs"]
pub mod state_validation;
#[path = "state/state_validation_exec.rs"]
pub mod state_validation_exec;
#[path = "state/state_validation_fs.rs"]
pub mod state_validation_fs;
#[path = "state/state_validation_modes.rs"]
pub mod state_validation_modes;
#[path = "state/step2_action.rs"]
pub mod step2_action;
#[path = "step2/scan/step2_worker.rs"]
pub mod step2_worker;
pub mod step3_history;
pub mod step3_prompt_edit;
pub mod step3_separators;
pub mod step3_toolbar;
#[path = "state/step4_action.rs"]
pub mod step4_action;
pub mod step4_weidu_log_export;
pub mod step5;
pub mod step5_runtime_status;
pub mod terminal;
pub mod tool_version_probe;
pub mod tp2_component_begin;
#[path = "step2/update/versions_view.rs"]
pub mod versions_view;
pub mod wlb_inputs;

pub(super) fn public_client_id() -> Option<&'static str> {
    option_env!("BIO_GITLAB_CLIENT_ID")
        .or(Some(
            "785aae2b3e202625dea5b6dea0242c56c2c41fbffa7f37e94beaac3bff5ded80",
        ))
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

#[derive(Clone, Debug)]
struct GitLabOAuthPrompt {
    user_code: String,
    verification_uri: String,
}

#[derive(Clone, Debug)]
enum GitLabAuthEventKind {
    Prompt(GitLabOAuthPrompt),
    Pending(String),
    Ready(String),
    Disconnected,
    Failed(String),
}

#[derive(Clone, Debug)]
pub(super) struct GitLabAuthEvent {
    generation: u64,
    kind: GitLabAuthEventKind,
}

#[derive(Clone, Debug, Default)]
pub(super) struct GitLabAuthState<Flag = bool> {
    pub(crate) available: Flag,
    pub(crate) popup_open: Flag,
    pub(crate) running: Flag,
    pub(crate) generation: u64,
    pub(crate) login: String,
    pub(crate) user_code: String,
    pub(crate) verification_uri: String,
    pub(crate) status: String,
    pub(crate) failed: Flag,
}

fn http_agent_config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    use std::time::Duration;

    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(5)
        .max_idle_connections(100)
        .max_idle_connections_per_host(1)
        .timeout_connect(Some(Duration::from_secs(30)))
}

fn http_header<'a>(headers: &'a ureq::http::HeaderMap, name: &str) -> Option<&'a str> {
    std::str::from_utf8(headers.get(name)?.as_bytes())
        .ok()
        .map(str::trim)
}

fn http_response_text(mut body: ureq::Body) -> Result<String, ureq::Error> {
    body.with_config()
        .limit(10 * 1024 * 1024)
        .lossy_utf8(true)
        .read_to_string()
}

fn http_uri(value: &str) -> Result<ureq::http::Uri, ureq::Error> {
    let url = url::Url::parse(value).map_err(|error| ureq::Error::BadUri(error.to_string()))?;
    http_uri_from_url(url)
}

fn http_uri_from_url(mut url: url::Url) -> Result<ureq::http::Uri, ureq::Error> {
    url.set_fragment(None);
    url.as_str()
        .parse()
        .map_err(|_| ureq::Error::BadUri("Invalid HTTP URL".to_string()))
}

fn http_archive_request(
    value: &str,
    build: impl FnOnce(ureq::http::Uri) -> ureq::RequestBuilder<ureq::typestate::WithoutBody>,
) -> Result<ureq::RequestBuilder<ureq::typestate::WithoutBody>, ureq::Error> {
    use base64::Engine as _;
    use ureq::http::header::{AUTHORIZATION, HeaderValue};

    let mut url = url::Url::parse(value).map_err(|error| ureq::Error::BadUri(error.to_string()))?;
    let (username, password) = (url.username(), url.password().unwrap_or_default());
    if username.is_empty() && password.is_empty() {
        return Ok(build(http_uri_from_url(url)?));
    }
    let encoded =
        base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"));
    let mut authorization = HeaderValue::from_str(&format!("Basic {encoded}"))
        .map_err(|error| ureq::Error::Http(error.into()))?;
    authorization.set_sensitive(true);
    url.set_password(None)
        .and_then(|()| url.set_username(""))
        .map_err(|()| ureq::Error::BadUri("Invalid HTTP URL credentials".to_string()))?;
    Ok(build(http_uri_from_url(url)?)
        .header(AUTHORIZATION, authorization)
        .config()
        .redirect_auth_headers(ureq::config::RedirectAuthHeaders::Never)
        .build())
}

pub(super) fn safe_gitlab_verification_uri(uri: &str) -> bool {
    if uri.chars().any(char::is_control) || uri.contains('\\') {
        return false;
    }
    let Ok(parsed) = url::Url::parse(uri) else {
        return false;
    };
    let url = parsed;
    url.scheme() == "https"
        && url.host_str() == Some("gitlab.com")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && url.path() == "/oauth/device"
        && uri.split('?').next() == Some("https://gitlab.com/oauth/device")
        && url.query_pairs().all(|(key, value)| {
            key == "user_code" && !value.is_empty() && !value.chars().any(char::is_control)
        })
}

#[derive(Clone, Copy)]
pub(super) enum GitLabAuthOperation {
    Connect,
    Restore,
    Disconnect,
}

#[derive(Default)]
pub(super) struct GitLabAuthRuntime {
    pub(crate) session: std::sync::Arc<GitLabSession>,
    pub(crate) receiver: Option<std::sync::mpsc::Receiver<GitLabAuthEvent>>,
    workers: Vec<app_step1_gitlab_oauth::OwnedWorker>,
}

pub(super) struct GitLabSession {
    store: std::sync::Arc<dyn app_step2_update_gitlab_auth::GitLabCredentialStore>,
    state: std::sync::Mutex<app_step2_update_gitlab_auth::SessionState>,
    refresh: std::sync::Mutex<()>,
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct GitLabAuthTestStore {
    value: std::sync::Mutex<Option<String>>,
    pub(crate) calls: std::sync::Mutex<Vec<&'static str>>,
    fail: std::sync::Mutex<Option<&'static str>>,
}

#[cfg(test)]
pub(super) fn gitlab_auth_test_session(
    store: &std::sync::Arc<GitLabAuthTestStore>,
) -> std::sync::Arc<GitLabSession> {
    let storage: std::sync::Arc<dyn app_step2_update_gitlab_auth::GitLabCredentialStore> =
        store.clone();
    std::sync::Arc::new(GitLabSession::new(storage))
}

#[cfg(test)]
mod language_names_tests;
#[cfg(test)]
mod share_answers_tests;
#[cfg(test)]
mod wlb_inputs_tests;
