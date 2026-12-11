// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::app::state::{Step5State, WizardState};
use crate::app::step5::install_flow::step3_install_block_reason;
use crate::registry::operations;
use crate::ui::install::state_install::{
    InstallScreenState, InstallStage, PipelineKind, ReviewOrigin,
};
use crate::ui::orchestrator::nav_destination::NavDestination;
use crate::ui::orchestrator::orchestrator_app::OrchestratorApp;
use crate::ui::orchestrator::page_router;
use crate::ui::orchestrator::widgets::help_button::{self, HelpPage};
use crate::ui::orchestrator::widgets::{BtnOpts, redesign_btn, render_screen_title};
use crate::ui::shared::redesign_tokens::{
    REDESIGN_BORDER_RADIUS_U8, REDESIGN_BORDER_WIDTH_PX, ThemePalette, redesign_border_strong,
    redesign_shell_bg, redesign_text_primary,
};
use crate::ui::step5::action_step5::Step5Action;
use crate::ui::workspace::state_workspace::WorkspaceStep;
use crate::ui::workspace::step5::state_workspace_step5::PostInstallAction;
use crate::ui::workspace::step5::{post_install_actions, success_banner};
use crate::ui::workspace::{workspace_nav_bar, workspace_progress_bar, workspace_view};

const FALLBACK_NAME: &str = "Shared modlist";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum StageInstallingOutcome {
    #[default]
    Stay,
    Back(InstallStage),
    BackToGallery,
    BackAfterCompletedInstall,
    Nav(NavDestination),
}

pub fn render(ui: &mut egui::Ui, orchestrator: &mut OrchestratorApp) -> StageInstallingOutcome {
    let palette = orchestrator.theme_palette;
    let gallery = is_gallery_install(&orchestrator.install_screen_state);
    let dest = orchestrator
        .install_screen_state
        .destination
        .trim()
        .to_string();
    let entry = orchestrator
        .registry
        .entries
        .iter()
        .find(|e| e.destination_folder.trim() == dest && !dest.is_empty())
        .cloned();
    let registered_name = entry.as_ref().filter(|_| gallery).map(|e| e.name.as_str());
    let name = orchestrator
        .install_screen_state
        .parsed_preview
        .as_ref()
        .and_then(|p| p.name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| registered_name.map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or(FALLBACK_NAME)
        .to_string();

    let mut outcome = if gallery {
        render_gallery_header(ui, palette, &name);
        StageInstallingOutcome::Stay
    } else {
        render_header(ui, orchestrator, palette, &name)
    };
    ui.add_space(10.0);
    sync_share_provenance(orchestrator, entry.as_ref());

    let fallback_entry = crate::registry::model::ModlistEntry::default();
    let entry_for_row = entry.as_ref().unwrap_or(&fallback_entry);
    let (action, post_install_action) = if gallery {
        workspace_progress_bar::render_gallery_install(ui, palette);
        workspace_view::render_step_body(ui, palette, WorkspaceStep::Step5, |ui| {
            render_body(ui, orchestrator, entry_for_row)
        })
    } else {
        render_body(ui, orchestrator, entry_for_row)
    };

    request_install_start(orchestrator, action.as_ref(), entry.is_some());

    if gallery
        && workspace_nav_bar::render_gallery_install(
            ui,
            palette,
            !gallery_back_available(orchestrator),
        )
    {
        outcome = StageInstallingOutcome::BackToGallery;
    }

    match post_install_action {
        Some(PostInstallAction::ReturnToHome) => {
            outcome = StageInstallingOutcome::Nav(NavDestination::Home);
        }
        Some(PostInstallAction::OpenGameFolder) => {
            open_game_folder_after_install(orchestrator, entry, &name, &dest);
        }
        None => {}
    }

    outcome
}

pub(crate) const fn is_gallery_install(state: &InstallScreenState) -> bool {
    matches!(state.review.origin, ReviewOrigin::Details)
        && matches!(state.pipeline_kind, PipelineKind::Install)
}

pub(crate) const fn gallery_back_available(orchestrator: &OrchestratorApp) -> bool {
    let install = &orchestrator.install_screen_state;
    let pending_start = orchestrator.step5_prep_rx.is_some()
        || orchestrator.step5_pending_start.is_some()
        || (install.pipeline_flags.armed() && !install.auto_start_fired());
    !page_router::step5_attempt_in_progress(&orchestrator.wizard_state, pending_start)
}

fn render_body(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    entry: &crate::registry::model::ModlistEntry,
) -> (Option<Step5Action>, Option<PostInstallAction>) {
    let palette = orchestrator.theme_palette;
    success_banner::render(ui, palette, &orchestrator.wizard_state, entry);
    let post_install_action =
        post_install_actions::render(ui, palette, &orchestrator.wizard_state, entry);

    let exe_fingerprint = orchestrator.exe_fingerprint.clone();
    crate::ui::step5::service_diagnostics_support_step5::apply_diagnostic_log_level(
        &mut orchestrator.wizard_state.step1,
        orchestrator.dev_mode,
        orchestrator.dev_mode_cli_flag,
    );
    let panel_rect = ui.available_rect_before_wrap();
    let action = clipped_pane(ui, panel_rect, |ui| {
        crate::ui::step5::page_step5::render(
            ui,
            &mut orchestrator.wizard_state,
            &mut orchestrator.step5_console_view,
            orchestrator.step5_terminal.as_mut(),
            orchestrator.step5_terminal_error.as_deref(),
            crate::ui::step5::content_step5::Step5RenderCtx {
                dev_mode: orchestrator.dev_mode,
                exe_fingerprint: &exe_fingerprint,
                palette,
            },
        )
    });
    (action, post_install_action)
}

fn request_install_start(
    orchestrator: &mut OrchestratorApp,
    action: Option<&Step5Action>,
    registered: bool,
) {
    if action == Some(&Step5Action::StartInstall) {
        let s5 = &orchestrator.wizard_state.step5;
        let already_in_flight = s5.start_install_requested || s5.install_running || s5.prep_running;
        if already_in_flight {
            tracing::debug!(
                target = "orchestrator",
                "stage_installing: ignoring Step5Action::StartInstall — \
                 install already in flight"
            );
        } else {
            orchestrator.wizard_state.step5.start_install_requested = true;
        }
    }

    if !orchestrator.install_screen_state.auto_start_fired() {
        orchestrator.install_screen_state.set_auto_start_fired(true);
        let armed = orchestrator.install_screen_state.pipeline_flags.armed();
        let allowed = auto_start_allowed(
            &orchestrator.wizard_state,
            orchestrator.step5_terminal_error.as_deref(),
        );
        if auto_start_should_fire(armed, registered, allowed) {
            orchestrator.wizard_state.step5.start_install_requested = true;
            tracing::info!(
                target = "orchestrator",
                "install console: auto-starting the install (install as provided)"
            );
        }
    }
}

pub(crate) fn auto_start_allowed(state: &WizardState, terminal_error: Option<&str>) -> bool {
    let s5 = &state.step5;
    terminal_error.is_none()
        && !s5.start_install_requested
        && !s5.install_running
        && !s5.prep_running
        && step3_install_block_reason(state).is_none()
        && !(s5.has_run_once && !s5.resume_available && s5.last_exit_code == Some(0))
}

#[must_use]
pub(crate) const fn auto_start_should_fire(armed: bool, registered: bool, allowed: bool) -> bool {
    armed && registered && allowed
}

#[must_use]
pub(crate) const fn back_link_available(s5: &Step5State) -> bool {
    !(s5.start_install_requested || s5.prep_running || s5.install_running)
}

fn open_game_folder_after_install(
    orchestrator: &mut OrchestratorApp,
    entry: Option<crate::registry::model::ModlistEntry>,
    name: &str,
    dest: &str,
) {
    let preview_game = orchestrator
        .install_screen_state
        .parsed_preview
        .as_ref()
        .map(|preview| crate::registry::model::Game::from_legacy_string(&preview.game_install));
    let target = entry.or_else(|| {
        preview_game.map(|game| crate::registry::model::ModlistEntry {
            name: name.to_string(),
            destination_folder: dest.to_string(),
            game,
            ..Default::default()
        })
    });
    let result = target.map_or_else(
        || Err(format!("Couldn't find the game folder for \"{name}\".")),
        |target| operations::open_game_folder(&target),
    );
    if let Err(msg) = result {
        orchestrator.notification_manager.error(msg);
    }
}

fn render_gallery_header(ui: &mut egui::Ui, palette: ThemePalette, name: &str) {
    ui.horizontal_top(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            redesign_btn(
                ui,
                palette,
                "Share this modlist",
                BtnOpts {
                    small: true,
                    disabled: true,
                    ..Default::default()
                },
            )
            .on_hover_text("Already available in Gallery");
            ui.add_space(8.0);
            help_button::render(ui, palette, HelpPage::Installing);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(name)
                            .size(13.0)
                            .family(egui::FontFamily::Name("poppins_medium".into()))
                            .color(redesign_text_primary(palette)),
                    )
                    .truncate(),
                )
                .on_hover_text(name);
            });
        });
    });
}

fn render_header(
    ui: &mut egui::Ui,
    orchestrator: &OrchestratorApp,
    palette: ThemePalette,
    name: &str,
) -> StageInstallingOutcome {
    let back_target = if orchestrator.install_screen_state.preview_cached {
        InstallStage::Details
    } else {
        InstallStage::Gallery
    };
    let reset_due = page_router::completed_install_reset_due(orchestrator);
    let back_label = if reset_due || back_target == InstallStage::Gallery {
        "back to gallery"
    } else {
        "back to import"
    };
    let show_back = back_link_available(&orchestrator.wizard_state.step5);

    let mut outcome = StageInstallingOutcome::Stay;
    let sub = format!("{name} \u{00B7} live install console");
    ui.horizontal_top(|ui| {
        let right_block_w = if show_back { 145.0 + 30.0 } else { 30.0 };
        let title_w = (ui.available_width() - right_block_w).max(160.0);
        ui.allocate_ui_with_layout(
            egui::vec2(title_w, ui.available_height()),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                render_screen_title(ui, palette, "Installing modlist", Some(&sub));
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.add_space(0.0);
            if show_back && back_to_import_btn(ui, palette, back_label).clicked() {
                outcome = if reset_due {
                    StageInstallingOutcome::BackAfterCompletedInstall
                } else {
                    StageInstallingOutcome::Back(back_target)
                };
            }
            if show_back {
                ui.add_space(8.0);
            }
            help_button::render(ui, palette, HelpPage::Installing);
        });
    });
    outcome
}

fn sync_share_provenance(
    orchestrator: &mut OrchestratorApp,
    entry: Option<&crate::registry::model::ModlistEntry>,
) {
    if let Some(entry) = entry {
        orchestrator.wizard_state.set_modlist_share_provenance(
            Some(entry.name.clone()),
            entry.author.clone(),
            entry.description.clone(),
            entry.forked_from.clone(),
        );
        return;
    }

    if let Some(preview) = orchestrator.install_screen_state.parsed_preview.as_ref() {
        orchestrator.wizard_state.set_modlist_share_provenance(
            preview.name.clone(),
            preview.author.clone(),
            preview.description.clone(),
            preview.forked_from.clone(),
        );
    }
}

fn clipped_pane<R>(ui: &mut egui::Ui, rect: egui::Rect, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let clip = rect.intersect(ui.clip_rect());
    child.set_clip_rect(clip);
    let result = add(&mut child);
    ui.allocate_rect(rect, egui::Sense::hover());
    result
}

fn back_to_import_btn(ui: &mut egui::Ui, palette: ThemePalette, label: &str) -> egui::Response {
    let pad_x = 10.0;
    let pad_y = 4.0;
    let font_size = 12.0;
    let gap = 5.0;

    let fill = redesign_shell_bg(palette);
    let text_color = redesign_text_primary(palette);
    let border = redesign_border_strong(palette);

    let glyph_font = egui::FontId::new(font_size, egui::FontFamily::Name("firacode_nerd".into()));
    let prose_font = egui::FontId::new(font_size, egui::FontFamily::Name("poppins_medium".into()));

    let glyph_galley =
        ui.painter()
            .layout_no_wrap("\u{2190}".to_string(), glyph_font.clone(), text_color);
    let prose_galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), prose_font.clone(), text_color);

    let content_w = glyph_galley.size().x + gap + prose_galley.size().x;
    let content_h = glyph_galley.size().y.max(prose_galley.size().y);
    let desired = egui::vec2(
        f32::mul_add(pad_x, 2.0, content_w),
        f32::mul_add(pad_y, 2.0, content_h),
    );

    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());

    let pressed = response.is_pointer_button_down_on();
    let rect = if pressed {
        rect.translate(egui::vec2(1.0, 1.0))
    } else {
        rect
    };

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let radius = egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8);
        painter.rect_filled(rect, radius, fill);
        painter.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(REDESIGN_BORDER_WIDTH_PX, border),
            egui::StrokeKind::Inside,
        );
        let start_x = rect.center().x - content_w / 2.0;
        let cy = rect.center().y;
        painter.text(
            egui::pos2(start_x, cy),
            egui::Align2::LEFT_CENTER,
            "\u{2190}",
            glyph_font,
            text_color,
        );
        painter.text(
            egui::pos2(start_x + glyph_galley.size().x + gap, cy),
            egui::Align2::LEFT_CENTER,
            label,
            prose_font,
            text_color,
        );
    }

    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_name_is_the_spec_authoritative_string() {
        assert_eq!(FALLBACK_NAME, "Shared modlist");
    }

    #[test]
    fn outcome_default_is_stay() {
        assert_eq!(
            StageInstallingOutcome::default(),
            StageInstallingOutcome::Stay
        );
    }

    #[test]
    fn auto_start_allowed_on_a_fresh_console() {
        let state = WizardState::default();
        assert!(auto_start_allowed(&state, None));
    }

    #[test]
    fn auto_start_allowed_with_no_log_level_flags_set() {
        let mut state = WizardState::default();
        state.step1.rust_log_debug = false;
        state.step1.rust_log_trace = false;
        assert!(auto_start_allowed(&state, None));
    }

    #[test]
    fn auto_start_blocked_while_in_flight() {
        let mut state = WizardState::default();
        state.step5.start_install_requested = true;
        assert!(!auto_start_allowed(&state, None));

        let mut state = WizardState::default();
        state.step5.install_running = true;
        assert!(!auto_start_allowed(&state, None));

        let mut state = WizardState::default();
        state.step5.prep_running = true;
        assert!(!auto_start_allowed(&state, None));
    }

    #[test]
    fn auto_start_blocked_after_a_clean_install() {
        let mut state = WizardState::default();
        state.step5.has_run_once = true;
        state.step5.resume_available = false;
        state.step5.last_exit_code = Some(0);
        assert!(!auto_start_allowed(&state, None));

        state.step5.last_exit_code = Some(1);
        assert!(auto_start_allowed(&state, None));
    }

    #[test]
    fn auto_start_blocked_by_a_terminal_error() {
        let state = WizardState::default();
        assert!(!auto_start_allowed(&state, Some("boom")));
    }

    #[test]
    fn auto_start_requires_an_armed_pipeline() {
        assert!(!auto_start_should_fire(false, true, true));
        assert!(auto_start_should_fire(true, true, true));
        assert!(!auto_start_should_fire(false, true, false));
        assert!(!auto_start_should_fire(true, true, false));
    }

    #[test]
    fn auto_start_requires_a_registered_destination() {
        assert!(!auto_start_should_fire(true, false, true));
        assert!(auto_start_should_fire(true, true, true));
        assert!(!auto_start_should_fire(false, false, true));
        assert!(!auto_start_should_fire(true, false, false));
    }

    #[test]
    fn back_link_hidden_while_an_attempt_is_underway() {
        let mut s5 = Step5State::default();
        assert!(back_link_available(&s5));

        s5.start_install_requested = true;
        assert!(!back_link_available(&s5));

        let s5 = Step5State {
            prep_running: true,
            ..Default::default()
        };
        assert!(!back_link_available(&s5));

        let s5 = Step5State {
            install_running: true,
            ..Default::default()
        };
        assert!(!back_link_available(&s5));
    }

    #[test]
    fn back_target_is_details_when_cached_else_gallery() {
        use crate::ui::install::state_install::InstallScreenState;
        let mut st = InstallScreenState::default();
        assert!(!st.preview_cached);
        let t = if st.preview_cached {
            InstallStage::Details
        } else {
            InstallStage::Gallery
        };
        assert_eq!(
            t,
            InstallStage::Gallery,
            "no cached preview means Back returns to the gallery"
        );
        st.preview_cached = true;
        let t = if st.preview_cached {
            InstallStage::Details
        } else {
            InstallStage::Gallery
        };
        assert_eq!(
            t,
            InstallStage::Details,
            "a cached preview means Back returns to Details"
        );
    }
}
