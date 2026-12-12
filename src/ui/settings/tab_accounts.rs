// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::app::GitLabAuthState;
use crate::ui::orchestrator::orchestrator_app::OrchestratorApp;
use crate::ui::settings::oauth_glue;
use crate::ui::settings::widgets::account_card::{self, AccountCard, CardState};
use crate::ui::shared::redesign_tokens::ThemePalette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GitLabAccountAction {
    OpenPopup,
    Connect,
    Reconnect,
    Cancel,
    Disconnect,
    OpenBrowser,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountsAction {
    ToggleGitHub,
    GitLab(GitLabAccountAction),
}

pub fn render(ui: &mut egui::Ui, orchestrator: &mut OrchestratorApp) {
    let action = render_accounts(
        ui,
        &orchestrator.wizard_state.github_auth_login,
        &orchestrator.wizard_state.gitlab_auth,
        orchestrator.theme_palette,
    );
    match action {
        Some(AccountsAction::ToggleGitHub) => {
            if orchestrator
                .wizard_state
                .github_auth_login
                .trim()
                .is_empty()
            {
                oauth_glue::start_github_flow(orchestrator, false);
            } else {
                oauth_glue::disconnect_github(orchestrator);
            }
        }
        Some(AccountsAction::GitLab(action)) => {
            oauth_glue::apply_gitlab_action(orchestrator, action);
        }
        None => {}
    }
}

pub(crate) fn render_accounts(
    ui: &mut egui::Ui,
    github_login: &str,
    gitlab: &GitLabAuthState,
    palette: ThemePalette,
) -> Option<AccountsAction> {
    let mut action = None;
    let github_state = if github_login.trim().is_empty() {
        CardState::NotConnected
    } else {
        CardState::Connected {
            user_label: github_login.trim(),
        }
    };
    if account_card::render(
        ui,
        palette,
        AccountCard {
            initials: "GH",
            service_name: "GitHub",
            state: github_state,
            connect_label: "connect",
            disconnect_label: "disconnect",
            disabled: false,
        },
    ) {
        action = Some(AccountsAction::ToggleGitHub);
    }
    if let Some(gitlab_action) = render_gitlab_card(ui, gitlab, palette) {
        action = Some(AccountsAction::GitLab(gitlab_action));
    }
    let _ = account_card::render(
        ui,
        palette,
        AccountCard {
            initials: "M",
            service_name: "Mega",
            state: CardState::NotConnected,
            connect_label: "connect",
            disconnect_label: "disconnect",
            disabled: true,
        },
    );
    action
}

fn render_gitlab_card(
    ui: &mut egui::Ui,
    state: &GitLabAuthState,
    palette: ThemePalette,
) -> Option<GitLabAccountAction> {
    let card_state = if state.login.is_empty() || state.running || state.failed {
        CardState::NotConnected
    } else {
        CardState::Connected {
            user_label: &state.login,
        }
    };
    let connect_label = if state.running || !state.available {
        "details"
    } else {
        "connect"
    };
    let clicked = account_card::render(
        ui,
        palette,
        AccountCard {
            initials: "GL",
            service_name: "GitLab",
            state: card_state,
            connect_label,
            disconnect_label: "disconnect",
            disabled: false,
        },
    );
    if !state.available {
        ui.label("GitLab sign-in is unavailable in this build.");
    } else if state.running {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(&state.status);
        });
    } else if !state.status.is_empty() {
        ui.label(&state.status);
    }
    if clicked {
        Some(if state.running || !state.available {
            GitLabAccountAction::OpenPopup
        } else if state.login.is_empty() || state.failed {
            GitLabAccountAction::Connect
        } else {
            GitLabAccountAction::Disconnect
        })
    } else {
        None
    }
}

#[cfg(test)]
mod gitlab_auth_tests {
    use std::path::PathBuf;

    use egui_kittest::Harness;

    use super::*;
    use crate::ui::settings::gitlab_auth_popup;

    #[derive(Clone, Copy)]
    enum Surface {
        Accounts,
        Card,
        Popup,
    }

    struct Scene {
        github: String,
        gitlab: GitLabAuthState,
        palette: ThemePalette,
        surface: Surface,
        action: Option<AccountsAction>,
    }

    fn state(name: &str) -> GitLabAuthState {
        let mut state = GitLabAuthState {
            available: true,
            popup_open: true,
            generation: 1,
            ..Default::default()
        };
        match name {
            "pending" => {
                state.running = true;
                state.user_code = "ABCD-EFGH".to_string();
                state.verification_uri =
                    "https://gitlab.com/oauth/device?user_code=ABCD-EFGH".to_string();
                state.status = "Waiting for GitLab authorization…".to_string();
            }
            "connected" => state.login = "gitlab-fixture".to_string(),
            "failed" => {
                state.failed = true;
                state.status = "GitLab authorization was denied".to_string();
            }
            "unavailable" => state.available = false,
            _ => {}
        }
        state
    }

    fn scene(
        size: egui::Vec2,
        palette: ThemePalette,
        name: &str,
        surface: Surface,
    ) -> Harness<'static, Scene> {
        let mut fonts = false;
        Harness::builder()
            .with_size(size)
            .with_max_steps(32)
            .build_ui_state(
                move |root_ui, scene: &mut Scene| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts {
                        crate::ui::shared::redesign_fonts::install_redesign_fonts(ctx);
                        fonts = true;
                        ctx.request_repaint();
                        return;
                    }
                    ctx.set_visuals(crate::ui::shared::redesign_visuals::build_for(
                        scene.palette,
                    ));
                    root_ui.set_style(ctx.global_style());
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let action = match scene.surface {
                            Surface::Accounts => {
                                render_accounts(ui, &scene.github, &scene.gitlab, scene.palette)
                            }
                            Surface::Card => render_gitlab_card(ui, &scene.gitlab, scene.palette)
                                .map(AccountsAction::GitLab),
                            Surface::Popup => None,
                        };
                        if action.is_some() {
                            scene.action = action;
                        }
                    });
                    if matches!(scene.surface, Surface::Popup) {
                        let action =
                            gitlab_auth_popup::render(ctx, &mut scene.gitlab, scene.palette)
                                .map(AccountsAction::GitLab);
                        if action.is_some() {
                            scene.action = action;
                        }
                    }
                },
                Scene {
                    github: "github-sentinel".to_string(),
                    gitlab: state(name),
                    palette,
                    surface,
                    action: None,
                },
            )
    }

    fn bounds(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| bounds(shape, label)),
            _ => None,
        }
    }

    fn visible(harness: &Harness<'_, Scene>, label: &str, size: egui::Vec2) {
        let rect = harness
            .output()
            .shapes
            .iter()
            .find_map(|shape| bounds(&shape.shape, label))
            .unwrap_or_else(|| panic!("Missing actual painted text: {label}"));
        assert!(
            rect.left() >= 0.0
                && rect.top() >= 0.0
                && rect.right() <= size.x
                && rect.bottom() <= size.y,
            "{label}: {rect:?} outside {size:?}"
        );
    }

    fn painted(shape: &egui::Shape, output: &mut String) {
        match shape {
            egui::Shape::Text(text) => {
                output.push_str(text.galley.text());
                output.push('\n');
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    painted(shape, output);
                }
            }
            _ => {}
        }
    }

    fn click(harness: &mut Harness<'_, Scene>, label: &str) {
        let pos = harness
            .output()
            .shapes
            .iter()
            .find_map(|shape| bounds(&shape.shape, label))
            .unwrap()
            .center();
        harness.input_mut().events.extend([
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        harness.run_steps(4);
    }

    #[test]
    fn accounts_render_preserves_github_mega_and_independent_gitlab_states() {
        for palette in [ThemePalette::Dark, ThemePalette::Light] {
            let size = egui::vec2(900.0, 600.0);
            for name in [
                "disconnected",
                "pending",
                "connected",
                "failed",
                "unavailable",
            ] {
                let harness = scene(size, palette, name, Surface::Accounts);
                for label in ["GitHub", "GitLab", "Mega", "as @github-sentinel"] {
                    visible(&harness, label, size);
                }
                match name {
                    "connected" => visible(&harness, "as @gitlab-fixture", size),
                    "failed" => visible(&harness, "GitLab authorization was denied", size),
                    "unavailable" => visible(
                        &harness,
                        "GitLab sign-in is unavailable in this build.",
                        size,
                    ),
                    "pending" => visible(&harness, "Waiting for GitLab authorization…", size),
                    _ => {}
                }
                let mut text = String::new();
                for shape in &harness.output().shapes {
                    painted(&shape.shape, &mut text);
                }
                for secret in [
                    "fixture-access-secret",
                    "fixture-refresh-secret",
                    "fixture-device-secret",
                ] {
                    assert!(!text.contains(secret));
                }
                assert_eq!(harness.state().github, "github-sentinel");
            }
        }
    }

    #[test]
    fn gitlab_card_clicks_emit_real_connect_disconnect_and_details_actions() {
        for (name, label, expected) in [
            ("disconnected", "connect", GitLabAccountAction::Connect),
            ("connected", "disconnect", GitLabAccountAction::Disconnect),
            ("failed", "connect", GitLabAccountAction::Connect),
            ("pending", "details", GitLabAccountAction::OpenPopup),
            ("unavailable", "details", GitLabAccountAction::OpenPopup),
        ] {
            let mut harness = scene(
                egui::vec2(800.0, 500.0),
                ThemePalette::Dark,
                name,
                Surface::Card,
            );
            click(&mut harness, label);
            assert_eq!(
                harness.state().action,
                Some(AccountsAction::GitLab(expected))
            );
            assert_eq!(harness.state().github, "github-sentinel");
        }
    }

    #[test]
    fn popup_clicks_emit_reconnect_cancel_browser_and_disconnect_actions() {
        for (name, label, expected) in [
            ("disconnected", "Connect", GitLabAccountAction::Connect),
            ("connected", "Reconnect", GitLabAccountAction::Reconnect),
            ("connected", "Disconnect", GitLabAccountAction::Disconnect),
            ("pending", "Cancel", GitLabAccountAction::Cancel),
            ("pending", "Open GitLab", GitLabAccountAction::OpenBrowser),
            ("failed", "Disconnect", GitLabAccountAction::Disconnect),
        ] {
            let mut harness = scene(
                egui::vec2(800.0, 600.0),
                ThemePalette::Dark,
                name,
                Surface::Popup,
            );
            click(&mut harness, label);
            assert_eq!(
                harness.state().action,
                Some(AccountsAction::GitLab(expected))
            );
        }
        let mut harness = scene(
            egui::vec2(800.0, 600.0),
            ThemePalette::Dark,
            "unavailable",
            Surface::Popup,
        );
        click(&mut harness, "Close");
        assert!(!harness.state().gitlab.popup_open);
        assert!(harness.state().action.is_none());
    }

    #[test]
    fn gitlab_auth_accounts_render() {
        for (palette_name, palette) in
            [("dark", ThemePalette::Dark), ("light", ThemePalette::Light)]
        {
            for (width, size) in [
                ("normal", egui::vec2(900.0, 600.0)),
                ("narrow", egui::vec2(620.0, 600.0)),
            ] {
                for name in [
                    "disconnected",
                    "pending",
                    "connected",
                    "failed",
                    "unavailable",
                ] {
                    for (surface_name, surface) in
                        [("accounts", Surface::Accounts), ("popup", Surface::Popup)]
                    {
                        let mut harness = scene(size, palette, name, surface);
                        if matches!(surface, Surface::Accounts) {
                            visible(&harness, "GitLab", size);
                        } else {
                            visible(&harness, "Close", size);
                        }
                        if let Some(directory) = std::env::var_os("BIO_TEST_SCREENSHOT_DIR") {
                            let directory = PathBuf::from(directory);
                            std::fs::create_dir_all(&directory).unwrap();
                            harness
                                .render()
                                .unwrap()
                                .save(directory.join(format!(
                                    "gitlab-{surface_name}-{name}-{palette_name}-{width}.png"
                                )))
                                .unwrap();
                        }
                    }
                }
            }
        }
    }
}
