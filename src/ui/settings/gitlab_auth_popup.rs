// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::app::{GitLabAuthState, safe_gitlab_verification_uri};
use crate::ui::orchestrator::widgets::{BtnOpts, redesign_btn, redesign_window_title};
use crate::ui::settings::tab_accounts::GitLabAccountAction;
use crate::ui::shared::redesign_tokens::ThemePalette;

pub(super) fn render(
    ctx: &egui::Context,
    state: &mut GitLabAuthState,
    palette: ThemePalette,
) -> Option<GitLabAccountAction> {
    if !state.popup_open {
        return None;
    }
    let mut open = state.popup_open;
    let mut action = None;
    egui::Window::new(redesign_window_title(palette, "Connect GitLab"))
        .open(&mut open)
        .collapsible(true)
        .resizable(true)
        .default_size(egui::vec2(420.0, 180.0))
        .show(ctx, |ui| {
            action = render_popup_body(ui, state, palette);
        });
    state.popup_open = open && state.popup_open;
    action
}

fn render_popup_body(
    ui: &mut egui::Ui,
    state: &mut GitLabAuthState,
    palette: ThemePalette,
) -> Option<GitLabAccountAction> {
    let mut action = None;
    if state.available {
        if !state.login.is_empty() && !state.failed {
            ui.label(format!("Connected as {}", state.login));
        }
        if !state.status.is_empty() {
            ui.label(&state.status);
        }
        if !state.user_code.is_empty() {
            ui.label("Enter this code on GitLab:");
            ui.monospace(&state.user_code);
        }
        if !state.verification_uri.is_empty()
            && safe_gitlab_verification_uri(&state.verification_uri)
        {
            ui.label("Open this URL:");
            ui.monospace(&state.verification_uri);
        }
        if state.running {
            ui.spinner();
        }
    } else {
        ui.label("GitLab sign-in is unavailable in this build.");
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        if state.available {
            if safe_gitlab_verification_uri(&state.verification_uri)
                && button(ui, palette, "Open GitLab")
            {
                action = Some(GitLabAccountAction::OpenBrowser);
            }
            if state.running {
                if button(ui, palette, "Cancel") {
                    action = Some(GitLabAccountAction::Cancel);
                }
            } else {
                if state.login.is_empty() {
                    if button(ui, palette, "Connect") {
                        action = Some(GitLabAccountAction::Connect);
                    }
                } else if button(ui, palette, "Reconnect") {
                    action = Some(GitLabAccountAction::Reconnect);
                }
                if (!state.login.is_empty() || state.failed) && button(ui, palette, "Disconnect") {
                    action = Some(GitLabAccountAction::Disconnect);
                }
            }
        }
        if button(ui, palette, "Close") {
            state.popup_open = false;
        }
    });
    action
}

fn button(ui: &mut egui::Ui, palette: ThemePalette, label: &str) -> bool {
    redesign_btn(
        ui,
        palette,
        label,
        BtnOpts {
            small: true,
            ..Default::default()
        },
    )
    .clicked()
}
