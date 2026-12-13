// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::app::app_step1_github_oauth as oauth;
use crate::ui::orchestrator::orchestrator_app::OrchestratorApp;
use crate::ui::step1::action_step1::Step1Action;
use crate::ui::step1::github_auth_popup_step1;

pub fn start_github_flow(orchestrator: &mut OrchestratorApp, force_start: bool) {
    let state = &mut orchestrator.wizard_state;
    if orchestrator.github_auth_rx.is_some() || state.github_auth_running {
        state.github_auth_popup_open = true;
        return;
    }
    if !force_start && !state.github_auth_login.trim().is_empty() {
        state.github_auth_popup_open = true;
        return;
    }
    match oauth::start_github_oauth_device_flow() {
        Ok((prompt, rx)) => {
            state.github_auth_popup_open = true;
            state.github_auth_running = true;
            state.github_auth_user_code = prompt.user_code;
            state.github_auth_verification_uri = prompt.verification_uri;
            state.github_auth_status_text = prompt.status_text;
            state.step2.scan_status = "Waiting for GitHub authorization...".to_string();
            orchestrator.github_auth_rx = Some(rx);
        }
        Err(err) => {
            state.github_auth_popup_open = true;
            state.github_auth_running = false;
            state.github_auth_status_text = format!("GitHub authorization could not start: {err}");
            state.step2.scan_status = state.github_auth_status_text.clone();
        }
    }
}

pub fn disconnect_github(orchestrator: &mut OrchestratorApp) {
    let state = &mut orchestrator.wizard_state;
    orchestrator.github_auth_rx = None;
    state.github_auth_running = false;
    state.github_auth_login.clear();
    state.github_auth_user_code.clear();
    state.github_auth_verification_uri.clear();
    state.github_auth_popup_open = true;
    match crate::app::app_step2_update_github_auth::clear_github_oauth_token() {
        Ok(()) => {
            state.github_auth_status_text = "GitHub disconnected.".to_string();
            state.step2.scan_status = state.github_auth_status_text.clone();
        }
        Err(err) => {
            state.github_auth_status_text = format!("GitHub disconnect failed: {err}");
            state.step2.scan_status = state.github_auth_status_text.clone();
        }
    }
}

pub fn poll_github_oauth_flow(orchestrator: &mut OrchestratorApp) {
    oauth::poll_github_oauth_flow(
        &mut orchestrator.wizard_state,
        &mut orchestrator.github_auth_rx,
    );
}

pub fn render_github_popup_if_open(orchestrator: &mut OrchestratorApp, ctx: &egui::Context) {
    if !orchestrator.wizard_state.github_auth_popup_open {
        return;
    }
    let mut action: Option<Step1Action> = None;
    github_auth_popup_step1::render(
        ctx,
        &mut orchestrator.wizard_state,
        &mut action,
        orchestrator.theme_palette,
    );

    if let Some(act) = action {
        match act {
            Step1Action::ConnectGitHub | Step1Action::ReconnectGitHub => {
                start_github_flow(orchestrator, matches!(act, Step1Action::ReconnectGitHub));
            }
            Step1Action::DisconnectGitHub => {
                disconnect_github(orchestrator);
            }
            Step1Action::PathsChanged => {}
        }
    }
}

pub(crate) fn start_gitlab_restore(orchestrator: &mut OrchestratorApp) {
    use crate::app::{GitLabAuthOperation, public_client_id};
    let state = &mut orchestrator.wizard_state.gitlab_auth;
    state.available = public_client_id().is_some();
    if state.available {
        orchestrator
            .gitlab_auth
            .start(state, GitLabAuthOperation::Restore, public_client_id());
    } else {
        state.status = "GitLab sign-in is unavailable in this build.".to_string();
    }
}

pub(super) fn apply_gitlab_action(
    orchestrator: &mut OrchestratorApp,
    action: super::tab_accounts::GitLabAccountAction,
) {
    apply_gitlab_action_with_client_id(orchestrator, action, crate::app::public_client_id());
}

fn apply_gitlab_action_with_client_id(
    orchestrator: &mut OrchestratorApp,
    action: super::tab_accounts::GitLabAccountAction,
    client_id: Option<&str>,
) {
    use super::tab_accounts::GitLabAccountAction;
    use crate::app::{GitLabAuthOperation, safe_gitlab_verification_uri};
    let state = &mut orchestrator.wizard_state.gitlab_auth;
    state.popup_open = true;
    match action {
        GitLabAccountAction::OpenPopup => {}
        GitLabAccountAction::Connect | GitLabAccountAction::Reconnect => {
            if !state.running {
                state.available = client_id.is_some();
                orchestrator
                    .gitlab_auth
                    .start(state, GitLabAuthOperation::Connect, client_id);
            }
        }
        GitLabAccountAction::Cancel | GitLabAccountAction::Disconnect => {
            orchestrator
                .gitlab_auth
                .start(state, GitLabAuthOperation::Disconnect, client_id);
        }
        GitLabAccountAction::OpenBrowser => {
            if safe_gitlab_verification_uri(&state.verification_uri)
                && crate::app::controller::util::open_in_shell(&state.verification_uri).is_err()
            {
                state.status = "The GitLab authorization page could not be opened.".to_string();
            }
        }
    }
}

pub(crate) fn poll_gitlab_oauth_flow(orchestrator: &mut OrchestratorApp, ctx: &egui::Context) {
    orchestrator
        .gitlab_auth
        .poll(&mut orchestrator.wizard_state.gitlab_auth);
    if orchestrator.wizard_state.gitlab_auth.needs_repaint() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

pub(crate) fn render_gitlab_popup_if_open(orchestrator: &mut OrchestratorApp, ctx: &egui::Context) {
    if let Some(action) = super::gitlab_auth_popup::render(
        ctx,
        &mut orchestrator.wizard_state.gitlab_auth,
        orchestrator.theme_palette,
    ) {
        apply_gitlab_action(orchestrator, action);
    }
}

#[cfg(test)]
mod gitlab_gl6_tests {
    use super::*;
    use crate::app::GitLabAuthTestStore as Store;
    use crate::ui::settings::tab_accounts::GitLabAccountAction;
    use std::sync::Arc;

    #[test]
    fn gitlab_gl6_full_app_account_action_dispatch_is_independent_and_drains() {
        let mut app = OrchestratorApp::new_isolated_for_test("gitlab-gl6-actions");
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while app.gitlab_auth.receiver.is_some() && std::time::Instant::now() < deadline {
            poll_gitlab_oauth_flow(&mut app, &ctx);
            std::thread::yield_now();
        }
        assert!(app.gitlab_auth.receiver.is_none());
        assert!(!app.wizard_state.gitlab_auth.running);
        let store = Arc::new(Store::default());
        app.gitlab_auth.session = crate::app::gitlab_auth_test_session(&store);
        app.wizard_state.github_auth_login = "github-sentinel".to_string();
        for action in [
            GitLabAccountAction::OpenPopup,
            GitLabAccountAction::Connect,
            GitLabAccountAction::Reconnect,
        ] {
            apply_gitlab_action_with_client_id(&mut app, action, None);
            assert!(app.wizard_state.gitlab_auth.popup_open);
            assert!(!app.wizard_state.gitlab_auth.running);
            assert!(app.gitlab_auth.receiver.is_none());
            assert!(store.calls.lock().unwrap().is_empty());
        }
        for action in [GitLabAccountAction::Cancel, GitLabAccountAction::Disconnect] {
            apply_gitlab_action_with_client_id(&mut app, action, None);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while app.gitlab_auth.receiver.is_some() && std::time::Instant::now() < deadline {
                poll_gitlab_oauth_flow(&mut app, &ctx);
                std::thread::yield_now();
            }
            assert!(app.gitlab_auth.receiver.is_none());
            assert!(!app.wizard_state.gitlab_auth.running);
            assert_eq!(app.wizard_state.gitlab_auth.login, "");
        }
        assert_eq!(*store.calls.lock().unwrap(), ["delete", "delete"]);
        assert_eq!(app.wizard_state.github_auth_login, "github-sentinel");
    }
}
