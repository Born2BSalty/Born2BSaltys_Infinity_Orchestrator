// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;
use std::sync::mpsc::TryRecvError;
use tracing::warn;

use crate::app::compat_dlc_source::residue_issue;
use crate::install_runtime::flag_policies::InstallWorkflow;
use crate::install_runtime::install_concurrency;
use crate::install_runtime::start_hooks::{self, InstallButtonVariant};
use crate::registry::operations;
use crate::ui::install::stage_review::{SourceWarningAction, render_source_notice};
use crate::ui::orchestrator::nav_destination::NavDestination;
use crate::ui::orchestrator::orchestrator_app::{
    DestinationPrepFlow, OrchestratorApp, PendingWorkspaceDestinationPrep,
};
use crate::ui::orchestrator::widgets::dialogs::share_modlist_dialog::{
    self, ShareModlistDialog, ShareOutcome,
};
use crate::ui::orchestrator::widgets::share_actions;
use crate::ui::step5::action_step5::Step5Action;
use crate::ui::workspace::step5::state_workspace_step5::PostInstallAction;
use crate::ui::workspace::step5::{post_install_actions, success_banner};

pub fn render(ui: &mut egui::Ui, orchestrator: &mut OrchestratorApp, modlist_id: &str) {
    if orchestrator.workspace_step5.install_clicked
        && orchestrator.workspace_view.loaded_workspace_id.as_deref()
            != Some(orchestrator.workspace_view.modlist_id.as_str())
    {
        orchestrator.workspace_step5.reset_for_modlist();
    }
    poll_pending_destination_prep(orchestrator);

    let palette = orchestrator.theme_palette;

    let entry = orchestrator.registry.find(modlist_id).cloned();

    if let Some(e) = entry.as_ref() {
        success_banner::render(ui, palette, &orchestrator.wizard_state, e);
    }

    let post_install_action: Option<PostInstallAction> = entry
        .as_ref()
        .and_then(|e| post_install_actions::render(ui, palette, &orchestrator.wizard_state, e));

    if InstallButtonVariant::from_step5(&orchestrator.wizard_state, false)
        == InstallButtonVariant::Install
        && !orchestrator.wizard_state.step5.prep_running
        && !orchestrator.wizard_state.step5.install_running
        && let Some(notice) = residue_issue(
            &orchestrator.wizard_state.step1,
            &orchestrator.wizard_state.step1.game_install,
        )
    {
        render_source_notice(ui, palette, &notice, SourceWarningAction::ModifyOn);
        ui.add_space(12.0);
    }

    let exe_fingerprint = orchestrator.exe_fingerprint.clone();
    crate::ui::step5::service_diagnostics_support_step5::apply_diagnostic_log_level(
        &mut orchestrator.wizard_state.step1,
        orchestrator.dev_mode,
        orchestrator.dev_mode_cli_flag,
    );
    let panel_rect = ui.available_rect_before_wrap();
    let mut action: Option<Step5Action> = None;
    clipped_pane(ui, panel_rect, |ui| {
        action = crate::ui::step5::page_step5::render(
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
        );
    });

    if action == Some(Step5Action::StartInstall) && !handle_start_install(orchestrator, modlist_id)
    {
        return;
    }

    match post_install_action {
        Some(PostInstallAction::ReturnToHome) => {
            orchestrator.nav = NavDestination::Home;
        }
        Some(PostInstallAction::OpenGameFolder) => {
            if let Some(e) = entry.as_ref()
                && let Err(msg) = operations::open_game_folder(e)
            {
                orchestrator.notification_manager.error(msg);
            }
        }
        None => {}
    }

    if orchestrator.workspace_step5.share_dialog_open {
        let ctx = ui.ctx().clone();
        let entry_for_dialog = entry.unwrap_or_default();
        apply_share_dialog(orchestrator, &ctx, &entry_for_dialog, palette);
    }
}

fn apply_share_dialog(
    orchestrator: &mut OrchestratorApp,
    ctx: &egui::Context,
    entry: &crate::registry::model::ModlistEntry,
    palette: crate::ui::shared::redesign_tokens::ThemePalette,
) {
    let has_code = entry
        .latest_share_code
        .as_deref()
        .is_some_and(|c| !c.trim().is_empty());
    let needed = orchestrator.share_name_needed(&entry.id);

    let outcome = share_modlist_dialog::render(
        ctx,
        palette,
        &mut ShareModlistDialog {
            id_salt: "workspace_step5",
            modlist_name: &entry.name,
            has_code,
            name_prompt: needed.then_some(&mut orchestrator.share_name_buffer),
        },
    );

    match outcome {
        ShareOutcome::ExportFile => {
            match orchestrator.code_for_share(&entry.id) {
                Ok(Some(code)) => {
                    let unresolved = share_actions::unresolved_mods_for_code(&code);
                    share_actions::export_modlist_file(
                        &entry.name,
                        &code,
                        &unresolved,
                        &mut orchestrator.notification_manager,
                    );
                }
                Ok(None) => {}
                Err(err) => orchestrator.notification_manager.error(err),
            }
            orchestrator.workspace_step5.share_dialog_open = false;
        }
        ShareOutcome::CopyCode => {
            match orchestrator.code_for_share(&entry.id) {
                Ok(Some(code)) => {
                    let unresolved = share_actions::unresolved_mods_for_code(&code);
                    share_actions::copy_share_code(ctx, &entry.name, &code, &unresolved);
                }
                Ok(None) => {}
                Err(err) => orchestrator.notification_manager.error(err),
            }
            orchestrator.workspace_step5.share_dialog_open = false;
        }
        ShareOutcome::Closed => {
            orchestrator.share_name_buffer.clear();
            orchestrator.workspace_step5.share_dialog_open = false;
        }
        ShareOutcome::Pending => {}
    }
}

fn clipped_pane(ui: &mut egui::Ui, rect: egui::Rect, add: impl FnOnce(&mut egui::Ui)) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let clip = rect.intersect(ui.clip_rect());
    child.set_clip_rect(clip);
    add(&mut child);
    ui.allocate_rect(rect, egui::Sense::hover());
}

fn validate_workspace_start(
    orchestrator: &OrchestratorApp,
    modlist_id: &str,
) -> Result<(), String> {
    if let Ok(settings) = orchestrator.settings_store.load() {
        crate::settings::working_folders::validate(
            &settings.step1.global_mods_folder,
            &settings.step1.mods_archive_folder,
            &settings.step1.mods_backup_folder,
        )?;
    }
    let settings: crate::settings::model::Step1Settings =
        orchestrator.wizard_state.step1.clone().into();
    let mods_source = orchestrator.workspace_state.get(modlist_id).map_or_else(
        crate::registry::workspace_model::ModsSource::default,
        |workspace| workspace.mods_source,
    );
    start_hooks::validate_start_working_folders(
        modlist_id,
        &orchestrator.wizard_state,
        &orchestrator.registry,
        &start_hooks::InstallStartCtx {
            settings: &settings,
            mods_source,
        },
    )
}

fn refuse_invalid_workspace_start(orchestrator: &mut OrchestratorApp, modlist_id: &str) -> bool {
    let Err(error) = validate_workspace_start(orchestrator, modlist_id) else {
        return false;
    };
    let message = format!("Install could not start: {error}");
    orchestrator
        .wizard_state
        .step5
        .last_status_text
        .clone_from(&message);
    orchestrator.notification_manager.error(message);
    true
}

fn handle_start_install(orchestrator: &mut OrchestratorApp, modlist_id: &str) -> bool {
    if refuse_invalid_workspace_start(orchestrator, modlist_id) {
        return false;
    }

    if orchestrator.mod_language_rescan_required {
        orchestrator.wizard_state.step2.scan_status =
            "Language changed — rescan mods before installing".to_string();
        return false;
    }

    orchestrator.workspace_step5.install_clicked = true;

    if let Some(running) = install_concurrency::install_in_progress(orchestrator)
        && running.modlist_id != modlist_id
    {
        let running_name = orchestrator
            .registry
            .find(&running.modlist_id)
            .map_or_else(|| running.modlist_id.clone(), |e| e.name.clone());
        warn!(
            target = "orchestrator",
            "Install refused for {modlist_id}: {}",
            install_concurrency::per_button_gate_tooltip(&running_name)
        );
        return false;
    }

    let variant = InstallButtonVariant::from_step5(&orchestrator.wizard_state, false);

    if variant == InstallButtonVariant::Install
        && start_pending_destination_prep(orchestrator, modlist_id)
    {
        return false;
    }

    start_workspace_install(orchestrator, modlist_id)
}

fn start_workspace_install(orchestrator: &mut OrchestratorApp, modlist_id: &str) -> bool {
    if refuse_invalid_workspace_start(orchestrator, modlist_id) {
        return false;
    }

    if orchestrator.mod_language_rescan_required {
        orchestrator.wizard_state.step2.scan_status =
            "Language changed — rescan mods before installing".to_string();
        return false;
    }

    let variant = InstallButtonVariant::from_step5(&orchestrator.wizard_state, false);
    let workflow = orchestrator
        .registry
        .find(modlist_id)
        .filter(|e| !e.forked_from.is_empty())
        .map_or(InstallWorkflow::FreshCreate, |_| {
            InstallWorkflow::ForkAndModify
        });

    let settings: crate::settings::model::Step1Settings =
        orchestrator.wizard_state.step1.clone().into();

    let mods_source = orchestrator
        .workspace_state
        .get(modlist_id)
        .map_or_else(crate::registry::workspace_model::ModsSource::default, |w| {
            w.mods_source
        });

    let OrchestratorApp {
        wizard_state,
        registry,
        registry_store,
        ..
    } = &mut *orchestrator;

    let ctx = start_hooks::InstallStartCtx {
        settings: &settings,
        mods_source,
    };

    match start_hooks::on_install_start(
        modlist_id,
        variant,
        workflow,
        wizard_state,
        registry,
        registry_store,
        &ctx,
    ) {
        Ok(()) => {
            orchestrator.wizard_state.step5.start_install_requested = true;
        }
        Err(err) => {
            warn!(
                target = "orchestrator",
                "install-start hook failed for {modlist_id}: {err} \
                 (install not started)"
            );
            let message = format!("Install could not start: {err}");
            orchestrator
                .wizard_state
                .step5
                .last_status_text
                .clone_from(&message);
            orchestrator.notification_manager.error(message);
        }
    }

    true
}

fn start_pending_destination_prep(orchestrator: &mut OrchestratorApp, modlist_id: &str) -> bool {
    use crate::install_runtime::destination_prep;

    if refuse_invalid_workspace_start(orchestrator, modlist_id) {
        return true;
    }

    if orchestrator.workspace_destination_prep_rx.is_some() {
        return true;
    }

    let Some(workspace_state) = orchestrator.workspace_state.get(modlist_id) else {
        return false;
    };
    let Some(choice) = workspace_state.pending_destination_prep else {
        return false;
    };
    let Some(entry) = orchestrator.registry.find(modlist_id) else {
        return false;
    };
    let destination = std::path::PathBuf::from(entry.destination_folder.trim());
    let destination_text = entry.destination_folder.trim().to_string();
    let token = orchestrator.next_destination_prep_token(
        DestinationPrepFlow::WorkspaceStep5,
        &destination_text,
        Some(modlist_id.to_string()),
    );

    orchestrator.workspace_destination_prep_rx = Some(PendingWorkspaceDestinationPrep {
        token,
        modlist_id: modlist_id.to_string(),
        worker: destination_prep::spawn_prepare_destination_worker(destination, Some(choice)),
    });
    orchestrator.wizard_state.step5.prep_running = true;
    orchestrator.wizard_state.step5.last_status_text = "Preparing target destination".to_string();
    if let Some(term) = orchestrator.step5_terminal.as_mut() {
        term.append_marker("Preparing target destination");
    }
    true
}

fn poll_pending_destination_prep(orchestrator: &mut OrchestratorApp) {
    let Some(pending) = orchestrator.workspace_destination_prep_rx.as_ref() else {
        return;
    };
    if !pending_workspace_prep_matches_current(orchestrator, pending) {
        orchestrator.abandon_workspace_destination_prep();
        orchestrator.wizard_state.step5.prep_running = false;
        return;
    }

    let id = pending.modlist_id.clone();
    match pending.worker.rx.try_recv() {
        Ok(Ok(report)) => {
            let Some(pending) = orchestrator.workspace_destination_prep_rx.take() else {
                return;
            };
            if !pending_workspace_prep_matches_current(orchestrator, &pending) {
                orchestrator.wizard_state.step5.prep_running = false;
                orchestrator.complete_destination_prep_worker(pending.worker);
                return;
            }
            orchestrator.wizard_state.step5.prep_running = false;
            if refuse_invalid_workspace_start(orchestrator, &id) {
                orchestrator.complete_destination_prep_worker(pending.worker);
                return;
            }
            tracing::info!(
                target = "orchestrator",
                "Step 5 fresh-Install: destination prep applied for \
                 {id} (report={report:?})"
            );
            clear_pending_destination_prep(orchestrator, &id);
            if let Some(term) = orchestrator.step5_terminal.as_mut() {
                term.append_marker("Target destination prepared");
            }
            orchestrator.complete_destination_prep_worker(pending.worker);
            let _ = start_workspace_install(orchestrator, &id);
        }
        Ok(Err(err)) => {
            if let Some(pending) = orchestrator.workspace_destination_prep_rx.take() {
                orchestrator.complete_destination_prep_worker(pending.worker);
            }
            orchestrator.wizard_state.step5.prep_running = false;
            orchestrator
                .wizard_state
                .step5
                .last_status_text
                .clone_from(&err);
            if let Some(term) = orchestrator.step5_terminal.as_mut() {
                term.append_marker(&err);
            }
            warn!(
                target = "orchestrator",
                "Step 5 fresh-Install: destination prep failed for \
                 {id}: {err} (install not started — fix the \
                 destination and retry)"
            );
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            if let Some(pending) = orchestrator.workspace_destination_prep_rx.take() {
                orchestrator.complete_destination_prep_worker(pending.worker);
            }
            orchestrator.wizard_state.step5.prep_running = false;
            let err = "Target destination prep failed: worker disconnected".to_string();
            orchestrator
                .wizard_state
                .step5
                .last_status_text
                .clone_from(&err);
            if let Some(term) = orchestrator.step5_terminal.as_mut() {
                term.append_marker(&err);
            }
            warn!(target = "orchestrator", "{err}");
        }
    }
}

fn pending_workspace_prep_matches_current(
    orchestrator: &OrchestratorApp,
    pending: &PendingWorkspaceDestinationPrep,
) -> bool {
    if orchestrator.workspace_view.loaded_workspace_id.as_deref()
        != Some(pending.modlist_id.as_str())
    {
        return false;
    }
    let NavDestination::Workspace {
        modlist_id: Some(current),
    } = &orchestrator.nav
    else {
        return false;
    };
    if current != &pending.modlist_id {
        return false;
    }
    let Some(entry) = orchestrator.registry.find(&pending.modlist_id) else {
        return false;
    };
    pending.token.matches_context(
        orchestrator.destination_prep_generation,
        DestinationPrepFlow::WorkspaceStep5,
        entry.destination_folder.trim(),
        Some(&pending.modlist_id),
    )
}

fn clear_pending_destination_prep(orchestrator: &mut OrchestratorApp, modlist_id: &str) {
    if let Some(ws) = orchestrator.workspace_state.get_mut(modlist_id) {
        ws.pending_destination_prep = None;
    }
    if let Some(store) = orchestrator.workspace_stores.get(modlist_id)
        && let Some(ws) = orchestrator.workspace_state.get(modlist_id)
        && let Err(err) = store.save(ws)
    {
        warn!(
            target = "orchestrator",
            "Step 5: persisting cleared pending_destination_prep \
             for {modlist_id} failed: {err}"
        );
    }
    orchestrator
        .persistence_cycle
        .mark_workspace_dirty(modlist_id, std::time::Instant::now());
}

#[cfg(test)]
mod working_folder_caller_tests {
    use super::*;
    use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
    use crate::registry::model::{Game, ModlistEntry};
    use crate::registry::workspace_model::ModlistWorkspaceState;
    use crate::ui::install::state_install::DestChoice;

    const ID: &str = "WFSTART00001";

    fn setup(root: &CallerRoot, choice: DestChoice) -> OrchestratorApp {
        let mut app = root.app();
        let destination = root.root.join("Installation");
        std::fs::create_dir(&destination).expect("owned destination");
        std::fs::write(destination.join("sentinel"), b"preserved destination").expect("sentinel");
        app.registry.entries.push(ModlistEntry {
            id: ID.to_string(),
            game: Game::BGEE,
            destination_folder: destination.to_string_lossy().into_owned(),
            ..Default::default()
        });
        app.registry_store
            .save(&app.registry)
            .expect("registry fixture");
        app.workspace_state.insert(
            ID.to_string(),
            ModlistWorkspaceState {
                pending_destination_prep: Some(choice),
                ..Default::default()
            },
        );
        app.workspace_view.loaded_workspace_id = Some(ID.to_string());
        app.nav = NavDestination::Workspace {
            modlist_id: Some(ID.to_string()),
        };
        CallerRoot::save_raw_settings(&app);
        app
    }

    #[test]
    fn working_folders_workspace_start_guards_button_direct_prep_and_direct_start() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for choice in [DestChoice::Clear, DestChoice::Backup] {
            for conflict in 0..4 {
                let root = CallerRoot::new("workspace-start");
                let mut app = setup(&root, choice);
                match conflict {
                    0 => {
                        let mut saved = app.settings_store.load().expect("saved settings");
                        saved
                            .step1
                            .global_mods_folder
                            .clone_from(&saved.step1.mods_archive_folder);
                        std::fs::write(
                            app.settings_store.path(),
                            serde_json::to_vec(&saved).expect("settings"),
                        )
                        .expect("persist invalid settings");
                    }
                    1 => app
                        .wizard_state
                        .step1
                        .global_mods_folder
                        .clone_from(&app.wizard_state.step1.mods_backup_folder),
                    2 => {
                        app.wizard_state.step1.mods_archive_folder = root
                            .root
                            .join("Installation/mods/nested")
                            .to_string_lossy()
                            .into_owned();
                    }
                    _ => {
                        app.wizard_state.step1.mods_backup_folder = root
                            .root
                            .join("Installation/mods")
                            .to_string_lossy()
                            .into_owned();
                    }
                }
                let files = root.snapshot();
                let generation = app.destination_prep_generation;
                let registry = serde_json::to_value(&app.registry).expect("registry");
                assert!(!handle_start_install(&mut app, ID));
                assert!(start_pending_destination_prep(&mut app, ID));
                assert!(!start_workspace_install(&mut app, ID));
                assert!(app.workspace_destination_prep_rx.is_none());
                assert_eq!(app.destination_prep_generation, generation);
                assert!(!app.wizard_state.step5.prep_running);
                assert!(!app.wizard_state.step5.start_install_requested);
                assert!(!app.workspace_step5.install_clicked);
                assert!(
                    app.wizard_state
                        .step5
                        .last_status_text
                        .contains("must be separate")
                );
                assert_eq!(
                    app.workspace_state[ID].pending_destination_prep,
                    Some(choice)
                );
                assert_eq!(
                    serde_json::to_value(&app.registry).expect("registry"),
                    registry
                );
                assert_eq!(root.snapshot(), files);
            }
        }
    }

    #[test]
    fn working_folders_workspace_start_rechecks_paths_after_completed_prep() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = CallerRoot::new("workspace-resume");
        let mut app = setup(&root, DestChoice::Backup);
        let destination = app
            .registry
            .find(ID)
            .expect("entry")
            .destination_folder
            .clone();
        let token = app.next_destination_prep_token(
            DestinationPrepFlow::WorkspaceStep5,
            &destination,
            Some(ID.to_string()),
        );
        app.workspace_destination_prep_rx = Some(PendingWorkspaceDestinationPrep {
            token,
            modlist_id: ID.to_string(),
            worker: CallerRoot::completed_worker(),
        });
        app.wizard_state.step5.prep_running = true;
        app.wizard_state.step1.mods_backup_folder = root
            .root
            .join("Installation/mods/nested")
            .to_string_lossy()
            .into_owned();
        let files = root.snapshot();
        poll_pending_destination_prep(&mut app);
        assert!(app.workspace_destination_prep_rx.is_none());
        assert!(!app.wizard_state.step5.prep_running);
        assert!(!app.wizard_state.step5.start_install_requested);
        assert_eq!(
            app.workspace_state[ID].pending_destination_prep,
            Some(DestChoice::Backup)
        );
        assert!(
            app.wizard_state
                .step5
                .last_status_text
                .contains("must be separate")
        );
        assert_eq!(root.snapshot(), files);
    }

    #[test]
    fn working_folders_workspace_start_valid_siblings_reach_owned_prep_worker() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for choice in [DestChoice::Clear, DestChoice::Backup] {
            let root = CallerRoot::new("workspace-valid");
            let mut app = setup(&root, choice);
            assert!(start_pending_destination_prep(&mut app, ID));
            let report = app
                .workspace_destination_prep_rx
                .as_ref()
                .expect("actual worker")
                .worker
                .rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("bounded prep")
                .expect("valid prep");
            let pending = app
                .workspace_destination_prep_rx
                .take()
                .expect("completed worker");
            app.complete_destination_prep_worker(pending.worker);
            match report {
                crate::install_runtime::destination_prep::DestinationPrepReport::Cleaned {
                    children_removed,
                } => {
                    assert_eq!(choice, DestChoice::Clear);
                    assert_eq!(children_removed, 1);
                }
                crate::install_runtime::destination_prep::DestinationPrepReport::BackedUp {
                    backup_path,
                } => {
                    assert_eq!(choice, DestChoice::Backup);
                    assert!(backup_path.starts_with(&root.root));
                    assert_eq!(
                        std::fs::read(backup_path.join("sentinel")).expect("backup"),
                        b"preserved destination"
                    );
                }
                other @ crate::install_runtime::destination_prep::DestinationPrepReport::Skipped {
                    ..
                } => panic!("unexpected prep {other:?}"),
            }
            assert!(!root.root.join("Installation/sentinel").exists());
            assert!(app.wizard_state.step5.prep_running);
        }
    }

    #[test]
    fn working_folders_workspace_start_uses_valid_draft_global_instead_of_saved_global() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = CallerRoot::new("workspace-draft-source");
        let mut app = setup(&root, DestChoice::Backup);
        app.workspace_state
            .get_mut(ID)
            .expect("workspace")
            .mods_source = crate::registry::workspace_model::ModsSource::GlobalModsFolder;
        app.wizard_state.step1.global_mods_folder =
            root.root.join("A").to_string_lossy().into_owned();
        app.wizard_state.step1.mods_archive_folder =
            root.root.join("B").to_string_lossy().into_owned();
        CallerRoot::save_raw_settings(&app);
        let saved = std::fs::read(app.settings_store.path()).expect("saved settings");
        app.wizard_state.step1.global_mods_folder =
            root.root.join("C").to_string_lossy().into_owned();
        app.wizard_state.step1.mods_archive_folder =
            root.root.join("A").to_string_lossy().into_owned();
        let draft = app.wizard_state.step1.clone();
        assert!(!handle_start_install(&mut app, ID));
        assert!(
            app.workspace_destination_prep_rx
                .as_ref()
                .expect("valid draft reaches worker")
                .worker
                .rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("bounded prep")
                .is_ok()
        );
        let pending = app
            .workspace_destination_prep_rx
            .take()
            .expect("completed worker");
        app.complete_destination_prep_worker(pending.worker);
        assert!(app.workspace_step5.install_clicked);
        assert_eq!(app.wizard_state.step1, draft);
        assert_eq!(
            std::fs::read(app.settings_store.path()).expect("saved settings"),
            saved
        );
    }
}
