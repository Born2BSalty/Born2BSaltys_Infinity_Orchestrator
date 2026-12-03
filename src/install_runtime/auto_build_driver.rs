// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::sync::mpsc::Receiver;

use tracing::warn;

use crate::app::game_authority;
use crate::app::modlist_share::import_modlist_share_code;
use crate::app::state::WizardState;
use crate::install_runtime::flag_policies::InstallWorkflow;
use crate::install_runtime::per_install_dirs::{self, PerInstallDirs};
use crate::registry::model::Game;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepOutcome {
    PipelineArmed { dirs: PerInstallDirs },

    DirsOnly { dirs: PerInstallDirs },
}

pub fn prepare_install_dirs_and_maybe_import(
    wizard_state: &mut WizardState,
    destination: &str,
    game: Game,
    workflow: InstallWorkflow,
    share_code: &str,
) -> Result<PrepOutcome, String> {
    crate::install_runtime::start_hooks::validate_proposed_destination_working_folders(
        &wizard_state.step1,
        destination,
        game,
    )?;
    if is_share_code_consuming(workflow) {
        if share_code.trim().is_empty() {
            return Err("share-code-consuming workflow has no share code to import".to_string());
        }
        let proposed = crate::app::modlist_share::project_import_step1(
            &wizard_state.step1,
            share_code.trim(),
        )?;
        crate::install_runtime::start_hooks::validate_proposed_destination_working_folders(
            &proposed,
            destination,
            game,
        )?;
    }
    let dirs =
        per_install_dirs::derive_per_install_dirs(&mut wizard_state.step1, destination, game)
            .map_err(|err| format!("per-install directory derivation failed: {err}"))?;

    if !is_share_code_consuming(workflow) {
        return Ok(PrepOutcome::DirsOnly { dirs });
    }
    let pending_install_choice = wizard_state.pending_install_choice.clone();
    let pending_install_source = wizard_state.pending_install_source.clone();
    let import_result = import_modlist_share_code(wizard_state, share_code.trim());
    wizard_state.pending_install_choice = pending_install_choice;
    wizard_state.pending_install_source = pending_install_source;
    import_result.map_err(|err| format!("Could not import the share code: {err}"))?;

    arm_explicit_reproduce(wizard_state);

    Ok(PrepOutcome::PipelineArmed { dirs })
}

#[cfg(test)]
mod working_folder_caller_tests {
    use super::*;
    use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;

    fn code() -> String {
        crate::app::modlist_share::encode_share_payload_text(&serde_json::json!({
            "format_version": 1, "game_install": "BGEE", "install_mode": "start_from_scratch",
            "weidu_logs": { "bgee": "~MOD/MOD.TP2~ #0 #0 // Fixture component" },
            "source_overrides": { "mod_downloads_user_toml": "format = 2\n" },
            "installed_refs": { "mod_installed_refs_toml": "format_version = 1\n" },
            "mod_configs": { "files": [{ "tp2": "mod", "source_id": "fixture", "relative_path": "fixture.ini", "base64_data": "b3duZWQ=" }] }
        }).to_string()).expect("effect-bearing share code")
    }

    #[test]
    fn working_folders_auto_build_refuses_before_directories_and_effect_bearing_import() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for workflow in [
            InstallWorkflow::FreshCreate,
            InstallWorkflow::PasteAndInstall,
            InstallWorkflow::ForkAndModify,
            InstallWorkflow::Reinstall,
        ] {
            for conflict in 0..3 {
                let root = CallerRoot::new("auto-build-refusal");
                let mut state = WizardState {
                    step1: root.step1(),
                    ..Default::default()
                };
                let destination = root.root.join("Installation");
                std::fs::create_dir(&destination).expect("owned destination");
                std::fs::write(destination.join("sentinel"), b"preserved prep").expect("sentinel");
                match conflict {
                    0 => state
                        .step1
                        .global_mods_folder
                        .clone_from(&state.step1.mods_archive_folder),
                    1 => {
                        state.step1.mods_archive_folder = destination
                            .join("mods/inside")
                            .to_string_lossy()
                            .into_owned();
                    }
                    _ => {
                        state.step1.mods_backup_folder =
                            destination.join("mods").to_string_lossy().into_owned();
                    }
                }
                let active = root.root.join("active");
                std::fs::create_dir(&active).expect("active fixture");
                crate::app::mod_downloads::set_active_modlist_dir(Some(active.clone()));
                let before = state.step1.clone();
                let files = root.snapshot();
                let result = prepare_install_dirs_and_maybe_import(
                    &mut state,
                    &destination.to_string_lossy(),
                    Game::BGEE,
                    workflow,
                    &code(),
                );
                assert!(
                    result
                        .expect_err("caller refusal")
                        .contains("must be separate")
                );
                assert_eq!(state.step1, before);
                assert!(!state.modlist_auto_build_active);
                assert!(!state.reproduce_exact);
                assert_eq!(
                    crate::app::mod_downloads::active_modlist_dir(),
                    Some(active)
                );
                assert_eq!(root.snapshot(), files);
            }
        }
    }

    #[test]
    fn working_folders_auto_build_valid_common_parent_keeps_draft_archive_and_imports() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = CallerRoot::new("auto-build-valid");
        let mut state = WizardState {
            step1: root.step1(),
            ..Default::default()
        };
        state.step1.mods_archive_folder = root
            .root
            .join("DraftArchive")
            .to_string_lossy()
            .into_owned();
        state
            .step1
            .mods_folder
            .clone_from(&state.step1.mods_archive_folder);
        let archive = state.step1.mods_archive_folder.clone();
        let active = root.root.join("active");
        std::fs::create_dir(&active).expect("active fixture");
        crate::app::mod_downloads::set_active_modlist_dir(Some(active.clone()));
        state.pending_install_choice = Some("fixture-choice".to_string());
        state.pending_install_source = Some("fixture-source".to_string());
        let result = prepare_install_dirs_and_maybe_import(
            &mut state,
            &root.root.to_string_lossy(),
            Game::BGEE,
            InstallWorkflow::PasteAndInstall,
            &code(),
        )
        .expect("valid common-parent proposal");
        assert!(matches!(result, PrepOutcome::PipelineArmed { .. }));
        assert!(root.root.join("mods").is_dir());
        assert_eq!(state.step1.mods_archive_folder, archive);
        assert!(state.modlist_auto_build_active);
        assert_eq!(
            state.pending_install_choice.as_deref(),
            Some("fixture-choice")
        );
        assert_eq!(
            state.pending_install_source.as_deref(),
            Some("fixture-source")
        );
        assert!(active.join("mod_downloads_user.toml").is_file());
    }
}

#[must_use]
pub const fn is_share_code_consuming(workflow: InstallWorkflow) -> bool {
    match workflow {
        InstallWorkflow::PasteAndInstall
        | InstallWorkflow::ForkAndModify
        | InstallWorkflow::ContinuePartialInstall
        | InstallWorkflow::Reinstall => true,
        InstallWorkflow::FreshCreate => false,
    }
}

fn arm_explicit_reproduce(state: &mut WizardState) {
    state.modlist_auto_build_active = true;
    state.modlist_auto_build_waiting_for_install = false;
    state.reproduce_exact = true;
    state.current_step = 1;
    state.step2.active_game_tab = if state.step1.game_install == "EET" {
        game_authority::TAB_BG2EE.to_string()
    } else {
        game_authority::tabs_for_install(&state.step1.game_install)[0].to_string()
    };

    state.step2.scan_status = "Auto Build: preparing imported modlist".to_string();
    state.step5.last_status_text = "Auto Build: preparing imported modlist".to_string();
}

pub(crate) fn drive_explicit_resolve(
    state: &mut WizardState,
    step2_update_check_rx: &mut Option<
        Receiver<crate::app::app_step2_update_check_worker::Step2UpdateCheckEvent>,
    >,
) {
    crate::app::app_step2_log::apply_saved_weidu_log_selection(state);
    let loaded = crate::app::mod_downloads::load_mod_download_sources();
    crate::app::app_step2_update_preview::preview_update_selected(
        state,
        step2_update_check_rx,
        &loaded,
        crate::app::app_step2_update_preview::UpdateCheckScope::Selection,
    );
}

pub fn arm_download_archive_policy(state: &mut WizardState, mods_archive_folder: &str) {
    state.step1.download_archive = true;

    state.step1.mods_archive_folder = mods_archive_folder.trim().to_string();

    state.step1.download = true;
}

#[must_use]
pub const fn download_gate_open(state: &WizardState) -> bool {
    state.modlist_auto_build_active
        && !state.step2.pending_saved_log_apply
        && !state.step2.pending_saved_log_update_preview
        && !state.step2.update_selected_check_running
        && !state.step2.update_selected_download_running
        && !state.step2.update_selected_extract_running
        && !state.step2.is_scanning
}

#[must_use]
pub const fn pipeline_finished(state: &WizardState) -> bool {
    !state.modlist_auto_build_active
        && !state.step2.pending_saved_log_apply
        && !state.step2.pending_saved_log_update_preview
        && !state.step2.pending_saved_log_download
}

#[must_use]
pub const fn pipeline_reached_install(state: &WizardState) -> bool {
    pipeline_finished(state)
        && (state.step5.start_install_requested
            || state.step5.install_running
            || state.current_step == 4)
}

pub fn log_if_pipeline_stopped(state: &WizardState) {
    if pipeline_finished(state) && !pipeline_reached_install(state) {
        warn!(
            target = "orchestrator",
            "auto-build pipeline did not reach install: {}", state.step2.scan_status
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn td() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static C: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "bio_auto_build_test_{}_{}",
            std::process::id(),
            C.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn fresh_create_derives_dirs_no_import_no_arm() {
        let dest = td();
        let dest_s = dest.to_string_lossy().into_owned();
        let mut st = WizardState::default();
        let out = prepare_install_dirs_and_maybe_import(
            &mut st,
            &dest_s,
            Game::BGEE,
            InstallWorkflow::FreshCreate,
            "",
        )
        .expect("fresh-create prep");
        assert!(matches!(out, PrepOutcome::DirsOnly { .. }));
        assert!(
            !st.modlist_auto_build_active,
            "fresh-create must NOT arm the auto-build pipeline"
        );
        assert!(
            !st.step5.start_install_requested,
            "prep never flips start_install_requested itself"
        );

        assert!(st.step1.generate_directory_enabled);
        assert_ne!(st.step1.mods_folder.len(), 0);
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn share_code_consuming_without_code_is_error() {
        let dest = td();
        let mut st = WizardState::default();
        let r = prepare_install_dirs_and_maybe_import(
            &mut st,
            &dest.to_string_lossy(),
            Game::EET,
            InstallWorkflow::PasteAndInstall,
            "   ",
        );
        assert!(r.is_err(), "share-code-consuming needs a code");
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn arm_explicit_reproduce_sets_flags_without_pending_log_queues() {
        let mut st = WizardState::default();
        st.step1.game_install = "EET".to_string();
        arm_explicit_reproduce(&mut st);
        assert!(st.modlist_auto_build_active);
        assert!(!st.modlist_auto_build_waiting_for_install);
        assert!(
            st.reproduce_exact,
            "arm_explicit_reproduce must set reproduce_exact = true"
        );
        assert_eq!(st.current_step, 1);
        assert_eq!(
            st.step2.active_game_tab,
            "BGEE".to_string().replace("BGEE", "BG2EE")
        );
        assert!(
            !st.step2.pending_saved_log_apply,
            "explicit arm must NOT queue pending_saved_log_apply — \
             the scan-first preflight must not fire"
        );
        assert!(
            !st.step2.pending_saved_log_update_preview,
            "explicit arm must NOT queue pending_saved_log_update_preview — \
             drive_explicit_resolve owns the resolve step"
        );
        assert!(
            !st.step2.pending_saved_log_download,
            "pending_saved_log_download is NOT armed so BIO's serial \
             download never fires"
        );
        assert!(
            !st.step5.start_install_requested,
            "arm must NOT pre-flip start_install_requested"
        );

        let mut b = WizardState::default();
        b.step1.game_install = "BGEE".to_string();
        arm_explicit_reproduce(&mut b);
        assert_eq!(b.step2.active_game_tab, "BGEE");
    }

    #[test]
    fn auto_build_arms_iwdee_on_its_own_tab() {
        let mut st = WizardState::default();
        st.step1.game_install = "IWDEE".to_string();
        arm_explicit_reproduce(&mut st);
        assert_eq!(st.step2.active_game_tab, "IWDEE");

        let mut b2 = WizardState::default();
        b2.step1.game_install = "BG2EE".to_string();
        arm_explicit_reproduce(&mut b2);
        assert_eq!(b2.step2.active_game_tab, "BG2EE");
    }

    #[test]
    fn download_gate_opens_once_update_check_completes() {
        let mut st = WizardState::default();

        assert!(!download_gate_open(&st));

        arm_explicit_reproduce(&mut st);

        assert!(
            download_gate_open(&st),
            "gate opens immediately after explicit arm because no pending \
             log flags are set — the update-check guard \
             (update_selected_check_running) handles the wait"
        );

        st.step2.update_selected_check_running = true;
        assert!(
            !download_gate_open(&st),
            "gate must stay closed while the update-check worker is running"
        );
        st.step2.update_selected_check_running = false;
        assert!(download_gate_open(&st));

        st.step2.update_selected_download_running = true;
        assert!(!download_gate_open(&st));
        st.step2.update_selected_download_running = false;
        st.step2.is_scanning = true;
        assert!(!download_gate_open(&st));
        st.step2.is_scanning = false;
    }

    #[test]
    fn pipeline_finished_and_reached_install_predicates() {
        let mut st = WizardState::default();

        arm_explicit_reproduce(&mut st);
        assert!(!pipeline_finished(&st));
        assert!(!pipeline_reached_install(&st));

        st.modlist_auto_build_active = false;
        st.step2.pending_saved_log_apply = false;
        st.step2.pending_saved_log_update_preview = false;
        st.step2.pending_saved_log_download = false;
        st.current_step = 4;
        st.step5.start_install_requested = false;
        assert!(pipeline_finished(&st));
        assert!(pipeline_reached_install(&st));

        let mut stopped = WizardState::default();
        arm_explicit_reproduce(&mut stopped);
        stopped.modlist_auto_build_active = false;
        stopped.step2.pending_saved_log_apply = false;
        stopped.step2.pending_saved_log_update_preview = false;
        stopped.step2.pending_saved_log_download = false;
        stopped.step2.scan_status =
            "Auto Build stopped: local path/tool preflight failed".to_string();
        assert!(pipeline_finished(&stopped));
        assert!(
            !pipeline_reached_install(&stopped),
            "a stopped pipeline must NOT count as reached-install"
        );
    }

    #[test]
    fn is_share_code_consuming_matches_spec() {
        assert!(is_share_code_consuming(InstallWorkflow::PasteAndInstall));
        assert!(is_share_code_consuming(InstallWorkflow::ForkAndModify));
        assert!(is_share_code_consuming(
            InstallWorkflow::ContinuePartialInstall
        ));
        assert!(is_share_code_consuming(InstallWorkflow::Reinstall));
        assert!(!is_share_code_consuming(InstallWorkflow::FreshCreate));
    }

    #[test]
    fn arm_download_archive_policy_sets_the_three_step1_fields() {
        let mut st = WizardState::default();
        assert!(
            !st.step1.download_archive,
            "precondition: download_archive defaults false (a download guard)"
        );
        assert!(
            st.step1.mods_archive_folder.is_empty(),
            "precondition: mods_archive_folder defaults empty (a download guard)"
        );

        arm_download_archive_policy(&mut st, r"D:\BG\ModsArchive");

        assert!(
            st.step1.download_archive,
            "download_archive forced ON (always-content-addressed stage)"
        );

        assert_eq!(
            st.step1.mods_archive_folder, r"D:\BG\ModsArchive",
            "mods_archive_folder = the Settings → Paths value"
        );

        assert!(
            st.step1.download,
            "download forced ON (pipeline path skips apply_flags)"
        );
    }

    #[test]
    fn arm_download_archive_policy_trims_archive_folder() {
        let mut st = WizardState::default();
        arm_download_archive_policy(&mut st, "  C:\\Mods Archive  ");
        assert_eq!(
            st.step1.mods_archive_folder, "C:\\Mods Archive",
            "leading/trailing whitespace trimmed (matches BIO's trim check)"
        );

        let mut st2 = WizardState::default();
        arm_download_archive_policy(&mut st2, "   ");
        assert!(
            st2.step1.mods_archive_folder.is_empty(),
            "whitespace-only ⇒ empty (BIO's own empty-archive guard still applies)"
        );

        assert!(st2.step1.download_archive);
        assert!(st2.step1.download);
    }

    #[test]
    fn arm_download_archive_policy_survives_reset_workflow_keep_step1() {
        let mut st = WizardState::default();
        arm_download_archive_policy(&mut st, r"D:\BG\ModsArchive");

        let cloned = st.step1.clone();
        st.step1 = cloned;
        st.reset_workflow_keep_step1();
        assert!(
            st.step1.download_archive,
            "download_archive survives the clone + reset_workflow_keep_step1"
        );
        assert_eq!(
            st.step1.mods_archive_folder, r"D:\BG\ModsArchive",
            "mods_archive_folder survives the import path's step1 handling"
        );
        assert!(
            st.step1.download,
            "download survives reset_workflow_keep_step1 (it keeps step1)"
        );
    }
}
