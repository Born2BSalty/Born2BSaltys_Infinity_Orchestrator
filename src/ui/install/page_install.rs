// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;
use tracing::warn;

use crate::app::modlist_share::preview_modlist_share_code;
use crate::gallery_feed::index::FeedEntry;
use crate::install_runtime::fork_pipeline_arm::{self, ForkArmRequest};
use crate::install_runtime::{fork_route, start_hooks};
use crate::registry::share_export;
use crate::ui::install::drawers;
use crate::ui::install::gallery::catalog;
use crate::ui::install::stage_details::{self, DetailsHeader, DetailsOutcome};
use crate::ui::install::stage_downloading::{self, DownloadScreenCopy, DownloadingOutcome};
use crate::ui::install::stage_fork_download::{self, ForkDownloadOutcome};
use crate::ui::install::stage_gallery::{self, GalleryOutcome};
use crate::ui::install::stage_installing::{self, StageInstallingOutcome};
use crate::ui::install::stage_paste::{self, PasteOutcome};
use crate::ui::install::stage_review;
use crate::ui::install::state_install::{
    AnswerLanguageIssue, DrawerKind, DrawerState, InstallScreenState, InstallStage, PipelineKind,
    ReviewOrigin,
};
use crate::ui::orchestrator::nav_destination::NavDestination;
use crate::ui::orchestrator::orchestrator_app::OrchestratorApp;
use crate::ui::orchestrator::widgets::NotificationManager;
use crate::ui::shared::redesign_tokens::ThemePalette;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InstallRequest {
    Stage(InstallStage),
    Nav(NavDestination),
}

pub fn render(ui: &mut egui::Ui, orchestrator: &mut OrchestratorApp, ctx: &egui::Context) {
    let palette = orchestrator.theme_palette;

    let request = match orchestrator.install_screen_state.stage {
        InstallStage::Gallery => gallery_stage(
            ui,
            palette,
            &mut orchestrator.install_screen_state,
            &orchestrator.wizard_state.step1,
            &mut orchestrator.notification_manager,
        ),
        InstallStage::Details => details_stage(ui, palette, orchestrator, ctx),
        InstallStage::Paste => paste_stage(
            ui,
            palette,
            &mut orchestrator.install_screen_state,
            &orchestrator.wizard_state.step1,
        ),
        InstallStage::Downloading => downloading_stage(ui, orchestrator),
        InstallStage::InstallingStub => installing_stage(ui, orchestrator),
    };

    if let Some(req) = request {
        match req {
            InstallRequest::Stage(stage) => {
                orchestrator.install_screen_state.stage = stage;
            }
            InstallRequest::Nav(dest) => {
                orchestrator.nav = dest;
            }
        }
        ctx.request_repaint();
    }
}

fn gallery_stage(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    state: &mut InstallScreenState,
    step1: &crate::app::state::Step1State,
    notification_manager: &mut NotificationManager,
) -> Option<InstallRequest> {
    match stage_gallery::render(ui, palette, state, step1) {
        GalleryOutcome::OpenPaste => Some(open_paste_from_gallery(state)),
        GalleryOutcome::OpenFile => open_file_from_gallery(state, step1, notification_manager),
        GalleryOutcome::OpenDetails(id) => {
            state.gallery.selected = Some(id);
            let entry = selected_entry(state)?.clone();
            open_details_from_gallery_entry(&entry, state, step1, notification_manager)
        }
        GalleryOutcome::Stay => None,
    }
}

fn open_file_from_gallery(
    state: &mut InstallScreenState,
    step1: &crate::app::state::Step1State,
    notification_manager: &mut NotificationManager,
) -> Option<InstallRequest> {
    let path = rfd::FileDialog::new()
        .add_filter(
            crate::app::modlist_biolist::BIOLIST_FILTER_LABEL,
            &[crate::app::modlist_biolist::BIOLIST_EXTENSION],
        )
        .pick_file()?;
    match crate::app::modlist_biolist::read_share_code(&path) {
        Ok(code) => open_details_from_code(state, step1, code, notification_manager),
        Err(msg) => {
            notification_manager.error(msg);
            None
        }
    }
}

pub(crate) fn open_details_from_code(
    state: &mut InstallScreenState,
    step1: &crate::app::state::Step1State,
    code: String,
    notification_manager: &mut NotificationManager,
) -> Option<InstallRequest> {
    state.clear_preview();
    state.import_code = code;
    run_preview_parse(state, step1);
    if let Some(msg) = state.preview_parse_error.clone() {
        notification_manager.error(format!("Couldn't read that modlist file: {msg}"));
        state.import_code.clear();
        return None;
    }
    state.review.origin = ReviewOrigin::File;
    state.review.name = state
        .parsed_preview
        .as_ref()
        .map_or_else(String::new, |preview| {
            stage_review::display_name("", preview)
        });
    state.review.modify = false;
    state.gallery.selected = None;
    Some(InstallRequest::Stage(InstallStage::Details))
}

fn details_stage(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    orchestrator: &mut OrchestratorApp,
    ctx: &egui::Context,
) -> Option<InstallRequest> {
    let origin = orchestrator.install_screen_state.review.origin;
    let Some(counts) = orchestrator.install_screen_state.inside_counts().cloned() else {
        orchestrator.install_screen_state.gallery.selected = None;
        orchestrator.install_screen_state.clear_preview();
        return Some(InstallRequest::Stage(InstallStage::Gallery));
    };
    let Some(preview) = orchestrator.install_screen_state.parsed_preview.clone() else {
        orchestrator.install_screen_state.gallery.selected = None;
        orchestrator.install_screen_state.clear_preview();
        return Some(InstallRequest::Stage(InstallStage::Gallery));
    };
    let mut header = if origin == ReviewOrigin::Details {
        let Some(entry) = selected_entry(&orchestrator.install_screen_state) else {
            orchestrator.install_screen_state.gallery.selected = None;
            orchestrator.install_screen_state.clear_preview();
            return Some(InstallRequest::Stage(InstallStage::Gallery));
        };
        DetailsHeader::from_gallery_entry(entry, &preview)
    } else {
        DetailsHeader::from_preview(
            &preview,
            &orchestrator.install_screen_state.review.name,
            origin,
        )
    };
    let availability = stage_review::modify_choice_available(origin, preview.allow_auto_install);
    header
        .source_compat_issue
        .clone_from(&orchestrator.install_screen_state.source_compat_issue);
    header
        .source_residue_issue
        .clone_from(&orchestrator.install_screen_state.source_residue_issue);
    header
        .unresolved_sources_issue
        .clone_from(&orchestrator.install_screen_state.unresolved_sources_issue);
    let mut fork_info_open = orchestrator.install_screen_state.fork_info_open;

    let outcome = stage_details::render(
        ui,
        palette,
        ctx,
        &header,
        &counts,
        availability,
        &mut fork_info_open,
    );
    orchestrator.install_screen_state.fork_info_open = fork_info_open;

    let stage_request = match outcome {
        DetailsOutcome::Back => Some(details_back(
            &mut orchestrator.install_screen_state,
            &mut orchestrator.pending_reinstall_id,
        )),
        DetailsOutcome::OpenDrawer(kind) => {
            orchestrator.install_screen_state.drawer.open = Some(kind);
            None
        }
        DetailsOutcome::Stay => None,
    };

    stage_request.or_else(|| drawer_request(orchestrator, ctx, palette))
}

fn drawer_request(
    orchestrator: &mut OrchestratorApp,
    ctx: &egui::Context,
    palette: ThemePalette,
) -> Option<InstallRequest> {
    match drawers::render(
        ctx,
        palette,
        &mut orchestrator.install_screen_state,
        &orchestrator.registry,
        drawers::install_drawer::DrawerIds {
            pending_reinstall_id: orchestrator.pending_reinstall_id.as_deref(),
            installing_id: orchestrator.active_install_modlist_id.as_deref(),
        },
    ) {
        drawers::DrawerOutcome::BeginInstall => {
            Some(InstallRequest::Stage(begin_install(orchestrator)))
        }
        drawers::DrawerOutcome::BeginImport => {
            begin_import(orchestrator).map(InstallRequest::Stage)
        }
        drawers::DrawerOutcome::Stay => None,
    }
}

fn details_back(
    state: &mut InstallScreenState,
    pending_reinstall_id: &mut Option<String>,
) -> InstallRequest {
    match state.review.origin {
        ReviewOrigin::Details | ReviewOrigin::File => {
            state.clear_preview();
            state.import_code.clear();
            state.gallery.selected = None;
            InstallRequest::Stage(InstallStage::Gallery)
        }
        ReviewOrigin::Paste => {
            state.drawer = DrawerState::default();
            state.fork_info_open = false;
            InstallRequest::Stage(InstallStage::Paste)
        }
        ReviewOrigin::Reinstall => {
            state.clear_preview();
            *pending_reinstall_id = None;
            InstallRequest::Stage(InstallStage::Gallery)
        }
    }
}

fn open_paste_from_gallery(state: &mut InstallScreenState) -> InstallRequest {
    state.clear_preview();
    state.import_code.clear();
    InstallRequest::Stage(InstallStage::Paste)
}

fn paste_stage(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    state: &mut InstallScreenState,
    step1: &crate::app::state::Step1State,
) -> Option<InstallRequest> {
    match stage_paste::render(ui, palette, state) {
        PasteOutcome::Advance(InstallStage::Details) => {
            run_preview_parse(state, step1);
            if state.preview_parse_error.is_some() {
                return None;
            }
            state.review.origin = ReviewOrigin::Paste;
            state.review.name = state
                .parsed_preview
                .as_ref()
                .map_or_else(String::new, |preview| {
                    stage_review::display_name("", preview)
                });
            state.review.modify = false;
            state.gallery.selected = None;
            Some(InstallRequest::Stage(InstallStage::Details))
        }
        PasteOutcome::Advance(next) => Some(InstallRequest::Stage(next)),
        PasteOutcome::Stay => None,
    }
}

fn begin_install(orchestrator: &mut OrchestratorApp) -> InstallStage {
    let inputs = stage_downloading::LivePipelineInputs::from(orchestrator);
    if let Err(reason) = stage_downloading::validate_pipeline_proposal(orchestrator, &inputs) {
        stage_downloading::set_pipeline_arm_error(orchestrator, &reason);
        orchestrator.notification_manager.error(reason);
        orchestrator.install_screen_state.drawer.open = Some(DrawerKind::Install);
        return InstallStage::Details;
    }
    orchestrator.install_screen_state.pipeline_arm_error = None;
    refresh_source_compat_issue(
        &mut orchestrator.install_screen_state,
        &orchestrator.wizard_state.step1,
    );
    if stage_review::source_notice_blocks(&orchestrator.install_screen_state)
        || orchestrator
            .install_screen_state
            .game_version_issue
            .is_some()
    {
        orchestrator.install_screen_state.drawer.open = Some(DrawerKind::Install);
        return InstallStage::Details;
    }
    {
        let state = &mut orchestrator.install_screen_state;
        state.destination = state.destination.trim().to_string();
        state.import_code = state.import_code.trim().to_string();
        state.pipeline_kind = PipelineKind::Install;
        state.set_auto_start_fired(false);
        state.drawer.open = None;

        let typed = state.review.name.trim().to_string();
        let current = state
            .parsed_preview
            .as_ref()
            .and_then(|p| p.name.as_deref())
            .unwrap_or("")
            .trim()
            .to_string();
        if !typed.is_empty() && typed != current {
            if let Some(preview) = state.parsed_preview.as_mut() {
                preview.name = Some(typed.clone());
            }
            match share_export::set_packed_name(&state.import_code, &typed) {
                Ok(renamed) => state.import_code = renamed,
                Err(err) => {
                    warn!(
                        target = "orchestrator",
                        "Begin Install: could not write the typed name into the share code: {err}"
                    );
                }
            }
        }
    }
    orchestrator.wizard_state.pending_install_choice = Some("Install as provided".to_string());
    orchestrator.wizard_state.pending_install_source = Some(install_source_label(
        orchestrator.install_screen_state.review.origin,
    ));
    orchestrator.wizard_state.pending_install_choice_modlist_id = None;

    if let Some(reinstall_id) = orchestrator.pending_reinstall_id.clone() {
        let OrchestratorApp {
            wizard_state,
            registry,
            registry_store,
            pending_reinstall_id,
            ..
        } = &mut *orchestrator;
        start_hooks::reinstall_flip_at_install_click(
            &reinstall_id,
            wizard_state,
            registry,
            registry_store,
            pending_reinstall_id,
        );
    }

    InstallStage::Downloading
}

fn begin_import(orchestrator: &mut OrchestratorApp) -> Option<InstallStage> {
    refresh_source_compat_issue(
        &mut orchestrator.install_screen_state,
        &orchestrator.wizard_state.step1,
    );
    if orchestrator
        .install_screen_state
        .game_version_issue
        .is_some()
    {
        orchestrator.install_screen_state.drawer.open = Some(DrawerKind::Install);
        return None;
    }
    let preview = orchestrator.install_screen_state.parsed_preview.clone()?;
    let name = orchestrator.install_screen_state.review.name.clone();
    let destination = orchestrator
        .install_screen_state
        .destination
        .trim()
        .to_string();
    let code = orchestrator
        .install_screen_state
        .import_code
        .trim()
        .to_string();
    let choice = orchestrator.install_screen_state.destination_choice;

    match fork_pipeline_arm::mint_and_arm(
        orchestrator,
        &ForkArmRequest {
            preview: &preview,
            name: &name,
            destination: &destination,
            code: &code,
            choice,
        },
    ) {
        Ok(_) => {
            orchestrator.wizard_state.pending_install_choice =
                Some("Review and modify".to_string());
            orchestrator.wizard_state.pending_install_source = Some(install_source_label(
                orchestrator.install_screen_state.review.origin,
            ));
            orchestrator.wizard_state.pending_install_choice_modlist_id = None;
            Some(InstallStage::Downloading)
        }
        Err(err) => {
            warn!(
                target = "orchestrator",
                "Details: fork mint_and_arm failed: {err}"
            );
            orchestrator
                .notification_manager
                .error(format!("Could not start the import: {err}"));
            None
        }
    }
}

fn downloading_stage(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
) -> Option<InstallRequest> {
    match orchestrator.install_screen_state.pipeline_kind {
        PipelineKind::Install => {
            match stage_downloading::render_live(ui, orchestrator, DownloadScreenCopy::INSTALL) {
                DownloadingOutcome::Cancel => {
                    orchestrator.wizard_state.pending_install_choice = None;
                    orchestrator.wizard_state.pending_install_source = None;
                    orchestrator.wizard_state.pending_install_choice_modlist_id = None;
                    orchestrator.reset_install_screen_to_gallery();
                    Some(InstallRequest::Stage(InstallStage::Gallery))
                }
                DownloadingOutcome::Advance => {
                    Some(InstallRequest::Stage(InstallStage::InstallingStub))
                }
                DownloadingOutcome::OpenWorkspace => {
                    open_workspace_or_reset_to_gallery(orchestrator)
                }
                DownloadingOutcome::Stay => None,
            }
        }
        PipelineKind::Fork => match stage_fork_download::render_live(ui, orchestrator) {
            ForkDownloadOutcome::Cancel => {
                orchestrator.wizard_state.pending_install_choice = None;
                orchestrator.wizard_state.pending_install_source = None;
                orchestrator.wizard_state.pending_install_choice_modlist_id = None;
                orchestrator.reset_install_screen_to_gallery();
                Some(InstallRequest::Stage(InstallStage::Gallery))
            }
            ForkDownloadOutcome::Import => {
                let id = orchestrator.active_install_modlist_id.clone()?;
                let labels = orchestrator
                    .wizard_state
                    .step2
                    .skipped_manual_downloads
                    .clone();
                fork_route::extract_complete_route_to_workspace(orchestrator, id);
                if !labels.is_empty() {
                    warn_continued_without(orchestrator, &labels);
                }
                None
            }
            ForkDownloadOutcome::Stay => None,
        },
    }
}

fn open_workspace_or_reset_to_gallery(
    orchestrator: &mut OrchestratorApp,
) -> Option<InstallRequest> {
    let Some(id) = orchestrator.active_install_modlist_id.clone() else {
        orchestrator
            .notification_manager
            .error("The install lost track of its modlist; start it again from the gallery.");
        orchestrator.wizard_state.pending_install_choice = None;
        orchestrator.wizard_state.pending_install_source = None;
        orchestrator.wizard_state.pending_install_choice_modlist_id = None;
        orchestrator.reset_install_screen_to_gallery();
        return Some(InstallRequest::Stage(InstallStage::Gallery));
    };
    let labels = orchestrator
        .wizard_state
        .step2
        .skipped_manual_downloads
        .clone();
    fork_route::route_to_workspace(orchestrator, id);
    warn_continued_without(orchestrator, &labels);
    None
}

fn install_source_label(origin: ReviewOrigin) -> String {
    match origin {
        ReviewOrigin::Details => "Gallery modlist".to_string(),
        ReviewOrigin::Paste => "Pasted share code".to_string(),
        ReviewOrigin::File => "Imported file".to_string(),
        ReviewOrigin::Reinstall => "Reinstall".to_string(),
    }
}

fn warn_continued_without(orchestrator: &mut OrchestratorApp, labels: &[String]) {
    let n = labels.len();
    let word = if n == 1 { "mod" } else { "mods" };
    orchestrator.notification_manager.warn_persistent(format!(
        "Continued without {n} {word}: {}",
        labels.join(", ")
    ));
}

fn installing_stage(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
) -> Option<InstallRequest> {
    let outcome = stage_installing::render(ui, orchestrator);
    console_back_request(orchestrator, outcome)
}

fn console_back_request(
    orchestrator: &mut OrchestratorApp,
    outcome: StageInstallingOutcome,
) -> Option<InstallRequest> {
    match outcome {
        StageInstallingOutcome::Back(stage) => {
            if stage == InstallStage::Details {
                orchestrator.install_screen_state.drawer.open = Some(DrawerKind::Install);
            }
            Some(InstallRequest::Stage(stage))
        }
        StageInstallingOutcome::BackToGallery => {
            if !stage_installing::is_gallery_install(&orchestrator.install_screen_state)
                || !stage_installing::gallery_back_available(orchestrator)
            {
                return None;
            }
            crate::ui::orchestrator::page_router::reset_completed_install_runtime(orchestrator);
            Some(InstallRequest::Stage(InstallStage::Gallery))
        }
        StageInstallingOutcome::BackAfterCompletedInstall => {
            crate::ui::orchestrator::page_router::reset_completed_install_runtime(orchestrator);
            Some(InstallRequest::Stage(InstallStage::Gallery))
        }
        StageInstallingOutcome::Nav(dest) => Some(InstallRequest::Nav(dest)),
        StageInstallingOutcome::Stay => None,
    }
}

fn selected_entry(state: &InstallScreenState) -> Option<&FeedEntry> {
    let id = state.gallery.selected.as_deref()?;
    catalog::entries().iter().find(|entry| entry.id == id)
}

fn open_details_from_gallery_entry(
    entry: &FeedEntry,
    state: &mut InstallScreenState,
    step1: &crate::app::state::Step1State,
    notification_manager: &mut NotificationManager,
) -> Option<InstallRequest> {
    state.import_code.clone_from(&entry.code);
    run_preview_parse(state, step1);
    if let Some(err) = state.preview_parse_error.clone() {
        notification_manager.error(format!("Could not open \"{}\": {err}", entry.name));
        state.gallery.selected = None;
        return None;
    }
    state.review.origin = ReviewOrigin::Details;
    state.review.name.clone_from(&entry.name);
    state.review.modify = false;
    Some(InstallRequest::Stage(InstallStage::Details))
}

fn run_preview_parse(state: &mut InstallScreenState, step1: &crate::app::state::Step1State) {
    state.clear_preview();
    match preview_modlist_share_code(state.import_code.trim()) {
        Ok(preview) => {
            state.parsed_preview = Some(preview);
            state.preview_cached = true;
            refresh_source_compat_issue(state, step1);
        }
        Err(msg) => {
            state.preview_parse_error = Some(msg);
        }
    }
}

pub(crate) fn refresh_source_compat_issue(
    state: &mut InstallScreenState,
    step1: &crate::app::state::Step1State,
) {
    state.source_compat_issue = state
        .parsed_preview
        .as_ref()
        .and_then(|preview| crate::app::compat_dlc_source::preview_issue(step1, preview));
    state.source_residue_issue = state.parsed_preview.as_ref().and_then(|preview| {
        crate::app::compat_dlc_source::residue_issue(step1, &preview.game_install)
    });
    state.unresolved_sources_issue = state.parsed_preview.as_ref().and_then(|preview| {
        crate::app::compat_dlc_source::unresolved_sources_issue(&preview.unresolved_mods)
    });
    state.missing_source_issue = state.parsed_preview.as_ref().and_then(|preview| {
        crate::app::game_authority::missing_source_message(
            &crate::app::game_authority::missing_source_folders(step1, &preview.game_install),
        )
    });
    state.game_version_issue = state.parsed_preview.as_ref().and_then(|preview| {
        preview.game_version.as_deref().and_then(|tag| {
            crate::app::game_version::version_mismatch_message(step1, &preview.game_install, tag)
        })
    });
    state.answer_language_issue = state.parsed_preview.as_ref().and_then(|preview| {
        let locale = crate::app::scan::detect_preferred_game_locale(step1).locale;
        answer_language_issue(
            preview,
            &crate::app::language_names::preferred_language_name(&locale),
        )
    });
}

fn answer_language_issue(
    preview: &crate::app::modlist_share::ModlistSharePreview,
    language: &str,
) -> Option<AnswerLanguageIssue> {
    use crate::app::language_names::UNTAGGED_LANGUAGE;
    use crate::app::mod_downloads::{SourceTiers, normalize_mod_download_tp2};

    let model = crate::ui::install::inside_model::build(preview, &SourceTiers::default());
    let mut seen = std::collections::BTreeSet::new();
    let mut components = 0;
    let mut answers = 0;
    for section in &model.sections {
        for group in &section.mods {
            for row in &group.components {
                let sets = &row.answer_sets;
                if sets.is_empty() || sets.get(language).is_some() {
                    continue;
                }
                let key = (
                    section.game.clone(),
                    normalize_mod_download_tp2(&group.tp_file),
                    row.id.trim().to_string(),
                );
                if !seen.insert(key) {
                    continue;
                }
                let spec = sets
                    .get(UNTAGGED_LANGUAGE)
                    .or_else(|| sets.languages().next().and_then(|first| sets.get(first)))
                    .unwrap_or_default();
                components += 1;
                answers +=
                    crate::app::wlb_inputs::decode_answers(spec).map_or(1, |list| list.len());
            }
        }
    }
    (components > 0).then(|| AnswerLanguageIssue {
        language: language.to_string(),
        components,
        answers,
    })
}

#[cfg(test)]
mod tests {

    use super::*;
    use egui_kittest::Harness;

    struct AmbientRestore(Option<std::path::PathBuf>);

    impl Drop for AmbientRestore {
        fn drop(&mut self) {
            crate::app::mod_downloads::set_active_modlist_dir(self.0.take());
        }
    }

    fn painted_rect(
        shape: &egui::Shape,
        matches: impl Fn(&str, egui::Rect) -> bool + Copy,
    ) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(text) => {
                let rect = text.visual_bounding_rect();
                matches(text.galley.text(), rect).then_some(rect)
            }
            egui::Shape::Vec(shapes) => {
                shapes.iter().find_map(|shape| painted_rect(shape, matches))
            }
            _ => None,
        }
    }

    fn step5_label_rect(harness: &Harness<'_, OrchestratorApp>, label: &str) -> egui::Rect {
        step5_matching_label_rect(harness, label, |text, _| text == label)
    }

    fn step5_matching_label_rect(
        harness: &Harness<'_, OrchestratorApp>,
        label: &str,
        matches: impl Fn(&str, egui::Rect) -> bool + Copy,
    ) -> egui::Rect {
        let mut clipped_bounds = None;
        harness
            .output()
            .shapes
            .iter()
            .find_map(|clipped| {
                let rect = painted_rect(&clipped.shape, matches)?;
                clipped_bounds = Some((rect, clipped.clip_rect));
                clipped.clip_rect.contains_rect(rect).then_some(rect)
            })
            .unwrap_or_else(|| {
                panic!(
                    "Step 5 text {label:?} is missing or clipped; text and clip bounds: {clipped_bounds:?}"
                )
            })
    }

    fn click_step5(harness: &mut Harness<'_, OrchestratorApp>, label: &str) {
        let pos = step5_label_rect(harness, label).center();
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
        harness.run();
    }

    fn step5_harness(
        size: egui::Vec2,
        mut app: OrchestratorApp,
        render_page: impl Fn(&mut egui::Ui, &mut OrchestratorApp, &egui::Context) + 'static,
    ) -> Harness<'static, OrchestratorApp> {
        app.theme_palette = crate::ui::shared::redesign_tokens::ThemePalette::Dark;
        let mut fonts_ready = false;
        Harness::builder()
            .with_size(size)
            .with_max_steps(12)
            .build_ui_state(
                move |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts_ready {
                        crate::ui::shared::redesign_fonts::install_redesign_fonts(ctx);
                        ctx.set_visuals(crate::ui::shared::redesign_visuals::build_for(
                            app.theme_palette,
                        ));
                        root_ui.set_style(ctx.global_style());
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| render_page(ui, app, ctx));
                },
                app,
            )
    }

    fn save_step5_snapshot(harness: &mut Harness<'_, OrchestratorApp>, name: &str) {
        if let Some(directory) = std::env::var_os("BIO_TEST_SCREENSHOT_DIR") {
            let directory = std::path::PathBuf::from(directory);
            harness
                .render()
                .expect("render Step 5")
                .save(directory.join(name))
                .expect("save Step 5 snapshot");
        }
    }

    fn gallery_review_fixture() -> OrchestratorApp {
        let mut app = orch_for_install_test();
        let entry = catalog::entries()
            .iter()
            .find(|entry| entry.id == "eet-essentials")
            .expect("bundled Gallery entry");
        app.install_screen_state.gallery.selected = Some(entry.id.clone());
        assert_eq!(
            open_details_from_gallery_entry(
                entry,
                &mut app.install_screen_state,
                &app.wizard_state.step1,
                &mut app.notification_manager,
            ),
            Some(InstallRequest::Stage(InstallStage::Details)),
        );
        app.install_screen_state.destination = app
            .isolated_test_config_root
            .as_ref()
            .expect("fixture root")
            .join("install")
            .to_string_lossy()
            .into_owned();
        app.install_screen_state.stage = InstallStage::Details;
        app
    }

    fn gallery_step5_fixture() -> OrchestratorApp {
        let mut app = gallery_review_fixture();
        assert_eq!(begin_install(&mut app), InstallStage::Downloading);
        app.registry
            .entries
            .push(crate::registry::model::ModlistEntry {
                id: "GALLERYSTEP5".to_string(),
                name: app.install_screen_state.review.name.clone(),
                destination_folder: app.install_screen_state.destination.clone(),
                ..Default::default()
            });
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state.stage = InstallStage::InstallingStub;
        app.step5_terminal = Some(crate::app::terminal::EmbeddedTerminal::new().expect("terminal"));
        app
    }

    fn step5_response_field_rect(harness: &Harness<'_, OrchestratorApp>) -> egui::Rect {
        let label = step5_label_rect(harness, "Type response (e.g. Y, N, 1) and press Enter");
        let (frame, clip) = harness
            .output()
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(frame)
                    if frame.rect.height() < 40.0 && frame.rect.contains_rect(label) =>
                {
                    Some((frame.rect, clipped.clip_rect))
                }
                _ => None,
            })
            .expect("painted Step 5 response field frame");
        assert!(
            clip.contains_rect(frame),
            "Step 5 response field frame {frame:?} is clipped by {clip:?}"
        );
        frame
    }

    fn step5_console_frame(harness: &Harness<'_, OrchestratorApp>) -> (egui::Rect, egui::Rect) {
        let title = step5_label_rect(harness, "Console");
        harness
            .output()
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(frame)
                    if frame.rect.contains_rect(title) && title.min.y - frame.rect.min.y < 24.0 =>
                {
                    Some((frame.rect, clipped.clip_rect))
                }
                _ => None,
            })
            .expect("painted Step 5 console frame")
    }

    fn count_step5_labels(harness: &Harness<'_, OrchestratorApp>, label: &str) -> usize {
        harness
            .output()
            .shapes
            .iter()
            .filter(|clipped| painted_rect(&clipped.shape, |text, _| text == label).is_some())
            .count()
    }

    fn step5_painted_label_bounds(
        harness: &Harness<'_, OrchestratorApp>,
        label: &str,
    ) -> Option<(egui::Rect, egui::Rect)> {
        harness.output().shapes.iter().find_map(|clipped| {
            let rect = painted_rect(&clipped.shape, |text, _| text == label)?;
            Some((rect, clipped.clip_rect))
        })
    }

    fn assert_idle_step5_response_and_phase(
        harness: &mut Harness<'_, OrchestratorApp>,
        size: egui::Vec2,
    ) {
        let (console, body_clip) = step5_console_frame(harness);
        assert!(console.height() >= 220.0);
        let response_hint = "Type response (e.g. Y, N, 1) and press Enter";
        let response = step5_painted_label_bounds(harness, response_hint);
        let phase = step5_painted_label_bounds(harness, "Phase: Idle");
        let room = body_clip.max.y - console.max.y;
        if let Some((hint, _)) = response {
            assert!(hint.min.y > console.max.y && hint.min.y - console.max.y < 24.0);
        } else {
            assert!(
                room < 27.0,
                "missing response hint with {room} points below the console"
            );
        }
        assert!(count_step5_labels(harness, "Phase: Idle") <= 1);
        assert_eq!(count_step5_labels(harness, "Idle"), 0);
        eprintln!(
            "idle Step 5 at {size:?}: console {console:?}, body clip {body_clip:?}, hint and clip {response:?}, phase and clip {phase:?}"
        );

        harness.set_size(egui::vec2(size.x, size.y + 300.0));
        harness.run_steps(3);
        let (response, response_clip) = step5_painted_label_bounds(harness, response_hint)
            .expect("Step 5 response hint in the taller viewport");
        let (phase, phase_clip) = step5_painted_label_bounds(harness, "Phase: Idle")
            .expect("Step 5 idle phase in the taller viewport");
        assert!(response_clip.intersects(response));
        assert!(phase_clip.intersects(phase));
        assert!(phase.min.y > response.max.y);
        assert_eq!(count_step5_labels(harness, "Phase: Idle"), 1);
        assert_eq!(count_step5_labels(harness, "Idle"), 0);
        harness.set_size(size);
        harness.run_steps(3);
    }

    fn configure_workspace_step5(app: &mut OrchestratorApp) {
        use crate::ui::workspace::state_workspace::WorkspaceStep;

        app.workspace_view.current_step = WorkspaceStep::Step5;
        app.workspace_view.completed_steps.extend([
            WorkspaceStep::Step2,
            WorkspaceStep::Step3,
            WorkspaceStep::Step4,
        ]);
        app.step5_terminal = Some(crate::app::terminal::EmbeddedTerminal::new().expect("terminal"));
    }

    fn mark_step5_running(app: &mut OrchestratorApp) {
        let step5 = &mut app.wizard_state.step5;
        step5.run_counter = 1;
        step5.active_run_id = Some(1);
        step5.install_running = true;
        step5.has_run_once = true;
        step5.hide_top_frames_after_install = true;
        step5.last_status_text = "Running".to_string();
        step5.install_started_unix_secs =
            Some(crate::ui::step5::service_timefmt_step5::now_unix_secs());

        let terminal = app.step5_terminal.as_mut().expect("fixture terminal");
        terminal.append_marker("Run #1 started");
        terminal.append_marker("Installing a component from the WeiDU mod plan");
    }

    fn assert_running_step5_layout(
        harness: &Harness<'_, OrchestratorApp>,
        navigation: &str,
        status_detail: Option<&str>,
    ) {
        let heading = step5_label_rect(harness, "Step 5: Install, Logs, Diagnostics");
        let toolbar = step5_label_rect(harness, "Install in progress...");
        step5_label_rect(harness, "Cancel Install");
        step5_label_rect(harness, "Important Only");
        let console = step5_label_rect(harness, "Console");
        let (console_frame, body_clip) = step5_console_frame(harness);
        let reserved = body_clip.max.y - console_frame.max.y;
        let paint_tolerance = 4.0;
        assert!(
            (reserved - 56.0).abs() <= paint_tolerance,
            "painted console reserve was {reserved} with tolerance {paint_tolerance}"
        );
        let response = step5_response_field_rect(harness);
        let phase = step5_label_rect(harness, "Phase: Running");
        let runtime = step5_matching_label_rect(harness, "elapsed runtime", |text, _| {
            text.starts_with("| elapsed=")
        });
        assert!(phase.min.y < runtime.max.y && runtime.min.y < phase.max.y);
        let footer = step5_label_rect(harness, navigation);
        step5_label_rect(harness, "final step");
        let positions = [heading, toolbar, console, response, phase, footer];
        assert!(
            positions
                .windows(2)
                .all(|pair| pair[0].max.y < pair[1].min.y)
        );
        assert!(phase.min.y - response.max.y < 20.0);
        assert_eq!(count_step5_labels(harness, "Phase: Running"), 1);
        for label in ["Command", "Summary", "Running", "Idle"] {
            assert_eq!(
                count_step5_labels(harness, label),
                0,
                "running Step 5 still paints {label:?}"
            );
        }
        if let Some(detail) = status_detail {
            let status = step5_label_rect(harness, detail);
            assert!(status.min.y < phase.max.y && phase.min.y < status.max.y);
            assert!(phase.max.x < status.min.x && status.max.x < runtime.min.x);
            assert!(status.max.y < footer.min.y);
            assert_eq!(count_step5_labels(harness, detail), 1);
        }
    }

    fn assert_running_step5_statuses(
        harness: &mut Harness<'_, OrchestratorApp>,
        route: &str,
        navigation: &str,
        width: f32,
    ) {
        harness.run_steps(3);
        save_step5_snapshot(harness, &format!("{route}-running-step5-{width:.0}.png"));
        assert_running_step5_layout(harness, navigation, None);

        let detail = "Scripted @wlb-input sent: Y";
        harness.state_mut().wizard_state.step5.last_status_text = detail.to_string();
        harness.run_steps(2);
        save_step5_snapshot(
            harness,
            &format!("{route}-running-status-step5-{width:.0}.png"),
        );
        assert_running_step5_layout(harness, navigation, Some(detail));
    }

    #[test]
    fn bio_001_step5_render_running_gallery_and_create_keep_the_body_and_footer() {
        use crate::ui::workspace::state_workspace::WorkspaceStep;

        for size in [egui::vec2(1280.0, 820.0), egui::vec2(1024.0, 700.0)] {
            let mut gallery = gallery_step5_fixture();
            gallery.install_screen_state.set_auto_start_fired(true);
            mark_step5_running(&mut gallery);
            let mut gallery = step5_harness(size, gallery, render);
            assert_running_step5_statuses(&mut gallery, "gallery", "Back to gallery", size.x);
            click_step5(&mut gallery, "Back to gallery");
            assert_eq!(
                gallery.state().install_screen_state.stage,
                InstallStage::InstallingStub
            );

            let mut create = orch_for_install_test();
            create.workspace_view.modlist_id = "WORKSPACESTEP5".to_string();
            create.workspace_view.modlist_name = "Example modlist".to_string();
            configure_workspace_step5(&mut create);
            mark_step5_running(&mut create);
            let mut create = step5_harness(size, create, |ui, app, ctx| {
                crate::ui::workspace::workspace_view::render(ui, app, "WORKSPACESTEP5", ctx);
            });
            assert_running_step5_statuses(&mut create, "create", "Previous", size.x);
            click_step5(&mut create, "Previous");
            assert_eq!(
                create.state().workspace_view.current_step,
                WorkspaceStep::Step5
            );
        }
    }

    fn create_step5_navigation_harness() -> Harness<'static, OrchestratorApp> {
        let mut app = orch_for_install_test();
        app.workspace_view.modlist_id = "WORKSPACESTEP5".to_string();
        app.workspace_view.modlist_name = "Example modlist".to_string();
        app.workspace_view.loaded_workspace_id = Some(app.workspace_view.modlist_id.clone());
        configure_workspace_step5(&mut app);
        step5_harness(egui::vec2(1280.0, 820.0), app, |ui, app, ctx| {
            crate::ui::workspace::workspace_view::render(ui, app, "WORKSPACESTEP5", ctx);
        })
    }

    fn assert_create_previous_is_disabled(harness: &mut Harness<'_, OrchestratorApp>) {
        use crate::ui::workspace::state_workspace::WorkspaceStep;

        harness.run_steps(2);
        click_step5(harness, "Previous");
        assert_eq!(
            harness.state().workspace_view.current_step,
            WorkspaceStep::Step5
        );
    }

    #[test]
    fn bio_007_create_previous_reopens_after_force_cancel_exit() {
        use crate::app::step5::install_flow::{
            confirm_cancel_request, parser_sharing_pending_for_test,
        };
        use crate::ui::workspace::state_workspace::WorkspaceStep;

        for exit_code in [1, 0] {
            let mut harness = create_step5_navigation_harness();
            harness
                .state_mut()
                .wizard_state
                .step5
                .start_install_requested = true;
            assert_create_previous_is_disabled(&mut harness);

            let app = harness.state_mut();
            app.wizard_state.step5.start_install_requested = false;
            app.wizard_state.step5.prep_running = true;
            assert_create_previous_is_disabled(&mut harness);

            let app = harness.state_mut();
            app.wizard_state.step5.prep_running = false;
            app.step5_pending_start = Some(parser_sharing_pending_for_test(&app.wizard_state));
            assert_create_previous_is_disabled(&mut harness);

            let app = harness.state_mut();
            app.step5_pending_start = None;
            app.workspace_step5.install_clicked = true;
            mark_step5_running(app);
            assert_create_previous_is_disabled(&mut harness);

            let app = harness.state_mut();
            app.wizard_state.step5.cancel_force_checked = true;
            confirm_cancel_request(&mut app.wizard_state, app.step5_terminal.as_mut());
            assert!(app.wizard_state.step5.cancel_requested);
            assert_create_previous_is_disabled(&mut harness);

            let app = harness.state_mut();
            let terminal = app.step5_terminal.as_mut().expect("fixture terminal");
            crate::app::step5_runtime_status::process_exit_event(&mut app.wizard_state, terminal);
            let step5 = &mut app.wizard_state.step5;
            assert_eq!(step5.last_exit_code, Some(1));
            assert!(!step5.install_running);
            assert!(!step5.cancel_requested);
            assert_eq!(step5.last_cancel_mode, "force");
            step5.last_exit_code = Some(exit_code);
            assert!(app.workspace_step5.install_clicked);
            harness.run_steps(2);
            click_step5(&mut harness, "Previous");
            assert_eq!(
                harness.state().workspace_view.current_step,
                WorkspaceStep::Step4
            );
        }
    }

    #[test]
    fn bio_007_create_previous_keeps_non_cancelled_completion_locked() {
        let mut harness = create_step5_navigation_harness();
        let app = harness.state_mut();
        app.workspace_step5.install_clicked = true;
        app.wizard_state.step5.has_run_once = true;
        for exit_code in [0, 1] {
            let step5 = &mut harness.state_mut().wizard_state.step5;
            step5.last_exit_code = Some(exit_code);
            step5.last_install_failed = exit_code != 0;
            assert_eq!(step5.last_cancel_mode, "none");
            assert_create_previous_is_disabled(&mut harness);
        }
    }

    #[test]
    fn bio_001_step5_render_gallery_controls_and_auto_start() {
        for size in [egui::vec2(1280.0, 820.0), egui::vec2(1024.0, 700.0)] {
            let mut harness = step5_harness(size, gallery_step5_fixture(), render);
            harness.run_steps(3);
            assert!(harness.state().wizard_state.step5.start_install_requested);
            assert!(harness.state().install_screen_state.auto_start_fired());
            save_step5_snapshot(&mut harness, &format!("gallery-step5-{:.0}.png", size.x));

            let labels = ["Gallery", "Review", "Download & Extract", "Install"];
            let positions = labels.map(|label| step5_label_rect(&harness, label).center().x);
            assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
            for label in [
                "Step 5: Install, Logs, Diagnostics",
                "Important Only",
                "Console",
                "final step",
            ] {
                step5_label_rect(&harness, label);
            }
            assert_idle_step5_response_and_phase(&mut harness, size);
            click_step5(&mut harness, "Share this modlist");
            assert!(!harness.state().workspace_step5.share_dialog_open);
            click_step5(&mut harness, "Back to gallery");
            assert_eq!(
                harness.state().install_screen_state.stage,
                InstallStage::InstallingStub
            );

            harness
                .state_mut()
                .wizard_state
                .step5
                .start_install_requested = false;
            harness.state_mut().wizard_state.step5.cancel_pending = true;
            harness.run_steps(2);
            assert!(!harness.state().wizard_state.step5.start_install_requested);
            click_step5(&mut harness, "Back to gallery");
            assert_eq!(
                harness.state().install_screen_state.stage,
                InstallStage::InstallingStub
            );

            let step5 = &mut harness.state_mut().wizard_state.step5;
            step5.cancel_pending = false;
            step5.last_exit_code = Some(0);
            harness.run_steps(2);
            click_step5(&mut harness, "Share this modlist");
            assert!(!harness.state().workspace_step5.share_dialog_open);
            click_step5(&mut harness, "Back to gallery");
            assert_eq!(
                harness.state().install_screen_state.stage,
                InstallStage::Gallery
            );
            assert!(
                harness
                    .state()
                    .install_screen_state
                    .gallery
                    .selected
                    .is_none()
            );
            assert!(!harness.state().install_screen_state.preview_cached);
        }
    }

    #[test]
    fn bio_001_step5_render_workspace_keeps_share_and_previous() {
        use crate::ui::workspace::state_workspace::ForkMeta;

        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient = AmbientRestore(crate::app::mod_downloads::active_modlist_dir());
        for (size, fork) in [
            (egui::vec2(1280.0, 820.0), false),
            (egui::vec2(1024.0, 700.0), true),
        ] {
            let mut app = if fork {
                let mut app = gallery_review_fixture();
                app.install_screen_state.review.modify = true;
                let parent_name = app.install_screen_state.review.name.clone();
                app.install_screen_state.review.name = "Edited Gallery example".to_string();
                assert_eq!(begin_import(&mut app), Some(InstallStage::Downloading));
                let id = app
                    .active_install_modlist_id
                    .clone()
                    .expect("registered fork");
                fork_route::extract_complete_route_to_workspace(&mut app, id.clone());
                assert_eq!(
                    app.nav,
                    NavDestination::Workspace {
                        modlist_id: Some(id.clone())
                    }
                );
                app.workspace_view.modlist_id = id;
                app.workspace_view.modlist_name = "Edited Gallery example".to_string();
                app.workspace_view.fork_meta = Some(ForkMeta {
                    parent_name,
                    ..Default::default()
                });
                app
            } else {
                let mut app = orch_for_install_test();
                app.workspace_view.modlist_id = "WORKSPACESTEP5".to_string();
                app.workspace_view.modlist_name = "Example modlist".to_string();
                app
            };
            configure_workspace_step5(&mut app);
            let id = app.workspace_view.modlist_id.clone();
            let mut harness = step5_harness(size, app, move |ui, app, ctx| {
                crate::ui::workspace::workspace_view::render(ui, app, &id, ctx);
            });
            harness.run_steps(3);
            save_step5_snapshot(&mut harness, &format!("workspace-step5-{:.0}.png", size.x));
            for label in [
                "Scan and Select",
                "Reorder and Resolve",
                "Review",
                "Install",
                "Step 5: Install, Logs, Diagnostics",
                "Important Only",
                "Console",
                "Previous",
                "final step",
            ] {
                step5_label_rect(&harness, label);
            }
            assert_idle_step5_response_and_phase(&mut harness, size);
            harness.state_mut().wizard_state.step5.last_exit_code = Some(0);
            harness.run_steps(2);
            click_step5(&mut harness, "Share this modlist");
            assert!(harness.state().workspace_step5.share_dialog_open);
        }
    }

    #[test]
    fn working_folders_begin_install_refuses_before_reinstall_persistence() {
        use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for prospective in [false, true] {
            let root = CallerRoot::new("begin-reinstall");
            let mut app = root.app();
            let destination = root.root.join("destination");
            let destination_text = destination.to_string_lossy().into_owned();
            let code = crate::app::modlist_share::encode_share_payload_text(
                &serde_json::json!({"format_version": 1, "game_install": "BGEE",
                    "install_mode": "start_from_scratch", "weidu_logs": {
                        "bgee": "~MOD/MOD.TP2~ #0 #0 // A component"
                    }, "name": "List"})
                .to_string(),
            )
            .unwrap();
            app.install_screen_state.parsed_preview =
                Some(preview_modlist_share_code(&code).unwrap());
            app.install_screen_state.import_code = code;
            app.install_screen_state.destination = destination_text.clone();
            app.registry
                .entries
                .push(crate::registry::model::ModlistEntry {
                    id: "REINSTALL001".to_string(),
                    name: "List".to_string(),
                    destination_folder: destination_text,
                    state: crate::registry::model::ModlistState::Installed,
                    ..Default::default()
                });
            app.registry_store.save(&app.registry).unwrap();
            app.pending_reinstall_id = Some("REINSTALL001".to_string());
            if prospective {
                app.wizard_state.step1.mods_backup_folder = destination
                    .join("mods/backup")
                    .to_string_lossy()
                    .into_owned();
            } else {
                app.wizard_state.step1.mods_archive_folder =
                    app.wizard_state.step1.global_mods_folder.clone();
            }
            let before = root.snapshot();

            assert_eq!(begin_install(&mut app), InstallStage::Details);

            assert!(app.install_screen_state.pipeline_arm_error.is_some());
            assert_eq!(app.pending_reinstall_id.as_deref(), Some("REINSTALL001"));
            assert_eq!(
                app.registry.find("REINSTALL001").unwrap().state,
                crate::registry::model::ModlistState::Installed
            );
            assert!(app.active_install_modlist_id.is_none());
            assert!(!app.install_screen_state.pipeline_flags.armed());
            assert_eq!(root.snapshot(), before);
        }
    }

    fn working_install_code(game: &str, version: Option<&str>, log: &str) -> String {
        let logs = if game == "BG2EE" {
            serde_json::json!({"bg2ee": log})
        } else {
            serde_json::json!({"bgee": log})
        };
        crate::app::modlist_share::encode_share_payload_text(
            &serde_json::json!({
                "format_version": 1, "game_install": game, "game_version": version,
                "install_mode": "custom", "weidu_logs": logs
            })
            .to_string(),
        )
        .unwrap()
    }

    fn orch_for_install_test() -> OrchestratorApp {
        OrchestratorApp::new_isolated_for_test("pageinstalltest")
    }

    fn answers_preview(
        payload: &serde_json::Value,
    ) -> crate::app::modlist_share::ModlistSharePreview {
        let code = crate::app::modlist_share::encode_share_payload_text(&payload.to_string())
            .expect("encode");
        preview_modlist_share_code(&code).expect("preview")
    }

    fn issue_for(
        payload: &serde_json::Value,
        language: &str,
    ) -> Option<crate::ui::install::state_install::AnswerLanguageIssue> {
        let mut app = orch_for_install_test();
        app.wizard_state.step1.language = language.to_string();
        app.install_screen_state.parsed_preview = Some(answers_preview(payload));
        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        app.install_screen_state.answer_language_issue.clone()
    }

    #[test]
    fn answer_language_issue_counts_components_and_answers() {
        let payload = serde_json::json!({
            "format_version": 1,
            "game_install": "EET",
            "install_mode": "start_from_scratch",
            "weidu_logs": {
                "bgee": "~A\\A.TP2~ #0 #5 // A five: v1\n~A\\A.TP2~ #0 #6 // A six: v1 // @wlb-inputs: y\n~A\\A.TP2~ #0 #7 // A seven: v1\n~A\\A.TP2~ #0 #8 // A eight: v1 // @wlb-inputs: t\n~A\\A.TP2~ #0 #9 // A nine: v1\n~A\\A.TP2~ #0 #5 // A five: v1",
                "bg2ee": "~B\\B.TP2~ #0 #1 // B one: v1 // @wlb-inputs: bio-json-v2:x"
            },
            "answers": {
                "bgee": {
                    "components": [
                        { "tp2": "a", "id": 5, "sets": { "english": "y,1,2" } },
                        { "tp2": "a", "id": 7, "sets": { "german": "j,1" } },
                        { "tp2": "a", "id": 8, "sets": { "english": "y", "polish": "t" } }
                    ]
                }
            }
        });

        assert_eq!(
            issue_for(&payload, "pl_PL"),
            Some(crate::ui::install::state_install::AnswerLanguageIssue {
                language: "polish".to_string(),
                components: 4,
                answers: 7,
            })
        );
    }

    #[test]
    fn no_issue_when_every_answered_component_has_the_language() {
        let payload = serde_json::json!({
            "format_version": 1,
            "game_install": "BGEE",
            "install_mode": "start_from_scratch",
            "weidu_logs": {
                "bgee": "~A\\A.TP2~ #0 #5 // A five: v1 // @wlb-inputs: t\n~A\\A.TP2~ #0 #6 // A six: v1"
            },
            "answers": {
                "bgee": {
                    "languages": { "a": "polish" },
                    "components": [
                        { "tp2": "a", "id": 5, "sets": { "english": "y", "polish": "t" } }
                    ]
                }
            }
        });

        assert_eq!(issue_for(&payload, "pl_PL"), None);
    }

    #[test]
    fn untagged_marker_counts_as_english() {
        let payload = serde_json::json!({
            "format_version": 1,
            "game_install": "BGEE",
            "install_mode": "start_from_scratch",
            "weidu_logs": {
                "bgee": "~A\\A.TP2~ #0 #5 // A five: v1 // @wlb-inputs: y,2"
            }
        });

        assert_eq!(issue_for(&payload, "en_US"), None);
        assert_eq!(
            issue_for(&payload, "pl_PL"),
            Some(crate::ui::install::state_install::AnswerLanguageIssue {
                language: "polish".to_string(),
                components: 1,
                answers: 2,
            })
        );
    }

    #[test]
    fn begin_install_writes_the_typed_name_into_the_preview_and_code() {
        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");

        let mut app = orch_for_install_test();
        app.install_screen_state.import_code = code;
        app.install_screen_state.parsed_preview = Some(preview);
        app.install_screen_state.review.name = "My Renamed List".to_string();
        app.install_screen_state.destination = "D:\\eet install".to_string();

        begin_install(&mut app);

        assert_eq!(
            app.install_screen_state
                .parsed_preview
                .as_ref()
                .and_then(|p| p.name.as_deref()),
            Some("My Renamed List")
        );
        let reparsed = preview_modlist_share_code(&app.install_screen_state.import_code)
            .expect("renamed code still parses");
        assert_eq!(reparsed.name.as_deref(), Some("My Renamed List"));
    }

    #[test]
    fn preview_issue_is_stored_when_the_preview_is_parsed() {
        use crate::app::compat_dlc_source::refresh_source_check;
        use crate::app::modlist_share::ModlistSharePreview;
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);
        let source = std::env::temp_dir().join(format!(
            "bio-page-install-source-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&source).expect("create source fixture");
        std::fs::write(source.join("sod-dlc.zip"), b"synthetic archive fixture")
            .expect("write synthetic archive");

        let mut app = orch_for_install_test();
        app.wizard_state.step1.bgee_game_folder = source.to_string_lossy().into_owned();
        app.wizard_state.step1.game_install = "BGEE".to_string();
        assert!(refresh_source_check(&mut app.wizard_state.step1));
        app.install_screen_state.parsed_preview = Some(ModlistSharePreview {
            parser_choice_phrases: Vec::new(),
            parser_recognition_rules: std::collections::BTreeMap::new(),
            bio_version: String::new(),
            game_install: "BGEE".to_string(),
            game_version: None,
            install_mode: "custom".to_string(),
            bgee_entries: 0,
            bg2ee_entries: 0,
            has_source_overrides: false,
            has_installed_refs: false,
            bgee_log_text: "~CDTWEAKS/SETUP-CDTWEAKS.TP2~ #0 #2010 // x: v1".to_string(),
            bg2ee_log_text: String::new(),
            source_overrides_text: String::new(),
            installed_refs_text: String::new(),
            mod_config_count: 0,
            mod_configs_text: String::new(),
            allow_auto_install: true,
            name: None,
            author: None,
            description: None,
            forked_from: Vec::new(),
            unresolved_mods: Vec::new(),
            answers: crate::app::share_answers::ShareAnswers::default(),
        });

        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        let notice = app
            .install_screen_state
            .source_compat_issue
            .as_ref()
            .expect("notice");
        assert_eq!(
            notice.severity,
            crate::app::compat_dlc_source::SourceNoticeSeverity::Warning
        );
        assert_eq!(
            notice.text,
            "Your BGEE source contains DLC that needs merging. This modlist includes CDTweaks, which requires DLC Merger for this source."
        );

        std::fs::remove_file(source.join("sod-dlc.zip")).expect("remove synthetic archive");
        app.wizard_state.step1.bgee_game_folder.clear();
        assert!(refresh_source_check(&mut app.wizard_state.step1));

        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        assert!(app.install_screen_state.source_compat_issue.is_none());

        std::fs::remove_dir_all(&source).expect("clean up source fixture");
    }

    #[test]
    fn refresh_source_compat_issue_fills_the_unresolved_sources_slot_from_the_preview() {
        use crate::app::modlist_share::ModlistSharePreview;

        let mut app = orch_for_install_test();
        app.install_screen_state.parsed_preview = Some(ModlistSharePreview {
            parser_choice_phrases: Vec::new(),
            parser_recognition_rules: std::collections::BTreeMap::new(),
            bio_version: String::new(),
            game_install: "BGEE".to_string(),
            game_version: None,
            install_mode: "custom".to_string(),
            bgee_entries: 0,
            bg2ee_entries: 0,
            has_source_overrides: false,
            has_installed_refs: false,
            bgee_log_text: String::new(),
            bg2ee_log_text: String::new(),
            source_overrides_text: String::new(),
            installed_refs_text: String::new(),
            mod_config_count: 0,
            mod_configs_text: String::new(),
            allow_auto_install: true,
            name: None,
            author: None,
            description: None,
            forked_from: Vec::new(),
            unresolved_mods: vec!["Alpha".to_string(), "Beta".to_string()],
            answers: crate::app::share_answers::ShareAnswers::default(),
        });

        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        let notice = app
            .install_screen_state
            .unresolved_sources_issue
            .as_ref()
            .expect("unresolved sources notice");
        assert_eq!(
            notice.text,
            "2 mods have no download source: Alpha, Beta. BIO will not be able to download them."
        );

        if let Some(preview) = app.install_screen_state.parsed_preview.as_mut() {
            preview.unresolved_mods.clear();
        }
        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        assert!(app.install_screen_state.unresolved_sources_issue.is_none());
    }

    #[test]
    fn refresh_fills_the_missing_source_slot_for_an_iwdee_preview() {
        use crate::app::modlist_share::ModlistSharePreview;

        fn preview(game_install: &str) -> ModlistSharePreview {
            ModlistSharePreview {
                parser_choice_phrases: Vec::new(),
                parser_recognition_rules: std::collections::BTreeMap::new(),
                bio_version: String::new(),
                game_install: game_install.to_string(),
                game_version: None,
                install_mode: "custom".to_string(),
                bgee_entries: 0,
                bg2ee_entries: 0,
                has_source_overrides: false,
                has_installed_refs: false,
                bgee_log_text: String::new(),
                bg2ee_log_text: String::new(),
                source_overrides_text: String::new(),
                installed_refs_text: String::new(),
                mod_config_count: 0,
                mod_configs_text: String::new(),
                allow_auto_install: true,
                name: None,
                author: None,
                description: None,
                forked_from: Vec::new(),
                unresolved_mods: Vec::new(),
                answers: crate::app::share_answers::ShareAnswers::default(),
            }
        }

        let mut app = orch_for_install_test();
        app.wizard_state.step1.iwdee_game_folder.clear();
        app.install_screen_state.parsed_preview = Some(preview("IWDEE"));

        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        assert_eq!(
            app.install_screen_state.missing_source_issue,
            Some(
                "The IWDEE game folder is not set. Set it in Settings \u{2192} Paths.".to_string()
            )
        );

        app.wizard_state.step1.iwdee_game_folder = "D:\\games\\iwdee".to_string();
        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        assert!(app.install_screen_state.missing_source_issue.is_none());

        app.wizard_state.step1.bgee_game_folder = "D:\\games\\bgee".to_string();
        app.install_screen_state.parsed_preview = Some(preview("BGEE"));
        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        assert!(app.install_screen_state.missing_source_issue.is_none());
    }

    struct GameVersionFixture {
        path: std::path::PathBuf,
    }

    impl GameVersionFixture {
        fn new(name: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "bio_page_install_gameversion_{name}_{}_{id}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).expect("create game version fixture");
            Self { path }
        }

        fn write_key(&self, bytes: &[u8]) {
            std::fs::write(self.path.join("chitin.key"), bytes).expect("write chitin.key");
        }
    }

    impl Drop for GameVersionFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn versioned_preview(
        game_install: &str,
        game_version: Option<&str>,
    ) -> crate::app::modlist_share::ModlistSharePreview {
        crate::app::modlist_share::ModlistSharePreview {
            parser_choice_phrases: Vec::new(),
            parser_recognition_rules: std::collections::BTreeMap::new(),
            bio_version: String::new(),
            game_install: game_install.to_string(),
            game_version: game_version.map(str::to_string),
            install_mode: "custom".to_string(),
            bgee_entries: 0,
            bg2ee_entries: 0,
            has_source_overrides: false,
            has_installed_refs: false,
            bgee_log_text: String::new(),
            bg2ee_log_text: String::new(),
            source_overrides_text: String::new(),
            installed_refs_text: String::new(),
            mod_config_count: 0,
            mod_configs_text: String::new(),
            allow_auto_install: true,
            name: None,
            author: None,
            description: None,
            forked_from: Vec::new(),
            unresolved_mods: Vec::new(),
            answers: crate::app::share_answers::ShareAnswers::default(),
        }
    }

    #[test]
    fn untagged_list_has_no_version_issue() {
        let fixture = GameVersionFixture::new("untagged");
        fixture.write_key(b"data/PATCH26.BIF\0data/PATCH27.bif");

        let mut app = orch_for_install_test();
        app.wizard_state.step1.bg2ee_game_folder = fixture.path.to_string_lossy().into_owned();
        app.install_screen_state.parsed_preview = Some(versioned_preview("BG2EE", None));

        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        assert!(app.install_screen_state.game_version_issue.is_none());
    }

    #[test]
    fn tagged_list_on_the_wrong_version_gets_an_issue() {
        let fixture = GameVersionFixture::new("wrong_version");
        fixture.write_key(b"data/PATCH26.BIF\0data/PATCH27.bif");

        let mut app = orch_for_install_test();
        app.wizard_state.step1.bg2ee_game_folder = fixture.path.to_string_lossy().into_owned();
        app.install_screen_state.parsed_preview = Some(versioned_preview("BG2EE", Some("2.6")));

        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        assert_eq!(
            app.install_screen_state.game_version_issue,
            Some(
                "This modlist needs game version 2.6. The BG2EE game folder is version 2.7. Point Settings \u{2192} Paths at a game folder on version 2.6."
                    .to_string()
            )
        );
    }

    #[test]
    fn tagged_list_on_the_matching_folder_has_no_issue() {
        let fixture = GameVersionFixture::new("matching_version");
        fixture.write_key(b"data/PATCH26.BIF");

        let mut app = orch_for_install_test();
        app.wizard_state.step1.bg2ee_game_folder = fixture.path.to_string_lossy().into_owned();
        app.install_screen_state.parsed_preview = Some(versioned_preview("BG2EE", Some("2.6")));

        refresh_source_compat_issue(&mut app.install_screen_state, &app.wizard_state.step1);
        assert!(app.install_screen_state.game_version_issue.is_none());
    }

    #[test]
    fn begin_install_rechecks_the_game_version() {
        use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = CallerRoot::new("begin_install_rechecks_the_game_version");
        let game = root.root.join("game");
        std::fs::create_dir(&game).unwrap();
        std::fs::write(game.join("chitin.key"), b"data/PATCH27.bif").unwrap();
        let mut app = root.app();
        app.wizard_state.step1.bg2ee_game_folder = game.to_string_lossy().into_owned();
        app.install_screen_state.import_code =
            working_install_code("BG2EE", Some("2.6"), "~MOD/MOD.TP2~ #0 #0 // A component");
        app.install_screen_state.parsed_preview = Some(versioned_preview("BG2EE", Some("2.6")));
        app.install_screen_state.destination =
            root.root.join("destination").to_string_lossy().into_owned();

        let stage = begin_install(&mut app);

        assert_eq!(stage, InstallStage::Details);
        assert!(app.install_screen_state.game_version_issue.is_some());
        assert_eq!(
            app.install_screen_state.drawer.open,
            Some(DrawerKind::Install)
        );
    }

    #[test]
    fn begin_install_proceeds_on_the_matching_version() {
        use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = CallerRoot::new("begin_install_proceeds_on_the_matching_version");
        let game = root.root.join("game");
        std::fs::create_dir(&game).unwrap();
        std::fs::write(game.join("chitin.key"), b"data/PATCH26.BIF").unwrap();
        let mut app = root.app();
        app.wizard_state.step1.bg2ee_game_folder = game.to_string_lossy().into_owned();
        app.install_screen_state.import_code =
            working_install_code("BG2EE", Some("2.6"), "~MOD/MOD.TP2~ #0 #0 // A component");
        app.install_screen_state.parsed_preview = Some(versioned_preview("BG2EE", Some("2.6")));
        app.install_screen_state.destination =
            root.root.join("destination").to_string_lossy().into_owned();

        let stage = begin_install(&mut app);

        assert_eq!(stage, InstallStage::Downloading);
    }

    #[test]
    fn begin_import_rechecks_the_game_version() {
        let fixture = GameVersionFixture::new("begin_import_stale");
        fixture.write_key(b"data/PATCH27.bif");

        let mut app = orch_for_install_test();
        app.wizard_state.step1.bg2ee_game_folder = fixture.path.to_string_lossy().into_owned();
        app.install_screen_state.parsed_preview = Some(versioned_preview("BG2EE", Some("2.6")));

        let outcome = begin_import(&mut app);

        assert!(outcome.is_none());
        assert!(app.install_screen_state.game_version_issue.is_some());
        assert_eq!(
            app.install_screen_state.drawer.open,
            Some(DrawerKind::Install)
        );
    }

    #[test]
    fn begin_install_keeps_the_packed_name_when_the_typed_name_is_blank() {
        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");
        let original_name = preview.name.clone();

        let mut app = orch_for_install_test();
        app.install_screen_state.import_code = code.clone();
        app.install_screen_state.parsed_preview = Some(preview);
        app.install_screen_state.review.name = "   ".to_string();
        app.install_screen_state.destination = "D:\\eet install".to_string();

        begin_install(&mut app);

        assert_eq!(app.install_screen_state.import_code, code.trim());
        assert_eq!(
            app.install_screen_state
                .parsed_preview
                .as_ref()
                .and_then(|p| p.name.clone()),
            original_name
        );
    }

    #[test]
    fn open_workspace_without_id_resets_to_gallery() {
        use egui_toast::ToastKind;

        let mut app = orch_for_install_test();
        app.install_screen_state.stage = InstallStage::Downloading;
        app.active_install_modlist_id = None;

        let request = open_workspace_or_reset_to_gallery(&mut app);

        assert_eq!(request, Some(InstallRequest::Stage(InstallStage::Gallery)));
        assert_eq!(app.install_screen_state.stage, InstallStage::Gallery);
        let history = app.notification_manager.history();
        assert_eq!(history.len(), 1);
        let record = history.back().unwrap();
        assert_eq!(record.kind, ToastKind::Error);
        assert_eq!(
            record.text,
            "The install lost track of its modlist; start it again from the gallery."
        );
    }

    #[test]
    fn begin_import_without_a_name_forks() {
        use egui_toast::ToastKind;

        struct DestRoot(std::path::PathBuf);

        impl Drop for DestRoot {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient = AmbientRestore(crate::app::mod_downloads::active_modlist_dir());
        let dest_root = DestRoot(std::env::temp_dir().join(format!(
            "bio_pageinstalltest_noname_dest_{}",
            std::process::id()
        )));

        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");

        let mut app = orch_for_install_test();
        app.install_screen_state.import_code = code;
        app.install_screen_state.parsed_preview = Some(preview);
        app.install_screen_state.review.name = "Gate Test".to_string();
        app.install_screen_state.destination = dest_root.0.to_string_lossy().into_owned();
        app.install_screen_state.stage = InstallStage::Details;
        app.redesign_settings.user_name.clear();

        let stage = begin_import(&mut app);

        assert_eq!(stage, Some(InstallStage::Downloading));
        assert_eq!(app.registry.entries.len(), 1);
        let forked = &app.registry.entries[0];
        assert_eq!(forked.name, "Gate Test");
        assert_eq!(forked.author, None);
        assert_eq!(
            app.active_install_modlist_id.as_deref(),
            Some(forked.id.as_str())
        );
        assert!(
            app.notification_manager
                .history()
                .iter()
                .all(|record| record.kind != ToastKind::Error)
        );
    }

    #[test]
    fn console_back_after_a_finished_install_resets_the_screen_to_the_gallery() {
        use crate::ui::orchestrator::orchestrator_app::PostInstallResetGate;

        let mut app = orch_for_install_test();
        app.install_screen_state.review.name = "Old".to_string();
        app.install_screen_state.destination = "C:\\old".to_string();
        app.install_screen_state.import_code = "x".to_string();
        app.install_screen_state.preview_cached = true;
        app.install_screen_state.stage = InstallStage::InstallingStub;
        app.post_install_reset_gate = PostInstallResetGate::Pending;

        let request =
            console_back_request(&mut app, StageInstallingOutcome::BackAfterCompletedInstall);

        assert_eq!(request, Some(InstallRequest::Stage(InstallStage::Gallery)));
        assert_eq!(app.install_screen_state.review.name.len(), 0);
        assert_eq!(app.install_screen_state.destination.len(), 0);
        assert_eq!(app.install_screen_state.import_code.len(), 0);
        assert!(!app.install_screen_state.preview_cached);
        assert!(!app.post_install_reset_gate.is_pending());
    }

    #[test]
    fn console_back_during_a_running_file_install_keeps_the_details_drawer_route() {
        use crate::ui::orchestrator::orchestrator_app::PostInstallResetGate;
        use crate::ui::orchestrator::page_router;

        let mut app = orch_for_install_test();
        app.install_screen_state.review.origin = ReviewOrigin::File;
        app.install_screen_state.review.name = "Old".to_string();
        app.install_screen_state.destination = "C:\\old".to_string();
        app.install_screen_state.import_code = "x".to_string();
        app.install_screen_state.preview_cached = true;
        app.install_screen_state.stage = InstallStage::InstallingStub;
        app.post_install_reset_gate = PostInstallResetGate::Pending;
        app.wizard_state.step5.install_running = true;

        assert!(!page_router::completed_install_reset_due(&app));

        let request = console_back_request(
            &mut app,
            StageInstallingOutcome::Back(InstallStage::Details),
        );

        assert_eq!(request, Some(InstallRequest::Stage(InstallStage::Details)));
        assert_eq!(app.install_screen_state.review.name, "Old");
        assert_eq!(app.install_screen_state.destination, "C:\\old");
        assert_eq!(
            app.install_screen_state.drawer.open,
            Some(DrawerKind::Install)
        );
    }

    #[test]
    fn opening_details_generates_the_code_and_arms_the_review_state() {
        let entry = catalog::entries()
            .iter()
            .find(|e| e.id == "eet-essentials")
            .expect("EET Essentials is in the catalog");
        let mut state = InstallScreenState::default();
        let mut notification_manager = NotificationManager::new();

        let step1 = crate::app::state::Step1State::default();
        let request =
            open_details_from_gallery_entry(entry, &mut state, &step1, &mut notification_manager);

        assert!(matches!(
            request,
            Some(InstallRequest::Stage(InstallStage::Details))
        ));
        assert_eq!(state.review.origin, ReviewOrigin::Details);
        assert_eq!(state.review.name, "EET Essentials");
        assert!(!state.review.modify);
        assert!(state.preview_cached);
        assert!(state.parsed_preview.is_some());
        assert_ne!(state.import_code.len(), 0);
    }

    #[test]
    fn a_gallery_entry_generates_its_code_once_per_transition() {
        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let mut state = InstallScreenState::default();
        let step1 = crate::app::state::Step1State::default();
        let mut notification_manager = NotificationManager::new();
        open_details_from_gallery_entry(entry, &mut state, &step1, &mut notification_manager);
        let first = state.import_code.clone();
        open_details_from_gallery_entry(entry, &mut state, &step1, &mut notification_manager);
        assert_eq!(
            first, state.import_code,
            "regenerating the same entry must be deterministic"
        );
    }

    #[test]
    fn details_back_clears_the_preview_and_the_selection() {
        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");

        let mut state = InstallScreenState {
            import_code: code,
            parsed_preview: Some(preview),
            ..Default::default()
        };
        state.gallery.selected = Some(entry.id.clone());
        let mut pending_reinstall_id = None;

        let request = details_back(&mut state, &mut pending_reinstall_id);

        assert_eq!(request, InstallRequest::Stage(InstallStage::Gallery));
        assert!(state.parsed_preview.is_none());
        assert!(state.gallery.selected.is_none());
        assert_eq!(state.import_code.len(), 0);
    }

    #[test]
    fn details_back_from_a_pasted_code_keeps_the_code_and_returns_to_paste() {
        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");

        let mut state = InstallScreenState {
            import_code: code.clone(),
            parsed_preview: Some(preview),
            ..Default::default()
        };
        state.review.origin = ReviewOrigin::Paste;
        state.fork_info_open = true;
        state.drawer.open = Some(DrawerKind::IncludedMods);
        let mut pending_reinstall_id = None;

        let request = details_back(&mut state, &mut pending_reinstall_id);

        assert_eq!(request, InstallRequest::Stage(InstallStage::Paste));
        assert_eq!(state.import_code, code);
        assert!(state.parsed_preview.is_some());
        assert!(!state.fork_info_open);
        assert!(state.drawer.open.is_none());
    }

    fn minted_file_code() -> String {
        use crate::app::modlist_share::encode_share_payload_text;

        let payload_text = r#"{
            "format_version": 1,
            "game_install": "BGEE",
            "install_mode": "start_from_scratch",
            "weidu_logs": { "bgee": "~MOD/MOD.TP2~ #0 #0 // A component" },
            "description": "A minted file for tests"
        }"#;
        encode_share_payload_text(payload_text).expect("encode a minimal payload")
    }

    #[test]
    fn a_file_code_opens_details_with_the_file_origin() {
        let code = minted_file_code();
        let mut state = InstallScreenState::default();
        let step1 = crate::app::state::Step1State::default();
        let mut notification_manager = NotificationManager::new();

        let request =
            open_details_from_code(&mut state, &step1, code.clone(), &mut notification_manager);

        assert_eq!(request, Some(InstallRequest::Stage(InstallStage::Details)));
        assert_eq!(state.review.origin, ReviewOrigin::File);
        assert!(!state.review.modify);
        assert!(state.gallery.selected.is_none());
        assert_eq!(state.import_code, code);
        assert!(state.parsed_preview.is_some());
    }

    #[test]
    fn an_unreadable_file_code_stays_on_the_gallery_with_an_error() {
        let mut state = InstallScreenState::default();
        let step1 = crate::app::state::Step1State::default();
        let mut notification_manager = NotificationManager::new();

        let request = open_details_from_code(
            &mut state,
            &step1,
            "not a valid share code".to_string(),
            &mut notification_manager,
        );

        assert_eq!(request, None);
        assert_eq!(state.import_code.len(), 0);
        assert!(state.parsed_preview.is_none());
        let history = notification_manager.history();
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn details_back_from_a_file_returns_to_the_gallery_and_clears_the_preview() {
        let code = minted_file_code();
        let preview = preview_modlist_share_code(&code).expect("minted code parses");

        let mut state = InstallScreenState {
            import_code: code,
            parsed_preview: Some(preview),
            ..Default::default()
        };
        state.review.origin = ReviewOrigin::File;
        state.gallery.selected = Some("some-gallery-id".to_string());
        let mut pending_reinstall_id = None;

        let request = details_back(&mut state, &mut pending_reinstall_id);

        assert_eq!(request, InstallRequest::Stage(InstallStage::Gallery));
        assert!(state.parsed_preview.is_none());
        assert_eq!(state.import_code.len(), 0);
        assert!(state.gallery.selected.is_none());
    }

    #[test]
    fn details_back_from_a_reinstall_clears_the_pending_id_and_returns_to_the_gallery() {
        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");

        let mut state = InstallScreenState {
            import_code: code,
            parsed_preview: Some(preview),
            ..Default::default()
        };
        state.review.origin = ReviewOrigin::Reinstall;
        let mut pending_reinstall_id = Some("REINSTALL0001".to_string());

        let request = details_back(&mut state, &mut pending_reinstall_id);

        assert_eq!(request, InstallRequest::Stage(InstallStage::Gallery));
        assert!(state.parsed_preview.is_none());
        assert!(pending_reinstall_id.is_none());
    }

    #[test]
    fn paste_opens_with_an_empty_code_box_after_details() {
        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");

        let mut state = InstallScreenState {
            import_code: code,
            parsed_preview: Some(preview),
            ..Default::default()
        };
        state.gallery.selected = Some(entry.id.clone());
        let mut pending_reinstall_id = None;

        details_back(&mut state, &mut pending_reinstall_id);
        let request = open_paste_from_gallery(&mut state);

        assert_eq!(request, InstallRequest::Stage(InstallStage::Paste));
        assert_eq!(state.import_code.len(), 0);
        assert!(state.parsed_preview.is_none());
    }

    #[test]
    fn begin_install_closes_the_drawer() {
        use crate::ui::install::state_install::DrawerKind;

        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");

        let mut app = orch_for_install_test();
        app.install_screen_state.import_code = code;
        app.install_screen_state.parsed_preview = Some(preview);
        app.install_screen_state.review.name = "Tactical EET".to_string();
        app.install_screen_state.destination = "D:\\eet install".to_string();
        app.install_screen_state.drawer.open = Some(DrawerKind::Install);

        begin_install(&mut app);

        assert!(app.install_screen_state.drawer.open.is_none());
    }

    #[test]
    fn begin_install_proceeds_past_an_info_notice() {
        use crate::app::compat_dlc_source::{SourceNoticeSeverity, refresh_source_check};
        use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = CallerRoot::new("begin-install-info-source");
        let source = root.root.join("source");
        let destination = root.root.join("destination");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("sod-dlc.zip"), b"synthetic archive fixture").unwrap();
        std::fs::create_dir(&destination).unwrap();
        let mut app = root.app();
        app.wizard_state.step1.bgee_game_folder = source.to_string_lossy().into_owned();
        app.wizard_state.step1.game_install = "BGEE".to_string();
        assert!(refresh_source_check(&mut app.wizard_state.step1));
        let code = working_install_code(
            "BGEE",
            None,
            "~DLCMERGER/SETUP-DLCMERGER.TP2~ #0 #1 // DLC Merger: v1\n~CDTWEAKS/SETUP-CDTWEAKS.TP2~ #0 #2010 // x: v1",
        );
        app.install_screen_state.parsed_preview = Some(preview_modlist_share_code(&code).unwrap());
        app.install_screen_state.import_code = code;
        app.install_screen_state.review.name = "Tactical EET".to_string();
        app.install_screen_state.destination = destination.to_string_lossy().into_owned();
        app.install_screen_state.review.modify = false;
        app.install_screen_state.drawer.open = Some(DrawerKind::Install);

        let stage = begin_install(&mut app);

        assert_eq!(stage, InstallStage::Downloading);
        assert!(app.install_screen_state.drawer.open.is_none());
        assert_eq!(
            app.install_screen_state
                .source_compat_issue
                .as_ref()
                .map(|notice| notice.severity),
            Some(SourceNoticeSeverity::Info)
        );
    }

    #[test]
    fn begin_install_rearms_the_auto_start() {
        let entry = catalog::entries()
            .first()
            .expect("the catalog is not empty");
        let code = entry.code.clone();
        let preview = preview_modlist_share_code(&code).expect("stub code parses");

        let mut app = OrchestratorApp::new_isolated_for_test("auto_start_rearm");
        app.install_screen_state.import_code = code;
        app.install_screen_state.parsed_preview = Some(preview);
        app.install_screen_state.review.name = "Tactical EET".to_string();
        app.install_screen_state.destination = "D:\\eet install".to_string();
        app.install_screen_state.set_auto_start_fired(true);

        let stage = begin_install(&mut app);

        assert!(!app.install_screen_state.auto_start_fired());
        assert_eq!(stage, InstallStage::Downloading);
    }

    #[test]
    fn a_drawer_install_click_swaps_to_the_install_form() {
        use crate::ui::install::drawers::after_included_mods;
        use crate::ui::install::drawers::included_mods::IncludedModsOutcome;
        use crate::ui::install::state_install::{DrawerKind, DrawerState};

        let mut drawer = DrawerState {
            open: Some(DrawerKind::IncludedMods),
            ..Default::default()
        };

        after_included_mods(&IncludedModsOutcome::Install, &mut drawer);

        assert_eq!(drawer.open, Some(DrawerKind::Install));
    }
}
