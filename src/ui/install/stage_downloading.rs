// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use crate::app::app_step2_update_download::{self, DownloadRefusal};
use crate::app::mod_display_name::mod_display_label;
use crate::app::state::{
    DownloadOrigin, ManualDownloadReason, ManualDownloadRequest, Step2State, Step2UpdateAsset,
    WizardState,
};
use crate::install_runtime::archive_store;
use crate::install_runtime::manual_archive_probe::{self, ArchiveProbe, ProbeMatch, ProbeRefusal};
use crate::install_runtime::manual_download_watcher::{self, WatchEvent};
use crate::ui::install::manual_downloads_panel::{self, PanelAction};
use crate::ui::install::state_install::{
    ManualDownloadRow, ManualDownloadsState, ManualRowStatus, PipelineKind, ReviewOrigin,
};
use crate::ui::install::sub_flow_footer::{self, BackBtn, LeftActionBtn, PrimaryBtn};
use crate::ui::orchestrator::orchestrator_app::{
    DestinationPrepFlow, OrchestratorApp, PendingInstallDestinationPrep,
};
use crate::ui::orchestrator::widgets::dialogs::confirm_dialog::{
    self, ConfirmDialog, ConfirmOutcome,
};
use crate::ui::orchestrator::widgets::help_button::{self, HelpPage};
use crate::ui::orchestrator::widgets::render_screen_title;
use crate::ui::shared::redesign_tokens::{
    REDESIGN_BORDER_RADIUS_U8, REDESIGN_BORDER_WIDTH_PX, ThemePalette, redesign_accent,
    redesign_border_strong, redesign_input_bg, redesign_pill_danger, redesign_shell_bg,
    redesign_success, redesign_text_faint, redesign_text_muted, redesign_text_primary,
};

const CHECK_STAGED: &str = "\u{2713}";

use crate::ui::shared::numeric::{
    f32_from_f64, f64_from_u64, pct_from_fraction, ratio_u64, ratio_usize, unit_f32,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModDownloadStatus {
    #[default]
    Queued,
    Hashing,
    Downloading,
    Extracting,
    Staged,
    Skipped,
}

impl ModDownloadStatus {
    #[must_use]
    pub fn status_text(self) -> String {
        match self {
            Self::Queued => "queued".to_string(),
            Self::Hashing => "checking cache...".to_string(),
            Self::Downloading => "downloading".to_string(),
            Self::Extracting | Self::Staged | Self::Skipped => "downloaded".to_string(),
        }
    }

    #[must_use]
    pub const fn phase_fraction(self) -> f32 {
        match self {
            Self::Queued => 0.0,
            Self::Hashing => 0.1,
            Self::Downloading => 0.15,
            Self::Extracting | Self::Staged | Self::Skipped => 1.0,
        }
    }

    #[must_use]
    pub const fn is_done(self) -> bool {
        matches!(self, Self::Staged | Self::Skipped)
    }

    #[must_use]
    pub const fn download_complete(self) -> bool {
        matches!(self, Self::Extracting | Self::Staged | Self::Skipped)
    }

    #[must_use]
    pub const fn is_queued(self) -> bool {
        matches!(self, Self::Queued)
    }

    #[must_use]
    pub const fn is_hashing(self) -> bool {
        matches!(self, Self::Hashing)
    }

    #[must_use]
    pub const fn is_skipped(self) -> bool {
        matches!(self, Self::Skipped)
    }
}

const fn status_sort_key(s: ModDownloadStatus) -> u8 {
    match s {
        ModDownloadStatus::Hashing => 0,
        ModDownloadStatus::Downloading => 1,
        ModDownloadStatus::Queued => 2,
        ModDownloadStatus::Extracting | ModDownloadStatus::Staged | ModDownloadStatus::Skipped => 3,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModDownloadRow {
    pub name: String,
    pub tp_file: String,
    pub source: String,
    pub status: ModDownloadStatus,
    pub per_byte: Option<(u64, Option<u64>)>,
    pub expected_size: Option<u64>,
}

impl ModDownloadRow {
    #[must_use]
    pub fn display_name(&self) -> String {
        if self.tp_file.trim().is_empty() {
            self.name.clone()
        } else {
            mod_display_label(&self.tp_file)
        }
    }

    #[must_use]
    pub fn bar_fraction(&self) -> f32 {
        if self.status == ModDownloadStatus::Downloading {
            let size = self
                .per_byte
                .and_then(|(_, t)| t)
                .filter(|&t| t > 0)
                .or_else(|| self.expected_size.filter(|&s| s > 0));
            if let Some(size) = size {
                let got = self.per_byte.map_or(0, |(b, _)| b);
                return ratio_u64(got, size);
            }
            return ModDownloadStatus::Downloading.phase_fraction();
        }
        self.status.phase_fraction()
    }

    #[must_use]
    pub fn is_indeterminate(&self) -> bool {
        if self.status != ModDownloadStatus::Downloading {
            return false;
        }
        let has_content_length = matches!(self.per_byte, Some((_, Some(t))) if t > 0);
        let has_baked_size = matches!(self.expected_size, Some(s) if s > 0);
        !has_content_length && !has_baked_size
    }

    #[must_use]
    pub fn download_bytes_pair(&self) -> Option<(u64, u64)> {
        let known_size = self
            .expected_size
            .or_else(|| self.per_byte.and_then(|(_, t)| t).filter(|&t| t > 0));
        match self.status {
            ModDownloadStatus::Skipped
            | ModDownloadStatus::Extracting
            | ModDownloadStatus::Staged => known_size.map(|s| (s, s)),
            ModDownloadStatus::Downloading
            | ModDownloadStatus::Queued
            | ModDownloadStatus::Hashing => {
                let size = known_size?;
                let got = self.per_byte.map_or(0, |(b, _)| b).min(size);
                Some((got, size))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstallPhase {
    Hashing,
    #[default]
    Downloading,
    Extracting,
}

impl InstallPhase {
    #[must_use]
    pub const fn verb(self) -> &'static str {
        match self {
            Self::Hashing => "Checking cache",
            Self::Downloading => "Downloading",
            Self::Extracting => "Extracting",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkippedMod {
    pub name: String,
    pub source: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadProgress {
    pub rows: Vec<ModDownloadRow>,
    pub skipped: Vec<SkippedMod>,
    pub expected_sizes: std::collections::BTreeMap<usize, u64>,
    pub extract_progress: Option<(usize, usize)>,
    pub hash_progress: Option<(usize, usize)>,
}

impl DownloadProgress {
    #[must_use]
    pub fn from_wizard_state_full(
        state: &WizardState,
        prior_skipped: &[SkippedMod],
        prior_expected: &std::collections::BTreeMap<usize, u64>,
        hashed_indices: Option<&std::collections::HashSet<usize>>,
    ) -> Self {
        let s2 = &state.step2;

        let label_done = |list: &[String], label: &str| {
            list.iter().any(|e| {
                e.split(" -> ")
                    .next()
                    .map(str::trim)
                    .is_some_and(|l| l == label)
            })
        };
        let skipped_by_label: std::collections::HashMap<&str, &SkippedMod> =
            prior_skipped.iter().map(|s| (s.name.as_str(), s)).collect();

        let mut rows: Vec<ModDownloadRow> = s2
            .update_selected_update_assets
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let status = if skipped_by_label.contains_key(a.label.as_str()) {
                    ModDownloadStatus::Skipped
                } else {
                    let downloaded = label_done(&s2.update_selected_downloaded_sources, &a.label);
                    let extracted = label_done(&s2.update_selected_extracted_sources, &a.label);
                    if extracted {
                        ModDownloadStatus::Staged
                    } else if downloaded {
                        ModDownloadStatus::Extracting
                    } else if s2.update_selected_download_running {
                        if s2.update_selected_download_bytes.contains_key(&i)
                            && !s2.update_selected_download_done.contains(&i)
                        {
                            ModDownloadStatus::Downloading
                        } else {
                            ModDownloadStatus::Queued
                        }
                    } else if hashed_indices.is_some_and(|h| !h.contains(&i)) {
                        ModDownloadStatus::Hashing
                    } else {
                        ModDownloadStatus::Queued
                    }
                };
                let expected_size = prior_expected
                    .get(&i)
                    .copied()
                    .or_else(|| skipped_by_label.get(a.label.as_str()).and_then(|s| s.size));
                ModDownloadRow {
                    name: a.label.clone(),
                    tp_file: a.tp_file.clone(),
                    source: a.source_id.clone(),
                    status,
                    per_byte: s2.update_selected_download_bytes.get(&i).copied(),
                    expected_size,
                }
            })
            .collect();

        rows.sort_by_key(|r| status_sort_key(r.status));

        Self {
            rows,
            skipped: Vec::new(),
            expected_sizes: prior_expected.clone(),
            extract_progress: None,
            hash_progress: None,
        }
    }

    #[must_use]
    pub fn from_wizard_state(state: &WizardState) -> Self {
        Self::from_wizard_state_full(state, &[], &std::collections::BTreeMap::new(), None)
    }
}

impl DownloadProgress {
    #[must_use]
    pub fn phase(&self) -> InstallPhase {
        let any_hashing = self
            .rows
            .iter()
            .any(|r| r.status == ModDownloadStatus::Hashing);
        if any_hashing {
            return InstallPhase::Hashing;
        }
        let any_work = !self.rows.is_empty() || !self.skipped.is_empty();
        let still_fetching = self.rows.iter().any(|r| {
            matches!(
                r.status,
                ModDownloadStatus::Downloading | ModDownloadStatus::Queued
            )
        });
        if any_work && !still_fetching {
            InstallPhase::Extracting
        } else {
            InstallPhase::Downloading
        }
    }

    #[must_use]
    pub fn is_preparing_install(&self) -> bool {
        if self.phase() != InstallPhase::Extracting {
            return false;
        }
        let (c, t) = self.extract_completed_total();
        if t == 0 || c != t {
            return false;
        }
        self.rows.iter().all(|r| {
            matches!(
                r.status,
                ModDownloadStatus::Skipped
                    | ModDownloadStatus::Extracting
                    | ModDownloadStatus::Staged
            )
        })
    }

    #[must_use]
    pub const fn total(&self) -> usize {
        self.rows.len() + self.skipped.len()
    }

    #[must_use]
    pub fn downloaded_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.status.download_complete())
            .count()
            + self.skipped.len()
    }

    #[must_use]
    pub fn extracted_count(&self) -> usize {
        self.rows.iter().filter(|r| r.status.is_done()).count()
    }

    const fn extract_total(&self) -> usize {
        self.rows.len()
    }

    #[must_use]
    pub fn completed(&self) -> usize {
        match self.phase() {
            InstallPhase::Hashing => self.hash_completed_total().0,
            InstallPhase::Downloading => self.downloaded_count(),
            InstallPhase::Extracting => self.extract_completed_total().0,
        }
    }

    #[must_use]
    pub fn download_overall_fraction(&self) -> f32 {
        if self.rows.is_empty() && self.skipped.is_empty() {
            return 0.0;
        }
        if self.any_row_lacks_known_size() {
            let denom = self.rows.len() + self.skipped.len();
            if denom == 0 {
                return 0.0;
            }
            let downloaded = self
                .rows
                .iter()
                .filter(|r| r.status.download_complete())
                .count()
                + self.skipped.len();
            return ratio_usize(downloaded, denom);
        }
        let mut num: f64 = 0.0;
        let mut den: f64 = 0.0;
        for r in &self.rows {
            if let Some((got, size)) = r.download_bytes_pair() {
                num += f64_from_u64(got);
                den += f64_from_u64(size);
            }
        }
        for s in &self.skipped {
            if let Some(sz) = s.size {
                num += f64_from_u64(sz);
                den += f64_from_u64(sz);
            }
        }
        if den <= 0.0 {
            return 0.0;
        }
        unit_f32(num / den)
    }

    #[must_use]
    pub fn any_row_lacks_known_size(&self) -> bool {
        self.rows.iter().any(|r| {
            let baked = r.expected_size.is_some_and(|s| s > 0);
            let live = r.per_byte.and_then(|(_, t)| t).is_some_and(|t| t > 0);
            !baked && !live
        })
    }

    #[must_use]
    pub fn download_overall_pct(&self) -> u32 {
        pct_from_fraction(self.download_overall_fraction())
    }

    #[must_use]
    pub fn extract_overall_fraction(&self) -> f32 {
        if self.phase() != InstallPhase::Extracting {
            return 0.0;
        }
        if let Some((completed, total)) = self.extract_progress {
            return ratio_usize(completed, total.max(1));
        }
        let to_extract = self.extract_total();
        if to_extract == 0 {
            return 1.0;
        }
        ratio_usize(self.extracted_count(), to_extract)
    }

    #[must_use]
    pub fn extract_overall_pct(&self) -> u32 {
        pct_from_fraction(self.extract_overall_fraction())
    }

    #[must_use]
    pub fn extract_completed_total(&self) -> (usize, usize) {
        if let Some((completed, total)) = self.extract_progress {
            return (completed, total);
        }
        (self.extracted_count(), self.extract_total())
    }

    #[must_use]
    pub fn hash_completed_total(&self) -> (usize, usize) {
        self.hash_progress.unwrap_or((0, 0))
    }

    #[must_use]
    pub fn hash_overall_pct(&self) -> u32 {
        let (n, t) = self.hash_completed_total();
        if t == 0 {
            return 0;
        }
        pct_from_fraction(ratio_usize(n, t))
    }

    #[must_use]
    pub fn all_staged(&self) -> bool {
        if self.rows.is_empty() && self.skipped.is_empty() {
            return false;
        }
        self.rows.iter().all(|r| r.status.is_done())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DownloadScreenCopy {
    pub title: &'static str,
    pub sub: &'static str,
    pub hint: Option<&'static str>,
}

impl DownloadScreenCopy {
    pub const INSTALL: Self = Self {
        title: "Downloading & extracting",
        sub: "fetching mod archives \u{2014} install starts automatically when ready",
        hint: Some("after download: install runs without further prompts (no review step)"),
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DownloadingOutcome {
    #[default]
    Stay,
    Cancel,
    Advance,
    OpenWorkspace,
}

pub fn render(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    copy: DownloadScreenCopy,
    progress: &DownloadProgress,
) -> DownloadingOutcome {
    let (back_clicked, _) = render_chrome(ui, palette, copy, progress, None, None);
    if back_clicked {
        DownloadingOutcome::Cancel
    } else if progress.all_staged() {
        DownloadingOutcome::Advance
    } else {
        DownloadingOutcome::Stay
    }
}

pub fn render_live(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    copy: DownloadScreenCopy,
) -> DownloadingOutcome {
    use crate::install_runtime::auto_build_driver;

    let palette = orchestrator.theme_palette;
    let inputs = LivePipelineInputs::from(orchestrator);

    arm_pipeline_once(orchestrator, &inputs);
    if orchestrator.install_screen_state.pipeline_flags.armed() {
        guard_pipeline_working_folders(orchestrator);
    }
    kick_explicit_resolve_once(orchestrator);
    let flags = orchestrator.install_screen_state.pipeline_flags;
    if flags.armed()
        && !flags.explicit_resolve_started()
        && orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_none()
    {
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
    enter_manual_hold_once(orchestrator, &inputs);
    stage_and_kick_archive_skip_once(orchestrator, &inputs);
    kick_streaming_downloader_once(orchestrator);

    if orchestrator
        .install_screen_state
        .manual_downloads
        .continue_without
        && !orchestrator
            .install_screen_state
            .manual_downloads
            .extract_deferred
        && super::stage_fork_download::fork_extract_complete(orchestrator)
    {
        return DownloadingOutcome::OpenWorkspace;
    }
    if let Some(outcome) = install_empty_asset_clean_finish(orchestrator) {
        return outcome;
    }
    gate_pre_step5_blocker_once(orchestrator);
    toast_version_override_warnings_once(orchestrator);

    let progress = build_and_hold_progress(orchestrator);
    let arm_error = orchestrator.install_screen_state.pipeline_arm_error.clone();
    let (back_clicked, panel_action) = render_chrome(
        ui,
        palette,
        copy,
        &progress,
        arm_error.as_deref(),
        Some(&mut orchestrator.install_screen_state.manual_downloads),
    );

    match panel_action {
        PanelAction::OpenPage(index) => open_manual_page(orchestrator, index),
        PanelAction::PickFile(index) => pick_manual_file(orchestrator, index),
        PanelAction::None => {}
    }

    render_manual_confirm_dialog(ui, orchestrator, palette);

    if back_clicked {
        return DownloadingOutcome::Cancel;
    }
    if orchestrator
        .install_screen_state
        .pipeline_arm_error
        .is_none()
        && auto_build_driver::pipeline_reached_install(&orchestrator.wizard_state)
    {
        rewrite_install_languages_once(orchestrator);
        if orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_none()
            && !install_language_rewrite_failed(orchestrator)
        {
            return DownloadingOutcome::Advance;
        }
    }
    auto_build_driver::log_if_pipeline_stopped(&orchestrator.wizard_state);
    DownloadingOutcome::Stay
}

fn install_language_rewrite_route(orchestrator: &OrchestratorApp) -> bool {
    let state = &orchestrator.install_screen_state;
    state.pipeline_kind == PipelineKind::Install
        && orchestrator.pending_reinstall_id.is_none()
        && state.review.origin != ReviewOrigin::Reinstall
}

fn rewrite_install_languages_once(orchestrator: &mut OrchestratorApp) {
    if !guard_pipeline_working_folders(orchestrator) {
        return;
    }
    if orchestrator
        .install_screen_state
        .pipeline_flags
        .install_languages_rewritten()
        || orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_some()
        || orchestrator.wizard_state.step5.start_install_requested
        || !install_language_rewrite_route(orchestrator)
    {
        return;
    }
    orchestrator
        .install_screen_state
        .pipeline_flags
        .set_install_languages_rewritten(true);
    match crate::app::install_language_rewrite::rewrite_imported_logs(&orchestrator.wizard_state) {
        Ok(changed) => tracing::info!(
            target = "orchestrator",
            "install path: {changed} imported WeiDU log lines set to the scanned install language"
        ),
        Err(err) => {
            let reason = format!("Could not prepare the WeiDU logs for install: {err}");
            orchestrator.install_screen_state.pipeline_arm_error = Some(reason.clone());
            tracing::warn!(target = "orchestrator", "{reason}");
        }
    }
}

const fn install_language_rewrite_failed(orchestrator: &OrchestratorApp) -> bool {
    orchestrator
        .install_screen_state
        .pipeline_flags
        .install_languages_rewritten()
        && orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_some()
}

pub(crate) struct LivePipelineInputs {
    pub(crate) destination: String,
    pub(crate) game: crate::registry::model::Game,
    pub(crate) workflow: crate::install_runtime::flag_policies::InstallWorkflow,
    pub(crate) code: String,
}

impl LivePipelineInputs {
    pub(crate) fn from(
        orchestrator: &crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
    ) -> Self {
        Self::from_workflow(
            orchestrator,
            crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
        )
    }

    pub(crate) fn from_workflow(
        orchestrator: &crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
        workflow: crate::install_runtime::flag_policies::InstallWorkflow,
    ) -> Self {
        let state = &orchestrator.install_screen_state;
        let destination = state.destination.trim().to_string();
        let game = state
            .parsed_preview
            .as_ref()
            .map_or_else(Default::default, |p| {
                crate::registry::model::Game::from_legacy_string(&p.game_install)
            });
        let code = state.import_code.trim().to_string();
        Self {
            destination,
            game,
            workflow,
            code,
        }
    }
}

pub(crate) fn validate_pipeline_proposal(
    orchestrator: &OrchestratorApp,
    inputs: &LivePipelineInputs,
) -> Result<(), String> {
    validate_saved_working_folders(orchestrator)?;
    crate::install_runtime::start_hooks::validate_proposed_destination_working_folders(
        &orchestrator.wizard_state.step1,
        &inputs.destination,
        inputs.game,
    )?;
    if crate::install_runtime::auto_build_driver::is_share_code_consuming(inputs.workflow) {
        let proposed = crate::app::modlist_share::project_import_step1(
            &orchestrator.wizard_state.step1,
            &inputs.code,
        )?;
        crate::install_runtime::start_hooks::validate_proposed_destination_working_folders(
            &proposed,
            &inputs.destination,
            inputs.game,
        )?;
    }
    Ok(())
}

fn validate_saved_working_folders(orchestrator: &OrchestratorApp) -> Result<(), String> {
    if let Ok(settings) = orchestrator.settings_store.load() {
        crate::settings::working_folders::validate(
            &settings.step1.global_mods_folder,
            &settings.step1.mods_archive_folder,
            &settings.step1.mods_backup_folder,
        )?;
    }
    Ok(())
}

pub(crate) fn validate_pipeline_working_folders(
    orchestrator: &OrchestratorApp,
) -> Result<(), String> {
    validate_saved_working_folders(orchestrator)?;
    crate::app::state_validation::validate_working_folders(&orchestrator.wizard_state.step1)?;
    let inputs = LivePipelineInputs::from(orchestrator);
    crate::install_runtime::start_hooks::validate_proposed_destination_working_folders(
        &orchestrator.wizard_state.step1,
        &inputs.destination,
        inputs.game,
    )
}

pub(crate) fn guard_pipeline_working_folders(orchestrator: &mut OrchestratorApp) -> bool {
    if orchestrator
        .install_screen_state
        .pipeline_arm_error
        .is_some()
    {
        return false;
    }
    match validate_pipeline_working_folders(orchestrator) {
        Ok(()) => true,
        Err(reason) => {
            set_pipeline_arm_error(orchestrator, &reason);
            orchestrator
                .install_screen_state
                .manual_downloads
                .last_refusal = Some(reason);
            false
        }
    }
}

fn guard_pipeline_destination(
    orchestrator: &mut OrchestratorApp,
    destination: &str,
    game: crate::registry::model::Game,
) -> bool {
    if !guard_pipeline_working_folders(orchestrator) {
        return false;
    }
    match crate::install_runtime::start_hooks::validate_proposed_destination_working_folders(
        &orchestrator.wizard_state.step1,
        destination,
        game,
    ) {
        Ok(()) => true,
        Err(reason) => {
            set_pipeline_arm_error(orchestrator, &reason);
            false
        }
    }
}

pub(crate) fn arm_pipeline_once(
    orchestrator: &mut crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
    inputs: &LivePipelineInputs,
) {
    arm_pipeline_once_with(
        orchestrator,
        inputs,
        crate::install_runtime::destination_prep::spawn_prepare_destination_worker,
    );
}

fn arm_pipeline_once_with(
    orchestrator: &mut OrchestratorApp,
    inputs: &LivePipelineInputs,
    spawn: impl FnOnce(
        PathBuf,
        Option<crate::ui::install::state_install::DestChoice>,
    ) -> crate::install_runtime::destination_prep::DestinationPrepWorker,
) {
    let flow = install_destination_prep_flow(orchestrator.install_screen_state.pipeline_kind);

    if orchestrator.install_screen_state.pipeline_flags.armed() {
        guard_pipeline_working_folders(orchestrator);
        return;
    }
    if orchestrator
        .install_screen_state
        .pipeline_arm_error
        .is_some()
    {
        return;
    }

    if let Err(reason) = validate_pipeline_proposal(orchestrator, inputs) {
        orchestrator.abandon_install_destination_prep();
        set_pipeline_arm_error(orchestrator, &reason);
        return;
    }

    orchestrator
        .wizard_state
        .step2
        .skipped_manual_downloads
        .clear();

    if orchestrator.install_destination_prep_rx.is_some() {
        poll_pipeline_destination_prep(orchestrator, inputs, flow);
        return;
    }

    let dest_path = std::path::PathBuf::from(inputs.destination.trim());
    let token = orchestrator.next_destination_prep_token(flow, &inputs.destination, None);
    orchestrator.install_destination_prep_rx = Some(PendingInstallDestinationPrep {
        token,
        destination: inputs.destination.clone(),
        game: inputs.game,
        workflow: inputs.workflow,
        code: inputs.code.clone(),
        worker: spawn(
            dest_path,
            orchestrator.install_screen_state.destination_choice,
        ),
    });
    orchestrator.wizard_state.step2.scan_status =
        "Auto Build: preparing target destination".to_string();
}

fn poll_pipeline_destination_prep(
    orchestrator: &mut OrchestratorApp,
    inputs: &LivePipelineInputs,
    flow: DestinationPrepFlow,
) {
    if let Some(pending) = orchestrator.install_destination_prep_rx.as_ref() {
        if !pending.matches_context(
            orchestrator.destination_prep_generation,
            flow,
            &inputs.destination,
            inputs.game,
            inputs.workflow,
            &inputs.code,
        ) {
            orchestrator.abandon_install_destination_prep();
            return;
        }

        match pending.worker.rx.try_recv() {
            Ok(Ok(report)) => {
                let Some(pending) = orchestrator.install_destination_prep_rx.take() else {
                    return;
                };
                if !pending.matches_context(
                    orchestrator.destination_prep_generation,
                    flow,
                    &inputs.destination,
                    inputs.game,
                    inputs.workflow,
                    &inputs.code,
                ) {
                    orchestrator.complete_destination_prep_worker(pending.worker);
                    return;
                }
                tracing::info!(
                    target = "orchestrator",
                    "Install screen destination prep finished: {report:?}"
                );
                let pending_inputs = LivePipelineInputs {
                    destination: pending.destination.clone(),
                    game: pending.game,
                    workflow: pending.workflow,
                    code: pending.code.clone(),
                };
                orchestrator.complete_destination_prep_worker(pending.worker);
                finish_pipeline_arm_after_destination_prep(orchestrator, &pending_inputs);
            }
            Ok(Err(msg)) => {
                if let Some(pending) = orchestrator.install_destination_prep_rx.take() {
                    orchestrator.complete_destination_prep_worker(pending.worker);
                }
                set_pipeline_arm_error(orchestrator, &msg);
            }
            Err(TryRecvError::Empty) => {
                orchestrator.wizard_state.step2.scan_status =
                    "Auto Build: preparing target destination".to_string();
            }
            Err(TryRecvError::Disconnected) => {
                if let Some(pending) = orchestrator.install_destination_prep_rx.take() {
                    orchestrator.complete_destination_prep_worker(pending.worker);
                }
                set_pipeline_arm_error(
                    orchestrator,
                    "destination prep failed: worker disconnected",
                );
            }
        }
    }
}

pub(crate) const fn install_destination_prep_flow(kind: PipelineKind) -> DestinationPrepFlow {
    match kind {
        PipelineKind::Fork => DestinationPrepFlow::CreateForkDownload,
        PipelineKind::Install => DestinationPrepFlow::InstallPipeline,
    }
}

fn finish_pipeline_arm_after_destination_prep(
    orchestrator: &mut crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
    inputs: &LivePipelineInputs,
) {
    use crate::install_runtime::active_modlist_source_path;
    use crate::install_runtime::auto_build_driver;
    use crate::install_runtime::install_modlist_registration;

    if orchestrator
        .install_screen_state
        .pipeline_arm_error
        .is_some()
    {
        return;
    }
    if let Err(reason) = validate_pipeline_proposal(orchestrator, inputs) {
        set_pipeline_arm_error(orchestrator, &reason);
        return;
    }

    let held_id = match orchestrator.install_screen_state.pipeline_kind {
        PipelineKind::Fork => orchestrator.active_install_modlist_id.clone(),
        PipelineKind::Install => orchestrator.pending_reinstall_id.clone(),
    };

    let early_mint_result = if auto_build_driver::is_share_code_consuming(inputs.workflow) {
        match install_modlist_registration::early_mint_modlist_id(
            orchestrator,
            &inputs.destination,
            held_id.as_deref(),
        ) {
            Ok(result) => result,
            Err(err) => {
                set_pipeline_arm_error(orchestrator, &err);
                return;
            }
        }
    } else {
        None
    };

    if let Some((ref id, _)) = early_mint_result {
        active_modlist_source_path::set_ambient_for_modlist(id);
    }

    match auto_build_driver::prepare_install_dirs_and_maybe_import(
        &mut orchestrator.wizard_state,
        &inputs.destination,
        inputs.game,
        inputs.workflow,
        &inputs.code,
    ) {
        Ok(_) => {
            let settings: crate::settings::model::Step1Settings =
                orchestrator.wizard_state.step1.clone().into();
            crate::install_runtime::flag_policies::apply_flags(
                &mut orchestrator.wizard_state.step1,
                inputs.workflow,
                &settings,
            );
            let mods_archive_folder = orchestrator.wizard_state.step1.mods_archive_folder.clone();
            auto_build_driver::arm_download_archive_policy(
                &mut orchestrator.wizard_state,
                &mods_archive_folder,
            );
            install_modlist_registration::register_and_write_install_start_artifacts(
                orchestrator,
                early_mint_result.as_ref().map(|(id, _)| id.as_str()),
            );
            orchestrator
                .install_screen_state
                .pipeline_flags
                .set_armed(true);
        }
        Err(err) => {
            if let Some((ref id, true)) = early_mint_result {
                install_modlist_registration::rollback_early_minted_entry(orchestrator, id);
            }
            set_pipeline_arm_error(orchestrator, &err);
            tracing::warn!(
                target = "orchestrator",
                "pipeline arm failed: {err} (Downloading stays navigable; surfaced on-screen)"
            );
        }
    }
}

pub(crate) fn set_pipeline_arm_error(
    orchestrator: &mut crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
    msg: &str,
) {
    orchestrator.install_screen_state.pipeline_arm_error = Some(msg.to_string());
    orchestrator.wizard_state.step2.scan_status = format!("Auto Build could not start: {msg}");
    orchestrator.wizard_state.modlist_auto_build_active = false;
    orchestrator
        .wizard_state
        .modlist_auto_build_waiting_for_install = false;
    orchestrator.wizard_state.step5.start_install_requested = false;
    tracing::warn!(
        target = "orchestrator",
        "{msg} (Downloading stays navigable; surfaced on-screen)"
    );
}

pub(crate) fn kick_explicit_resolve_once(
    orchestrator: &mut crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
) {
    kick_explicit_resolve_once_with(
        orchestrator,
        synchronize_install_repository_session,
        |orchestrator| {
            crate::install_runtime::auto_build_driver::drive_explicit_resolve(
                &mut orchestrator.wizard_state,
                &mut orchestrator.step2_update_check_rx,
            );
        },
    );
}

fn synchronize_install_repository_session(orchestrator: &mut OrchestratorApp) -> bool {
    use crate::app::github_release_list::{RepositorySession, synchronize_session};

    let Some(current) =
        RepositorySession::new(std::sync::Arc::clone(&orchestrator.gitlab_auth.session))
    else {
        return false;
    };
    synchronize_session(
        &mut orchestrator.wizard_state.step2,
        &orchestrator.gitlab_auth.session,
    );
    orchestrator
        .wizard_state
        .step2
        .repository_session
        .as_ref()
        .is_some_and(|context| context == &current && !context.has_changed())
}

fn kick_explicit_resolve_once_with(
    orchestrator: &mut OrchestratorApp,
    prepare_session: impl FnOnce(&mut OrchestratorApp) -> bool,
    resolve: impl FnOnce(&mut OrchestratorApp),
) {
    if !orchestrator.install_screen_state.pipeline_flags.armed() {
        return;
    }
    if !guard_pipeline_working_folders(orchestrator) {
        return;
    }
    let flags = orchestrator.install_screen_state.pipeline_flags;
    if !flags.armed()
        || !orchestrator.wizard_state.modlist_auto_build_active
        || orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_some()
        || flags.explicit_resolve_started()
        || !prepare_session(orchestrator)
    {
        return;
    }
    orchestrator
        .install_screen_state
        .pipeline_flags
        .set_explicit_resolve_started(true);
    resolve(orchestrator);
    tracing::info!(
        target = "orchestrator",
        "explicit resolve fired — update-check worker started"
    );
}

fn manual_row_url_host(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let after_scheme = trimmed.split_once("://").map_or(trimmed, |(_, rest)| rest);
    let host = after_scheme.split(['/', '?']).next()?;
    let host = if host
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("www."))
    {
        &host[4..]
    } else {
        host
    };
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

fn manual_row_from_request(request: &ManualDownloadRequest) -> ManualDownloadRow {
    let from = match &request.reason {
        ManualDownloadReason::NoSourceEntry => "no source entry".to_string(),
        ManualDownloadReason::NotAutoResolvable => manual_row_url_host(&request.page_url)
            .unwrap_or_else(|| "source check failed".to_string()),
        ManualDownloadReason::SourceCheckFailed(error) => manual_row_url_host(&request.page_url)
            .map_or_else(
                || format!("source check failed: {error}"),
                |host| format!("{host}\nsource check failed: {error}"),
            ),
    };
    let display_name = request.display_name.trim();
    let label = if display_name.is_empty() {
        request.label.clone()
    } else {
        display_name.to_string()
    };
    ManualDownloadRow {
        tp_file: request.tp_file.clone(),
        label,
        from,
        page_url: request.page_url.clone(),
        status: ManualRowStatus::Waiting,
    }
}

const fn manual_hold_pending(orchestrator: &OrchestratorApp) -> bool {
    orchestrator
        .install_screen_state
        .manual_downloads
        .rows
        .is_empty()
        && !orchestrator
            .wizard_state
            .step2
            .update_selected_manual_downloads
            .is_empty()
}

const fn manual_hold_entry_ready(orchestrator: &OrchestratorApp) -> bool {
    let flags = orchestrator.install_screen_state.pipeline_flags;
    flags.armed()
        && orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_none()
        && flags.explicit_resolve_started()
        && !flags.archives_staged()
        && !orchestrator
            .wizard_state
            .step2
            .update_selected_check_running
}

pub(super) fn enter_manual_hold_once(
    orchestrator: &mut OrchestratorApp,
    inputs: &LivePipelineInputs,
) {
    enter_manual_hold_once_with_poll(orchestrator, inputs, Duration::from_secs(2));
}

fn enter_manual_hold_once_with_poll(
    orchestrator: &mut OrchestratorApp,
    inputs: &LivePipelineInputs,
    poll: Duration,
) -> Option<std::sync::Arc<()>> {
    if !manual_hold_entry_ready(orchestrator) || !manual_hold_pending(orchestrator) {
        return None;
    }
    if !guard_pipeline_working_folders(orchestrator) {
        return None;
    }
    let archive_dir = orchestrator
        .wizard_state
        .step1
        .mods_archive_folder
        .trim()
        .to_string();
    let rows: Vec<ManualDownloadRow> = orchestrator
        .wizard_state
        .step2
        .update_selected_manual_downloads
        .iter()
        .map(manual_row_from_request)
        .collect();
    orchestrator.install_screen_state.manual_downloads.rows = rows;
    orchestrator
        .install_screen_state
        .manual_downloads
        .watched_folder
        .clone_from(&archive_dir);
    let expected =
        crate::registry::share_export::decode_archive_meta(&inputs.code).unwrap_or_default();
    orchestrator
        .install_screen_state
        .expected_archive_meta
        .clone_from(&expected);
    let baseline: Vec<(PathBuf, u64, std::time::SystemTime)> = if archive_dir.is_empty() {
        Vec::new()
    } else {
        std::fs::read_dir(&archive_dir).map_or_else(
            |_| Vec::new(),
            |read_dir| {
                read_dir
                    .flatten()
                    .filter_map(|entry| {
                        let metadata = entry.metadata().ok()?;
                        if !metadata.is_file() {
                            return None;
                        }
                        let modified = metadata.modified().ok()?;
                        Some((entry.path(), metadata.len(), modified))
                    })
                    .collect()
            },
        )
    };
    orchestrator.install_screen_state.manual_downloads.baseline = baseline;
    tracing::info!(
        target = "orchestrator",
        "manual downloads hold entered for {} request(s); watching {archive_dir}",
        orchestrator
            .install_screen_state
            .manual_downloads
            .rows
            .len(),
    );
    if archive_dir.is_empty() {
        return None;
    }
    let wanted_sizes: HashSet<u64> = expected.iter().map(|meta| meta.size).collect();
    let ignored_names: HashSet<String> = orchestrator
        .wizard_state
        .step2
        .update_selected_update_assets
        .iter()
        .map(|asset| crate::app::app_step2_update_download::archive_file_name(asset).to_lowercase())
        .collect();
    let (rx, alive) = manual_download_watcher::start_watch(
        PathBuf::from(&archive_dir),
        wanted_sizes,
        ignored_names,
        poll,
    );
    orchestrator.manual_download_rx = Some(rx);
    Some(alive)
}

fn push_manual_unmatched(manual: &mut ManualDownloadsState, name: String) {
    if !manual.unmatched.contains(&name) {
        manual.unmatched.push(name);
    }
}

fn remove_manual_request_label(step2: &mut Step2State, request: &ManualDownloadRequest) {
    match &request.reason {
        ManualDownloadReason::NotAutoResolvable => {
            step2
                .update_selected_manual_sources
                .retain(|label| label != &request.label);
        }
        ManualDownloadReason::NoSourceEntry => {
            step2
                .update_selected_unknown_sources
                .retain(|label| label != &request.label);
        }
        ManualDownloadReason::SourceCheckFailed(_) => {
            let prefix = format!("{}:", request.label);
            step2
                .update_selected_failed_sources
                .retain(|entry| !entry.starts_with(&prefix));
        }
    }
}

fn decompose_manual_store_name(store_name: &str, tp2_prefix: &str) -> (String, String) {
    let ext = crate::app::app_step2_update_download::archive_extension(store_name);
    let stem = store_name.strip_suffix(ext.as_str()).unwrap_or(store_name);
    let rest = stem
        .strip_prefix(&format!("{tp2_prefix}__"))
        .unwrap_or(stem);
    rest.split_once("__").map_or_else(
        || ("manual".to_string(), rest.to_string()),
        |(source, tag)| (source.to_string(), tag.to_string()),
    )
}

fn guard_manual_placement(
    orchestrator: &mut OrchestratorApp,
    index: usize,
    archive_dir: &Path,
) -> bool {
    if !guard_pipeline_working_folders(orchestrator) {
        if let Some(reason) = orchestrator.install_screen_state.pipeline_arm_error.clone() {
            set_manual_refusal(orchestrator, index, reason);
        }
        return false;
    }
    let mut placement = orchestrator.wizard_state.step1.clone();
    placement.mods_archive_folder = archive_dir.to_string_lossy().into_owned();
    let inputs = LivePipelineInputs::from(orchestrator);
    let valid_placement = crate::app::state_validation::validate_working_folders(&placement)
        .and_then(|()| {
            crate::install_runtime::start_hooks::validate_proposed_destination_working_folders(
                &placement,
                &inputs.destination,
                inputs.game,
            )
        });
    if let Err(reason) = valid_placement {
        set_pipeline_arm_error(orchestrator, &reason);
        set_manual_refusal(orchestrator, index, reason);
        return false;
    }
    true
}

fn apply_manual_match(
    orchestrator: &mut OrchestratorApp,
    index: usize,
    probe_path: &Path,
    archive_dir: &Path,
    result: ProbeMatch,
    expected: &[crate::registry::share_export::ArchiveMeta],
) -> bool {
    if !guard_manual_placement(orchestrator, index, archive_dir) {
        return false;
    }
    let verified = matches!(result, ProbeMatch::Meta { .. });
    let store_name = match result {
        ProbeMatch::Meta { store_name } | ProbeMatch::Tp2 { store_name } => store_name,
    };
    let Some(request) = orchestrator
        .wizard_state
        .step2
        .update_selected_manual_downloads
        .get(index)
        .cloned()
    else {
        return false;
    };
    let Some((placed, existing_verified)) = place_manual_archive(
        orchestrator,
        index,
        probe_path,
        archive_dir,
        &store_name,
        &request,
        expected,
    ) else {
        return false;
    };
    let verified = existing_verified.unwrap_or(verified);
    orchestrator
        .install_screen_state
        .manual_downloads
        .handled
        .push(placed);
    if let Some(row) = orchestrator
        .install_screen_state
        .manual_downloads
        .rows
        .get_mut(index)
    {
        row.status = ManualRowStatus::Found;
    }
    let tp2_prefix = crate::app::app_step2_update_download::tp2_archive_name(&request.tp_file);
    let (source_id, tag) = decompose_manual_store_name(&store_name, &tp2_prefix);
    let dest = archive_dir.join(&store_name);
    let asset = Step2UpdateAsset {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id,
        tag,
        asset_name: store_name,
        asset_url: String::new(),
        installed_source_ref: None,
        resolved_repository: None,
    };
    let step2 = &mut orchestrator.wizard_state.step2;
    step2.record_manual_archive(&asset, verified);
    step2.update_selected_update_assets.push(asset);
    push_downloaded_entry_once(
        &mut orchestrator
            .wizard_state
            .step2
            .update_selected_downloaded_sources,
        &request.label,
        &dest,
    );
    remove_manual_request_label(&mut orchestrator.wizard_state.step2, &request);
    true
}

fn place_manual_archive(
    orchestrator: &mut OrchestratorApp,
    index: usize,
    probe_path: &Path,
    archive_dir: &Path,
    store_name: &str,
    request: &ManualDownloadRequest,
    expected: &[crate::registry::share_export::ArchiveMeta],
) -> Option<(PathBuf, Option<bool>)> {
    if !guard_manual_placement(orchestrator, index, archive_dir) {
        return None;
    }
    let target = archive_dir.join(store_name);
    let placed = if probe_path != target && target.exists() {
        let wanted_sizes: HashSet<u64> = expected.iter().map(|meta| meta.size).collect();
        let existing_match = manual_archive_probe::probe_archive(&target, &wanted_sizes)
            .ok()
            .and_then(|target_probe| {
                manual_archive_probe::match_request(&target_probe, request, expected).ok()
            });
        let Some(existing_match) = existing_match else {
            let file_name = probe_path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("file");
            set_manual_refusal(
                orchestrator,
                index,
                format!("{file_name}: a different file already sits at {store_name}"),
            );
            return None;
        };
        (
            target,
            Some(existing_file_verified(&existing_match, store_name)),
        )
    } else {
        let already_handled = orchestrator
            .install_screen_state
            .manual_downloads
            .handled
            .iter()
            .any(|path| path == probe_path);
        let placement = if already_handled {
            manual_archive_probe::copy_into_store(probe_path, archive_dir, store_name)
        } else {
            manual_archive_probe::place_into_store(probe_path, archive_dir, store_name)
        };
        match placement {
            Ok(path) => (path, None),
            Err(err) => {
                push_manual_unmatched(
                    &mut orchestrator.install_screen_state.manual_downloads,
                    format!("{store_name}: {err}"),
                );
                return None;
            }
        }
    };
    Some(placed)
}

fn existing_file_verified(existing_match: &ProbeMatch, store_name: &str) -> bool {
    matches!(existing_match, ProbeMatch::Meta { store_name: name } if name == store_name)
}

fn find_manual_match(
    orchestrator: &OrchestratorApp,
    probe: &ArchiveProbe,
    requests: &[ManualDownloadRequest],
    expected: &[crate::registry::share_export::ArchiveMeta],
) -> Option<(usize, ProbeMatch)> {
    for (index, row) in orchestrator
        .install_screen_state
        .manual_downloads
        .rows
        .iter()
        .enumerate()
    {
        if !matches!(
            row.status,
            ManualRowStatus::Waiting | ManualRowStatus::Refused(_)
        ) {
            continue;
        }
        let request = requests.get(index)?;
        if let Ok(result) = manual_archive_probe::match_request(probe, request, expected) {
            return Some((index, result));
        }
    }
    None
}

fn handle_manual_candidate(orchestrator: &mut OrchestratorApp, probe: &ArchiveProbe) {
    if !guard_pipeline_working_folders(orchestrator) {
        return;
    }
    if orchestrator
        .install_screen_state
        .manual_downloads
        .handled
        .contains(&probe.path)
    {
        return;
    }
    let requests = orchestrator
        .wizard_state
        .step2
        .update_selected_manual_downloads
        .clone();
    let expected = orchestrator
        .install_screen_state
        .expected_archive_meta
        .clone();
    let archive_dir = PathBuf::from(orchestrator.wizard_state.step1.mods_archive_folder.trim());
    let mut current = probe.clone();
    let mut matched_any = false;
    while let Some((index, result)) =
        find_manual_match(orchestrator, &current, &requests, &expected)
    {
        matched_any = true;
        let store_name = match &result {
            ProbeMatch::Meta { store_name } | ProbeMatch::Tp2 { store_name } => store_name.clone(),
        };
        let placed = apply_manual_match(
            orchestrator,
            index,
            &current.path,
            &archive_dir,
            result,
            &expected,
        );
        if !placed {
            break;
        }
        current.path = archive_dir.join(&store_name);
    }
    if !matched_any && !probe_matches_baseline(orchestrator, probe) {
        push_manual_unmatched(
            &mut orchestrator.install_screen_state.manual_downloads,
            probe.file_name.clone(),
        );
    }
}

fn probe_matches_baseline(orchestrator: &OrchestratorApp, probe: &ArchiveProbe) -> bool {
    let Ok(modified) = std::fs::metadata(&probe.path).and_then(|meta| meta.modified()) else {
        return false;
    };
    orchestrator
        .install_screen_state
        .manual_downloads
        .baseline
        .iter()
        .any(|(path, size, base_modified)| {
            path == &probe.path && *size == probe.size && *base_modified == modified
        })
}

pub(crate) fn drain_manual_download_events(orchestrator: &mut OrchestratorApp) {
    if orchestrator.manual_download_rx.is_none() {
        return;
    }
    if !guard_pipeline_working_folders(orchestrator) {
        orchestrator.manual_download_rx = None;
        return;
    }
    loop {
        let event = match orchestrator.manual_download_rx.as_ref() {
            Some(rx) => rx.try_recv(),
            None => return,
        };
        match event {
            Ok(WatchEvent::Tick) => {}
            Ok(WatchEvent::Candidate(probe)) => handle_manual_candidate(orchestrator, &probe),
            Ok(WatchEvent::Error(msg)) => {
                push_manual_unmatched(&mut orchestrator.install_screen_state.manual_downloads, msg);
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                orchestrator.manual_download_rx = None;
                return;
            }
        }
        let rows = &orchestrator.install_screen_state.manual_downloads.rows;
        if !rows.is_empty() && rows.iter().all(|row| row.status == ManualRowStatus::Found) {
            orchestrator.manual_download_rx = None;
            return;
        }
    }
}

fn set_manual_refusal(orchestrator: &mut OrchestratorApp, index: usize, reason: String) {
    if let Some(row) = orchestrator
        .install_screen_state
        .manual_downloads
        .rows
        .get_mut(index)
    {
        row.status = ManualRowStatus::Refused(reason.clone());
    }
    orchestrator
        .install_screen_state
        .manual_downloads
        .last_refusal = Some(reason);
}

pub(super) fn pick_manual_file(orchestrator: &mut OrchestratorApp, index: usize) {
    pick_manual_file_with(orchestrator, index, || rfd::FileDialog::new().pick_file());
}

fn pick_manual_file_with(
    orchestrator: &mut OrchestratorApp,
    index: usize,
    choose: impl FnOnce() -> Option<PathBuf>,
) {
    if !guard_pipeline_working_folders(orchestrator) {
        if let Some(reason) = orchestrator.install_screen_state.pipeline_arm_error.clone() {
            set_manual_refusal(orchestrator, index, reason);
        }
        return;
    }
    if orchestrator
        .wizard_state
        .step1
        .mods_archive_folder
        .trim()
        .is_empty()
    {
        set_manual_refusal(
            orchestrator,
            index,
            "set your Mods archive folder in Settings \u{2192} Paths first".to_string(),
        );
        return;
    }
    let Some(path) = choose() else {
        return;
    };
    let expected = orchestrator
        .install_screen_state
        .expected_archive_meta
        .clone();
    let wanted_sizes: HashSet<u64> = expected.iter().map(|meta| meta.size).collect();
    let probe = match manual_archive_probe::probe_archive(&path, &wanted_sizes) {
        Ok(probe) => probe,
        Err(err) => {
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("file")
                .to_string();
            set_manual_refusal(orchestrator, index, format!("{name}: {err}"));
            return;
        }
    };
    let Some(request) = orchestrator
        .wizard_state
        .step2
        .update_selected_manual_downloads
        .get(index)
        .cloned()
    else {
        return;
    };
    match manual_archive_probe::match_request(&probe, &request, &expected) {
        Ok(result) => {
            let archive_dir =
                PathBuf::from(orchestrator.wizard_state.step1.mods_archive_folder.trim());
            apply_manual_match(
                orchestrator,
                index,
                &probe.path,
                &archive_dir,
                result,
                &expected,
            );
        }
        Err(refusal) => {
            let reason = match refusal {
                ProbeRefusal::Unsupported => {
                    format!("{}: not a zip, 7z, rar or tar.gz archive", probe.file_name)
                }
                ProbeRefusal::NoTp2 { wanted } => {
                    format!("{}: no {wanted} inside", probe.file_name)
                }
            };
            set_manual_refusal(orchestrator, index, reason);
        }
    }
}

pub(super) fn open_manual_page(orchestrator: &mut OrchestratorApp, index: usize) {
    let Some(url) = orchestrator
        .install_screen_state
        .manual_downloads
        .rows
        .get(index)
        .map(|row| row.page_url.clone())
    else {
        return;
    };
    let target = manual_archive_probe::page_url_to_open(&url);
    if let Err(err) = crate::app::controller::util::open_in_shell(&target) {
        orchestrator
            .notification_manager
            .error(format!("Could not open the page: {err}"));
    }
}

fn confirm_continue_without(orchestrator: &mut OrchestratorApp) {
    if !guard_pipeline_working_folders(orchestrator) {
        return;
    }
    let labels: Vec<String> = orchestrator
        .install_screen_state
        .manual_downloads
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.status != ManualRowStatus::Found)
        .map(|(index, row)| {
            orchestrator
                .wizard_state
                .step2
                .update_selected_manual_downloads
                .get(index)
                .map_or_else(|| row.label.clone(), |request| request.label.clone())
        })
        .collect();
    orchestrator
        .install_screen_state
        .manual_downloads
        .continue_without = true;
    for row in &mut orchestrator.install_screen_state.manual_downloads.rows {
        if row.status != ManualRowStatus::Found {
            row.status = ManualRowStatus::Skipped;
        }
    }
    orchestrator.wizard_state.step2.skipped_manual_downloads = labels;
    orchestrator
        .install_screen_state
        .manual_downloads
        .confirm_open = false;
    orchestrator.manual_download_rx = None;
}

fn manual_continue_without_title(pending: usize) -> String {
    if pending == 1 {
        "Continue without 1 mod?".to_string()
    } else {
        format!("Continue without {pending} mods?")
    }
}

pub(super) fn render_manual_confirm_dialog(
    ui: &egui::Ui,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
) {
    if !orchestrator
        .install_screen_state
        .manual_downloads
        .confirm_open
    {
        return;
    }
    let pending = orchestrator
        .install_screen_state
        .manual_downloads
        .pending_count();
    let labels: Vec<String> = orchestrator
        .install_screen_state
        .manual_downloads
        .rows
        .iter()
        .filter(|row| row.status != ManualRowStatus::Found)
        .map(ManualDownloadRow::shown_label)
        .collect();
    let title = manual_continue_without_title(pending);
    let body = format!(
        "{} will be skipped. The install may fail on anything that depends on them. \
         You'll land on Mods / Components to review the list before installing.",
        labels.join(", ")
    );
    let dialog = ConfirmDialog {
        id_salt: "manual_downloads_continue_without",
        title: &title,
        body: &body,
        confirm_label: "Continue without them",
        cancel_label: "Keep waiting",
        danger: false,
    };
    match confirm_dialog::render(ui.ctx(), palette, &dialog) {
        ConfirmOutcome::Confirmed => confirm_continue_without(orchestrator),
        ConfirmOutcome::Cancelled => {
            orchestrator
                .install_screen_state
                .manual_downloads
                .confirm_open = false;
        }
        ConfirmOutcome::Pending => {}
    }
}

fn install_empty_asset_clean_finish(
    orchestrator: &mut OrchestratorApp,
) -> Option<DownloadingOutcome> {
    if !orchestrator.install_screen_state.pipeline_flags.armed() {
        return None;
    }
    if !guard_pipeline_working_folders(orchestrator) {
        return None;
    }
    if orchestrator
        .install_screen_state
        .manual_downloads
        .manual_hold_active()
    {
        return None;
    }
    let flags = orchestrator.install_screen_state.pipeline_flags;
    if !flags.armed()
        || orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_some()
        || !orchestrator.wizard_state.modlist_auto_build_active
        || !flags.explicit_resolve_started()
        || orchestrator
            .wizard_state
            .step2
            .update_selected_check_running
        || !orchestrator
            .wizard_state
            .step2
            .update_selected_update_assets
            .is_empty()
    {
        return None;
    }
    let continue_without = orchestrator
        .install_screen_state
        .manual_downloads
        .continue_without;
    let skip_count = orchestrator.install_screen_state.skip_indices.len();
    let extracted_count = orchestrator
        .wizard_state
        .step2
        .update_selected_extracted_sources
        .len();
    let archives_observed = extracted_count + skip_count;
    let blocker = crate::app::app_step2_saved_log_flow::unresolved_required_mods_blocker(
        &orchestrator.wizard_state,
    );
    if !continue_without && let Some(reason) = blocker {
        orchestrator.install_screen_state.pipeline_arm_error = Some(reason.clone());
        orchestrator.wizard_state.modlist_auto_build_active = false;
        orchestrator
            .wizard_state
            .modlist_auto_build_waiting_for_install = false;
        tracing::warn!(target = "orchestrator", "{reason}");
        return None;
    }
    let assets_still_empty = orchestrator
        .wizard_state
        .step2
        .update_selected_update_assets
        .is_empty();
    if assets_still_empty && (archives_observed > 0 || !flags.archives_staged()) {
        if continue_without {
            let step2 = &orchestrator.wizard_state.step2;
            let post_extract_scan_running = step2.is_scanning
                || step2.pending_saved_log_apply
                || step2.pending_saved_log_update_preview
                || step2.update_selected_download_running
                || step2.update_selected_extract_running;
            if post_extract_scan_running
                || orchestrator
                    .install_screen_state
                    .manual_downloads
                    .extract_deferred
            {
                return None;
            }
            tracing::info!(
                target = "orchestrator",
                "install path: continue-without with zero assets — routing to workspace"
            );
            return Some(DownloadingOutcome::OpenWorkspace);
        }
        tracing::info!(
            target = "orchestrator",
            "install path: zero assets after resolve — routing to Step 5"
        );
        route_install_to_step5(&mut orchestrator.wizard_state);
    }
    None
}

fn gate_pre_step5_blocker_once(orchestrator: &mut OrchestratorApp) {
    if !orchestrator.install_screen_state.pipeline_flags.armed() {
        return;
    }
    if !guard_pipeline_working_folders(orchestrator) {
        return;
    }
    if orchestrator
        .install_screen_state
        .manual_downloads
        .manual_hold_active()
    {
        return;
    }
    let flags = orchestrator.install_screen_state.pipeline_flags;
    if !flags.armed()
        || !flags.explicit_resolve_started()
        || orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_some()
        || !orchestrator.wizard_state.modlist_auto_build_active
        || orchestrator
            .wizard_state
            .step2
            .update_selected_check_running
        || !flags.archives_ingested()
        || orchestrator.install_screen_state.pre_step5_blocker_checked
    {
        return;
    }
    orchestrator.install_screen_state.pre_step5_blocker_checked = true;
    if orchestrator
        .install_screen_state
        .manual_downloads
        .continue_without
    {
        return;
    }
    if let Some(reason) = crate::app::app_step2_saved_log_flow::unresolved_required_mods_blocker(
        &orchestrator.wizard_state,
    ) {
        orchestrator.install_screen_state.pipeline_arm_error = Some(reason.clone());
        orchestrator.wizard_state.modlist_auto_build_active = false;
        orchestrator
            .wizard_state
            .modlist_auto_build_waiting_for_install = false;
        tracing::warn!(target = "orchestrator", "{reason}");
    }
}

fn toast_version_override_warnings_once(
    orchestrator: &mut crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
) {
    let flags = orchestrator.install_screen_state.pipeline_flags;
    if !flags.explicit_resolve_started()
        || orchestrator
            .wizard_state
            .step2
            .update_selected_check_running
        || flags.override_warnings_toasted()
    {
        return;
    }
    orchestrator
        .install_screen_state
        .pipeline_flags
        .set_override_warnings_toasted(true);
    let warnings = &orchestrator
        .wizard_state
        .step2
        .update_selected_version_override_warnings;
    if warnings.is_empty() {
        return;
    }
    let message = build_version_override_toast(warnings);
    orchestrator.notification_manager.warn_persistent(message);
}

fn build_version_override_toast(warnings: &[String]) -> String {
    let header = "Pinned versions of the following mods not available. Latest will be installed:";
    format!("{header}\n- {}", warnings.join("\n- "))
}

fn route_install_to_step5(state: &mut crate::app::state::WizardState) {
    state.modlist_auto_build_active = false;
    state.modlist_auto_build_waiting_for_install = false;
    state.step2.update_selected_popup_open = false;
    state.step2.update_selected_confirm_latest_fallback_open = false;
    state.step2.mod_download_forks_popup_open = false;
    state.current_step = 4;
    state.step5.start_install_requested = false;
    state.step5.last_status_text = "Auto Build: ready to install".to_string();
}

const fn cache_check_ready(orchestrator: &OrchestratorApp, inputs: &LivePipelineInputs) -> bool {
    !orchestrator
        .install_screen_state
        .pipeline_flags
        .archives_staged()
        && orchestrator.install_screen_state.pipeline_flags.armed()
        && !inputs.destination.is_empty()
        && !orchestrator
            .wizard_state
            .step2
            .update_selected_update_assets
            .is_empty()
}

pub(crate) fn stage_and_kick_archive_skip_once(
    orchestrator: &mut OrchestratorApp,
    inputs: &LivePipelineInputs,
) {
    if !orchestrator.install_screen_state.pipeline_flags.armed()
        || !guard_pipeline_destination(orchestrator, &inputs.destination, inputs.game)
    {
        return;
    }
    if cache_check_ready(orchestrator, inputs) && !manual_hold_pending(orchestrator) {
        orchestrator
            .install_screen_state
            .pipeline_flags
            .set_archives_staged(true);
        orchestrator.wizard_state.step2.clear_archive_resolutions();

        let expected =
            crate::registry::share_export::decode_archive_meta(&inputs.code).unwrap_or_default();
        orchestrator.install_screen_state.pre_skip_assets = orchestrator
            .wizard_state
            .step2
            .update_selected_update_assets
            .clone();

        let by_name: std::collections::HashMap<&str, &crate::registry::share_export::ArchiveMeta> =
            expected.iter().map(|m| (m.name.as_str(), m)).collect();
        let expected_sizes: std::collections::BTreeMap<usize, u64> = orchestrator
            .wizard_state
            .step2
            .update_selected_update_assets
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                let name = crate::app::app_step2_update_download::archive_file_name(a);
                by_name.get(name.as_str()).map(|m| (i, m.size))
            })
            .collect();
        orchestrator.install_screen_state.skipped_mods = Vec::new();
        orchestrator
            .wizard_state
            .step2
            .update_selected_download_bytes
            .clear();
        orchestrator
            .wizard_state
            .step2
            .update_selected_download_done
            .clear();
        orchestrator
            .wizard_state
            .step2
            .update_selected_extract_progress = None;
        orchestrator
            .wizard_state
            .step2
            .update_selected_extract_jobs
            .clear();
        orchestrator.install_screen_state.expected_archive_sizes = expected_sizes;
        orchestrator.install_screen_state.skip_indices = std::collections::HashSet::new();
        orchestrator
            .install_screen_state
            .pipeline_flags
            .set_archive_skip_completed(false);
        orchestrator
            .install_screen_state
            .expected_archive_meta
            .clone_from(&expected);

        let archive_dir_pb =
            std::path::PathBuf::from(orchestrator.wizard_state.step1.mods_archive_folder.trim());
        let input = crate::install_runtime::archive_skip_async::AsyncSkipInput {
            archive_dir: archive_dir_pb,
            assets: orchestrator
                .wizard_state
                .step2
                .update_selected_update_assets
                .clone(),
        };
        let rx = crate::install_runtime::archive_skip_async::start_install_archive_skip(
            input,
            expected,
            inputs.destination.clone(),
        );
        orchestrator.archive_skip_rx = Some(rx);
        tracing::info!(
            target = "orchestrator",
            "async checksum-then-skip pool spawned for {} asset(s); {} \
             baked expected sizes carried forward",
            orchestrator
                .wizard_state
                .step2
                .update_selected_update_assets
                .len(),
            orchestrator
                .install_screen_state
                .expected_archive_sizes
                .len(),
        );
    }
}

pub(crate) fn kick_streaming_downloader_once(orchestrator: &mut OrchestratorApp) {
    use crate::install_runtime::auto_build_driver;

    if !orchestrator.install_screen_state.pipeline_flags.armed() {
        return;
    }
    if !guard_pipeline_working_folders(orchestrator) {
        return;
    }
    if orchestrator.install_screen_state.pipeline_flags.armed()
        && orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_none()
        && auto_build_driver::download_gate_open(&orchestrator.wizard_state)
        && !orchestrator
            .install_screen_state
            .pipeline_flags
            .download_phase_started()
        && orchestrator
            .install_screen_state
            .pipeline_flags
            .archive_skip_completed()
    {
        let mut skip_indices = orchestrator.install_screen_state.skip_indices.clone();
        skip_indices.extend(
            orchestrator
                .wizard_state
                .step2
                .update_selected_update_assets
                .iter()
                .enumerate()
                .filter(|(_, asset)| asset.asset_url.trim().is_empty())
                .map(|(index, _)| index),
        );
        match app_step2_update_download::start_install_archive_download(
            &mut orchestrator.wizard_state,
            &mut orchestrator.step2_update_download_rx,
            &skip_indices,
            &orchestrator.install_screen_state.expected_archive_meta,
        ) {
            Ok(()) => {
                mark_empty_url_assets_as_cache_hits(orchestrator, &mut skip_indices);
                orchestrator
                    .wizard_state
                    .modlist_auto_build_waiting_for_install = true;
                orchestrator
                    .install_screen_state
                    .pipeline_flags
                    .set_download_phase_started(true);
                tracing::info!(
                    target = "orchestrator",
                    "parallel streaming downloader spawned for {} asset(s); \
                 bypasses {} skipped index/indices",
                    orchestrator
                        .wizard_state
                        .step2
                        .update_selected_update_assets
                        .len(),
                    skip_indices.len()
                );
            }
            Err(DownloadRefusal::NothingToDownload) => {
                mark_empty_url_assets_as_cache_hits(orchestrator, &mut skip_indices);
                orchestrator
                    .wizard_state
                    .modlist_auto_build_waiting_for_install = true;
                orchestrator
                    .install_screen_state
                    .pipeline_flags
                    .set_download_phase_started(true);
                tracing::info!(
                    target = "orchestrator",
                    "every asset is already on disk; finishing the download stage at once"
                );
                orchestrator.after_download_finished();
            }
            Err(DownloadRefusal::InvalidWorkingFolders) => {
                let reason = orchestrator.wizard_state.step2.scan_status.clone();
                set_pipeline_arm_error(orchestrator, &reason);
            }
            Err(refusal) => tracing::warn!(
                target = "orchestrator",
                ?refusal,
                "parallel streaming downloader not started"
            ),
        }
    }
}

fn downloaded_entry_already_recorded(sources: &[String], label: &str) -> bool {
    sources.iter().any(|entry| {
        entry
            .split_once(" -> ")
            .is_some_and(|(l, _)| l.trim() == label)
    })
}

fn push_downloaded_entry_once(sources: &mut Vec<String>, label: &str, dest: &Path) {
    if !downloaded_entry_already_recorded(sources, label) {
        sources.push(format!("{label} -> {}", dest.display()));
    }
}

fn mark_empty_url_assets_as_cache_hits(
    orchestrator: &mut OrchestratorApp,
    skip_indices: &mut HashSet<usize>,
) {
    let archive_dir = PathBuf::from(orchestrator.wizard_state.step1.mods_archive_folder.trim());
    for (index, asset) in orchestrator
        .wizard_state
        .step2
        .update_selected_update_assets
        .iter()
        .enumerate()
    {
        if asset.asset_url.trim().is_empty() {
            skip_indices.insert(index);
            let dest = orchestrator
                .wizard_state
                .step2
                .resolved_archive(asset)
                .map_or_else(
                    || archive_dir.join(app_step2_update_download::archive_file_name(asset)),
                    |archive| archive.path.clone(),
                );
            push_downloaded_entry_once(
                &mut orchestrator
                    .wizard_state
                    .step2
                    .update_selected_downloaded_sources,
                &asset.label,
                &dest,
            );
        }
    }
}

fn verify_downloaded_archives_once(orchestrator: &mut OrchestratorApp, destination: &str) {
    if !orchestrator.install_screen_state.pipeline_flags.armed()
        || !guard_pipeline_working_folders(orchestrator)
        || destination.is_empty()
        || orchestrator
            .install_screen_state
            .pipeline_flags
            .archives_verified()
        || !orchestrator
            .install_screen_state
            .pipeline_flags
            .download_phase_started()
        || orchestrator
            .wizard_state
            .step2
            .update_selected_download_running
        || orchestrator
            .install_screen_state
            .manual_downloads
            .manual_hold_active()
    {
        return;
    }
    orchestrator
        .install_screen_state
        .pipeline_flags
        .set_archives_verified(true);
    let expected: std::collections::BTreeMap<_, _> = orchestrator
        .install_screen_state
        .expected_archive_meta
        .iter()
        .map(|meta| (meta.name.as_str(), meta.hash.as_str()))
        .collect();
    let archive_dir = Path::new(orchestrator.wizard_state.step1.mods_archive_folder.trim());
    if archive_dir.as_os_str().is_empty() {
        return;
    }
    let step2 = &mut orchestrator.wizard_state.step2;
    for asset in step2.update_selected_update_assets.clone() {
        if step2.download_asset_failed(&asset) {
            continue;
        }
        let name = app_step2_update_download::archive_file_name(&asset);
        let result = if let Some(selected) = step2.resolved_archive(&asset) {
            if selected.path.is_file() {
                continue;
            }
            Err(format!(
                "selected archive is no longer available: {}",
                selected.path.display()
            ))
        } else {
            if step2.tracks_archive_paths() && !asset.asset_url.trim().is_empty() {
                continue;
            }
            let path = archive_dir.join(&name);
            if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file()) {
                continue;
            }
            archive_store::hash_file(&path)
                .map_err(|error| error.to_string())
                .and_then(|hash| {
                    if let Some(expected) = expected.get(name.as_str())
                        && !hash.eq_ignore_ascii_case(expected)
                    {
                        return Err(format!(
                            "archive hash mismatch (expected {expected}, got {hash})"
                        ));
                    }
                    Ok(archive_store::ResolvedArchive { path, hash })
                })
        };
        match result {
            Ok(archive) => step2.record_resolved_archive(&asset, archive),
            Err(error) => {
                step2.record_download_asset_outcome(&asset, false);
                step2
                    .update_selected_download_failed_sources
                    .push(format!("{}: {error}", asset.label));
            }
        }
    }
}

pub(crate) fn ingest_downloaded_archives_once(
    orchestrator: &mut OrchestratorApp,
    destination: &str,
) {
    if !orchestrator.install_screen_state.pipeline_flags.armed() {
        return;
    }
    let game = crate::registry::model::Game::from_legacy_string(
        &orchestrator.wizard_state.step1.game_install,
    );
    if !guard_pipeline_destination(orchestrator, destination, game)
        || destination.is_empty()
        || orchestrator
            .install_screen_state
            .pipeline_flags
            .archives_ingested()
        || !orchestrator
            .install_screen_state
            .pipeline_flags
            .download_phase_started()
        || orchestrator
            .wizard_state
            .step2
            .update_selected_download_running
        || orchestrator
            .install_screen_state
            .manual_downloads
            .manual_hold_active()
    {
        return;
    }
    verify_downloaded_archives_once(orchestrator, destination);
    let archive_dir = Path::new(orchestrator.wizard_state.step1.mods_archive_folder.trim());
    if archive_dir.as_os_str().is_empty() {
        return;
    }
    let step2 = &orchestrator.wizard_state.step2;
    let assets = &step2.update_selected_update_assets;
    let records = assets.iter().filter_map(|asset| {
        step2.resolved_archive(asset).map(|archive| {
            (
                app_step2_update_download::archive_file_name(asset),
                archive.clone(),
            )
        })
    });
    archive_store::record_resolved_archives(
        archive_dir,
        destination,
        archive_store::ambiguous_archive_names(assets),
        records,
    );
    orchestrator
        .install_screen_state
        .pipeline_flags
        .set_archives_ingested(true);
}

pub(crate) fn build_and_hold_progress(
    orchestrator: &mut crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
) -> DownloadProgress {
    let prior_skipped = orchestrator.install_screen_state.skipped_mods.clone();
    let prior_expected = orchestrator
        .install_screen_state
        .expected_archive_sizes
        .clone();
    let hash_pass_active = orchestrator.install_screen_state.pipeline_flags.armed()
        && !orchestrator
            .install_screen_state
            .pipeline_flags
            .archive_skip_completed();
    let hashed: Option<&std::collections::HashSet<usize>> = if hash_pass_active {
        Some(&orchestrator.install_screen_state.hashed_indices)
    } else {
        None
    };
    let mut progress = DownloadProgress::from_wizard_state_full(
        &orchestrator.wizard_state,
        &prior_skipped,
        &prior_expected,
        hashed,
    );
    let step2 = &orchestrator.wizard_state.step2;
    progress.extract_progress = (step2.update_selected_download_origin
        == DownloadOrigin::InstallPipeline)
        .then_some(step2.update_selected_extract_progress)
        .flatten();
    progress.hash_progress = orchestrator.hash_progress.lock().ok().and_then(|g| *g);

    let hold_prior_grid = progress.rows.is_empty()
        && !orchestrator
            .install_screen_state
            .download_progress
            .rows
            .is_empty()
        && orchestrator.install_screen_state.pipeline_flags.armed()
        && orchestrator
            .install_screen_state
            .pipeline_arm_error
            .is_none()
        && !orchestrator
            .wizard_state
            .step2
            .update_selected_downloaded_sources
            .is_empty();
    if hold_prior_grid {
        orchestrator.install_screen_state.download_progress.clone()
    } else {
        orchestrator.install_screen_state.download_progress = progress.clone();
        progress
    }
}

const fn downloading_middle_height(available_height: f32) -> f32 {
    (available_height - sub_flow_footer::FOOTER_HEIGHT_PX).max(0.0)
}

pub(crate) fn render_chrome(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    copy: DownloadScreenCopy,
    progress: &DownloadProgress,
    arm_error: Option<&str>,
    manual: Option<&mut ManualDownloadsState>,
) -> (bool, PanelAction) {
    let help_page = HelpPage::Downloading {
        manual_downloads: manual.is_some(),
    };
    ui.horizontal_top(|ui| {
        let title_width = (ui.available_width() - 30.0).max(0.0);
        ui.vertical(|ui| {
            ui.set_width(title_width);
            render_screen_title(ui, palette, copy.title, Some(copy.sub));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            help_button::render(ui, palette, help_page);
        });
    });
    ui.add_space(12.0);

    let mut panel_action = PanelAction::None;
    let mut hold_active = false;
    let mut left_action_label = String::new();
    let waiting: Option<String> = manual.as_deref().and_then(|state| {
        (state.manual_hold_active() && (state.extract_deferred || progress.rows.is_empty()))
            .then(|| state.waiting_label())
    });

    let body_h = downloading_middle_height(ui.available_height());
    ui.allocate_ui(egui::vec2(ui.available_width(), body_h), |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(err) = arm_error {
                    render_arm_error_banner(ui, palette, err);
                    ui.add_space(14.0);
                }

                render_overall_progress(ui, palette, copy.hint, progress, waiting.as_deref());
                ui.add_space(14.0);

                (panel_action, hold_active, left_action_label) = manual.as_deref().map_or_else(
                    || (PanelAction::None, false, String::new()),
                    |state| {
                        let panel_action = if state.rows.is_empty() {
                            PanelAction::None
                        } else {
                            let action = manual_downloads_panel::render(
                                ui,
                                palette,
                                state,
                                box_frame(palette),
                                state.last_refusal.as_deref(),
                            );
                            ui.add_space(14.0);
                            action
                        };
                        (
                            panel_action,
                            state.manual_hold_active(),
                            state.continue_label(),
                        )
                    },
                );

                let grid_budget = (ui.available_height() - 8.0).max(140.0);
                render_mod_progress(ui, palette, progress, grid_budget);
            });
    });

    let left_action = if hold_active {
        Some(LeftActionBtn {
            label: &left_action_label,
        })
    } else {
        None
    };

    let footer = sub_flow_footer::render(
        ui,
        palette,
        Some(BackBtn { label: "Cancel" }),
        None::<sub_flow_footer::SecondaryBtn<'_>>,
        None,
        left_action,
        PrimaryBtn {
            label: waiting.as_deref().unwrap_or("Waiting\u{2026}"),
            disabled: true,
        },
    );
    if footer == sub_flow_footer::FooterClick::LeftAction
        && let Some(state) = manual
    {
        state.confirm_open = true;
    }
    (footer == sub_flow_footer::FooterClick::Back, panel_action)
}

fn render_overall_progress(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    hint: Option<&str>,
    progress: &DownloadProgress,
    waiting_headline: Option<&str>,
) {
    box_frame(palette).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            egui::RichText::new("overall progress")
                .size(11.0)
                .family(egui::FontFamily::Name("poppins_medium".into()))
                .color(redesign_text_muted(palette)),
        );
        ui.add_space(6.0);

        let phase = progress.phase();
        let (h_n, h_total) = progress.hash_completed_total();
        let h_pct = progress.hash_overall_pct();
        let dl_total = progress.total();
        let dl_n = progress.downloaded_count();
        let dl_pct = progress.download_overall_pct();
        let (ex_n, ex_total) = progress.extract_completed_total();
        let ex_pct = progress.extract_overall_pct();

        let preparing = progress.is_preparing_install();
        let phase_line = waiting_headline.map_or_else(
            || {
                if preparing {
                    "Preparing to install \u{2026}".to_string()
                } else {
                    let (verb, n, t, p) = match phase {
                        InstallPhase::Hashing => {
                            (InstallPhase::Hashing.verb(), h_n, h_total, h_pct)
                        }
                        InstallPhase::Downloading => {
                            (InstallPhase::Downloading.verb(), dl_n, dl_total, dl_pct)
                        }
                        InstallPhase::Extracting => {
                            (InstallPhase::Extracting.verb(), ex_n, ex_total, ex_pct)
                        }
                    };
                    format!("{verb} \u{2026} {n} / {t} mods \u{00B7} {p}%")
                }
            },
            ToString::to_string,
        );
        ui.label(
            egui::RichText::new(phase_line)
                .size(15.0)
                .family(egui::FontFamily::Name("poppins_medium".into()))
                .color(redesign_text_primary(palette)),
        );
        ui.add_space(8.0);

        phase_bar_row(
            ui,
            palette,
            PhaseBarParams {
                verb: "hash",
                n: h_n,
                total: h_total,
                pct: h_pct,
                frac: f64::from(h_pct) / 100.0,
                active: phase == InstallPhase::Hashing,
            },
        );
        ui.add_space(8.0);
        phase_bar_row(
            ui,
            palette,
            PhaseBarParams {
                verb: "download",
                n: dl_n,
                total: dl_total,
                pct: dl_pct,
                frac: f64::from(dl_pct) / 100.0,
                active: phase == InstallPhase::Downloading,
            },
        );
        ui.add_space(8.0);
        phase_bar_row(
            ui,
            palette,
            PhaseBarParams {
                verb: "extract",
                n: ex_n,
                total: ex_total,
                pct: ex_pct,
                frac: f64::from(ex_pct) / 100.0,
                active: phase == InstallPhase::Extracting && !preparing,
            },
        );

        if let Some(h) = hint {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(h)
                    .size(14.0)
                    .family(egui::FontFamily::Name("poppins_light".into()))
                    .color(redesign_text_faint(palette)),
            );
        }
    });
}

#[derive(Clone, Copy)]
struct PhaseBarParams<'a> {
    verb: &'a str,
    n: usize,
    total: usize,
    pct: u32,
    frac: f64,
    active: bool,
}

fn phase_bar_row(ui: &mut egui::Ui, palette: ThemePalette, p: PhaseBarParams<'_>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (label_rect, _) = ui.allocate_exact_size(egui::vec2(180.0, 18.0), egui::Sense::hover());
        let cap_color = if p.active {
            redesign_text_primary(palette)
        } else {
            redesign_text_faint(palette)
        };
        ui.painter().text(
            egui::pos2(label_rect.left(), label_rect.center().y),
            egui::Align2::LEFT_CENTER,
            format!("{} {} / {} \u{00B7} {}%", p.verb, p.n, p.total, p.pct),
            egui::FontId::new(13.0, egui::FontFamily::Name("poppins_medium".into())),
            cap_color,
        );

        let bar_w = ui.available_width();
        let (track, _) = ui.allocate_exact_size(egui::vec2(bar_w, 14.0), egui::Sense::hover());
        paint_phase_bar(ui, palette, track, p.frac, p.active);
    });
}

fn paint_phase_bar(
    ui: &egui::Ui,
    palette: ThemePalette,
    track: egui::Rect,
    frac: f64,
    active: bool,
) {
    if !ui.is_rect_visible(track) {
        return;
    }
    let painter = ui.painter();
    let radius = egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8);
    painter.rect_filled(track, radius, redesign_input_bg(palette));
    let frac = unit_f32(frac);
    if frac > 0.0 {
        let fill = if active {
            redesign_accent(palette)
        } else {
            redesign_text_faint(palette)
        };
        let fill_rect =
            egui::Rect::from_min_size(track.min, egui::vec2(track.width() * frac, track.height()));
        painter.rect_filled(fill_rect, radius, fill);
    }
    painter.rect_stroke(
        track,
        radius,
        egui::Stroke::new(REDESIGN_BORDER_WIDTH_PX, redesign_border_strong(palette)),
        egui::StrokeKind::Inside,
    );
}

fn render_mod_progress(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    progress: &DownloadProgress,
    max_h: f32,
) {
    box_frame(palette).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            egui::RichText::new("mod progress")
                .size(11.0)
                .family(egui::FontFamily::Name("poppins_medium".into()))
                .color(redesign_text_muted(palette)),
        );
        ui.add_space(8.0);

        let col_gap = 12.0;
        let status_w = 170.0;
        let prog_w = 130.0;
        let flex_total =
            f32::mul_add(col_gap, -3.0, ui.available_width() - status_w - prog_w).max(120.0);
        let mod_w = flex_total * (1.8 / 2.8);
        let src_w = flex_total * (1.0 / 2.8);

        egui::Grid::new("stage_downloading_mod_grid_header")
            .num_columns(4)
            .spacing(egui::vec2(col_gap, 6.0))
            .min_col_width(0.0)
            .show(ui, |ui| {
                grid_header(ui, palette, "mod", mod_w);
                grid_header(ui, palette, "source", src_w);
                grid_header(ui, palette, "status", status_w);
                grid_header(ui, palette, "progress", prog_w);
                ui.end_row();
            });

        if progress.rows.is_empty() {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("no mods queued")
                    .size(13.0)
                    .family(egui::FontFamily::Name("poppins_light".into()))
                    .color(redesign_text_faint(palette)),
            );
            return;
        }

        let scroll_h = (max_h - 64.0).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("stage_downloading_mod_scroll")
            .max_height(scroll_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("stage_downloading_mod_grid")
                    .num_columns(4)
                    .spacing(egui::vec2(col_gap, 6.0))
                    .min_col_width(0.0)
                    .show(ui, |ui| {
                        for row in &progress.rows {
                            render_grid_row(ui, palette, row, mod_w, src_w, status_w, prog_w);
                            ui.end_row();
                        }
                    });
            });
    });
}

fn render_grid_row(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    row: &ModDownloadRow,
    mod_w: f32,
    src_w: f32,
    status_w: f32,
    prog_w: f32,
) {
    let name_color = if row.status.is_queued() {
        redesign_text_faint(palette)
    } else {
        redesign_text_primary(palette)
    };
    sized_label(
        ui,
        mod_w,
        &row.display_name(),
        14.0,
        "poppins_medium",
        name_color,
    );

    sized_label(
        ui,
        src_w,
        &row.source,
        13.0,
        "poppins_light",
        redesign_text_faint(palette),
    );

    let status_color = if row.status.download_complete() {
        redesign_success(palette)
    } else if row.status.is_queued() {
        redesign_text_faint(palette)
    } else {
        redesign_text_primary(palette)
    };
    if row.status.download_complete() {
        check_prose_cell(ui, status_w, "downloaded", status_color);
    } else {
        sized_label(
            ui,
            status_w,
            &row.status.status_text(),
            14.0,
            "poppins_medium",
            status_color,
        );
    }

    let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(prog_w, 14.0), egui::Sense::hover());
    if row.is_indeterminate() {
        paint_indeterminate_bar(ui, palette, bar_rect);
    } else {
        paint_bar(
            ui,
            palette,
            bar_rect,
            f64::from(row.bar_fraction()),
            !row.status.is_queued(),
        );
    }
}

pub(super) fn check_prose_cell(ui: &mut egui::Ui, w: f32, prose: &str, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 18.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let glyph_font = egui::FontId::new(14.0, egui::FontFamily::Name("firacode_nerd".into()));
    let prose_font = egui::FontId::new(14.0, egui::FontFamily::Name("poppins_medium".into()));
    let glyph_galley = painter.layout_no_wrap(CHECK_STAGED.to_string(), glyph_font.clone(), color);
    let gap = 5.0;
    let cy = rect.center().y;
    painter.text(
        egui::pos2(rect.left(), cy),
        egui::Align2::LEFT_CENTER,
        CHECK_STAGED,
        glyph_font,
        color,
    );
    painter.text(
        egui::pos2(rect.left() + glyph_galley.size().x + gap, cy),
        egui::Align2::LEFT_CENTER,
        prose,
        prose_font,
        color,
    );
}

fn grid_header(ui: &mut egui::Ui, palette: ThemePalette, text: &str, w: f32) {
    sized_label(
        ui,
        w,
        text,
        14.0,
        "poppins_light",
        redesign_text_muted(palette),
    );
}

pub(super) fn sized_label(
    ui: &mut egui::Ui,
    w: f32,
    text: &str,
    size: f32,
    family: &'static str,
    color: egui::Color32,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 18.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().text(
            egui::pos2(rect.left(), rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::new(size, egui::FontFamily::Name(family.into())),
            color,
        );
    }
}

fn paint_bar(ui: &egui::Ui, palette: ThemePalette, track: egui::Rect, frac: f64, filled: bool) {
    if !ui.is_rect_visible(track) {
        return;
    }
    let painter = ui.painter();
    let radius = egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8);
    painter.rect_filled(track, radius, redesign_input_bg(palette));
    if filled {
        let frac = unit_f32(frac);
        if frac > 0.0 {
            let fill_rect = egui::Rect::from_min_size(
                track.min,
                egui::vec2(track.width() * frac, track.height()),
            );
            painter.rect_filled(fill_rect, radius, redesign_accent(palette));
        }
    }
    painter.rect_stroke(
        track,
        radius,
        egui::Stroke::new(REDESIGN_BORDER_WIDTH_PX, redesign_border_strong(palette)),
        egui::StrokeKind::Inside,
    );
}

fn paint_indeterminate_bar(ui: &egui::Ui, palette: ThemePalette, track: egui::Rect) {
    if !ui.is_rect_visible(track) {
        return;
    }
    let painter = ui.painter();
    let radius = egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8);
    painter.rect_filled(track, radius, redesign_input_bg(palette));

    let t = f32_from_f64(ui.input(|i| i.time));
    let block = (track.width() * 0.28).max(8.0);
    let travel = (track.width() - block).max(0.0);
    let phase = (t / 1.6).fract();
    let tri = if phase < 0.5 {
        phase * 2.0
    } else {
        phase.mul_add(-2.0, 2.0)
    };
    let x = travel.mul_add(tri, track.left());
    let block_rect = egui::Rect::from_min_size(
        egui::pos2(x, track.top()),
        egui::vec2(block, track.height()),
    );
    painter.rect_filled(block_rect, radius, redesign_accent(palette));

    painter.rect_stroke(
        track,
        radius,
        egui::Stroke::new(REDESIGN_BORDER_WIDTH_PX, redesign_border_strong(palette)),
        egui::StrokeKind::Inside,
    );
}

fn render_arm_error_banner(ui: &mut egui::Ui, palette: ThemePalette, err: &str) {
    egui::Frame::default()
        .fill(redesign_shell_bg(palette))
        .stroke(egui::Stroke::new(
            REDESIGN_BORDER_WIDTH_PX,
            redesign_pill_danger(palette),
        ))
        .corner_radius(egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new("could not start the download")
                    .size(13.0)
                    .family(egui::FontFamily::Name("poppins_bold".into()))
                    .color(redesign_pill_danger(palette)),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(err)
                    .size(13.0)
                    .family(egui::FontFamily::Name("poppins_medium".into()))
                    .color(redesign_text_primary(palette)),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "Click Cancel, fix the import code or destination, and try again.",
                )
                .size(12.0)
                .family(egui::FontFamily::Name("poppins_medium".into()))
                .color(redesign_text_faint(palette)),
            );
        });
}

fn box_frame(palette: ThemePalette) -> egui::Frame {
    egui::Frame::default()
        .fill(redesign_shell_bg(palette))
        .stroke(egui::Stroke::new(
            REDESIGN_BORDER_WIDTH_PX,
            redesign_border_strong(palette),
        ))
        .corner_radius(egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8))
        .inner_margin(egui::Margin::same(14))
}

#[cfg(test)]
mod tests {
    #[test]
    fn existing_file_is_verified_only_by_the_entry_with_its_own_store_name() {
        let meta = |name: &str| super::ProbeMatch::Meta {
            store_name: name.to_string(),
        };
        let tp2_only = super::ProbeMatch::Tp2 {
            store_name: "mod__primary__1.2.zip".to_string(),
        };
        assert!(super::existing_file_verified(
            &meta("mod__primary__v1.2.zip"),
            "mod__primary__v1.2.zip"
        ));
        assert!(!super::existing_file_verified(
            &meta("mod__primary__v1.2.zip"),
            "mod__primary__1.2.zip"
        ));
        assert!(!super::existing_file_verified(
            &tp2_only,
            "mod__primary__1.2.zip"
        ));
    }

    struct WorkingGalleryApp {
        app: OrchestratorApp,
        owner: crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot,
        _ambient_lock: std::sync::MutexGuard<'static, ()>,
    }

    impl std::ops::Deref for WorkingGalleryApp {
        type Target = OrchestratorApp;

        fn deref(&self) -> &Self::Target {
            &self.app
        }
    }

    impl std::ops::DerefMut for WorkingGalleryApp {
        fn deref_mut(&mut self) -> &mut Self::Target {
            &mut self.app
        }
    }

    fn working_gallery_app(tag: &str) -> WorkingGalleryApp {
        let ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let owner =
            crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot::new(tag);
        let mut app = owner.app();
        let root = owner.root.clone();
        let step1 = &mut app.wizard_state.step1;
        step1.global_mods_folder = root.join("global").to_string_lossy().into_owned();
        step1.mods_folder = root.join("effective").to_string_lossy().into_owned();
        step1.mods_archive_folder = root.join("archives").to_string_lossy().into_owned();
        step1.mods_backup_folder = root.join("backup").to_string_lossy().into_owned();
        app.install_screen_state.destination =
            root.join("destination").to_string_lossy().into_owned();
        let code = claim_route_share_code("Guarded list");
        app.install_screen_state.parsed_preview =
            Some(crate::app::modlist_share::preview_modlist_share_code(&code).unwrap());
        app.install_screen_state.import_code = code;
        app.install_screen_state.preview_cached = true;
        WorkingGalleryApp {
            app,
            owner,
            _ambient_lock: ambient_lock,
        }
    }

    fn working_gallery_saved_settings(app: &OrchestratorApp) {
        app.settings_store
            .save(&crate::settings::model::AppSettings {
                step1: app.wizard_state.step1.clone().into(),
                ..Default::default()
            })
            .unwrap();
    }

    #[test]
    fn working_folders_gallery_arm_refuses_clear_and_backup_before_dispatch() {
        use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
        use crate::ui::install::state_install::DestChoice;
        for choice in [DestChoice::Clear, DestChoice::Backup] {
            for conflict in 0..6 {
                let mut app = working_gallery_app("working-gallery-arm-refused");
                working_gallery_saved_settings(&app);
                working_gallery_sentinel(&app, "destination/keep.bin");
                let proposed_mods = Path::new(&app.install_screen_state.destination).join("mods");
                match conflict {
                    0 => {
                        app.wizard_state.step1.global_mods_folder =
                            app.wizard_state.step1.mods_archive_folder.clone();
                    }
                    1 => {
                        app.wizard_state.step1.global_mods_folder =
                            Path::new(&app.wizard_state.step1.mods_archive_folder)
                                .join("nested")
                                .to_string_lossy()
                                .into_owned();
                    }
                    2 => {
                        app.wizard_state.step1.mods_archive_folder =
                            proposed_mods.to_string_lossy().into_owned();
                    }
                    3 => {
                        app.wizard_state.step1.mods_archive_folder =
                            proposed_mods.join("archive").to_string_lossy().into_owned();
                    }
                    4 => {
                        app.wizard_state.step1.mods_backup_folder =
                            proposed_mods.to_string_lossy().into_owned();
                    }
                    _ => {
                        app.wizard_state.step1.mods_backup_folder =
                            proposed_mods.join("backup").to_string_lossy().into_owned();
                    }
                }
                app.install_screen_state.destination_choice = Some(choice);
                let inputs = LivePipelineInputs::from(&app);
                let before = app.owner.snapshot();
                let generation = app.destination_prep_generation;
                let mut calls = 0;

                arm_pipeline_once_with(&mut app, &inputs, |_, _| {
                    calls += 1;
                    CallerRoot::completed_worker()
                });

                assert_eq!(calls, 0);
                assert_eq!(app.destination_prep_generation, generation);
                assert!(app.install_destination_prep_rx.is_none());
                assert!(app.install_screen_state.pipeline_arm_error.is_some());
                assert!(!app.install_screen_state.pipeline_flags.armed());
                assert_eq!(app.owner.snapshot(), before);
            }
        }
    }

    #[test]
    fn working_folders_gallery_arm_valid_siblings_reach_injected_prep_dispatch() {
        use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
        use crate::ui::install::state_install::DestChoice;
        for choice in [DestChoice::Clear, DestChoice::Backup] {
            let mut app = working_gallery_app("working-gallery-arm-valid");
            working_gallery_sentinel(&app, "destination/keep.bin");
            app.install_screen_state.destination_choice = Some(choice);
            let inputs = LivePipelineInputs::from(&app);
            let before = app.owner.snapshot();
            let mut calls = 0;

            arm_pipeline_once_with(&mut app, &inputs, |path, selected| {
                assert_eq!(path, PathBuf::from(&inputs.destination));
                assert_eq!(selected, Some(choice));
                calls += 1;
                CallerRoot::completed_worker()
            });

            assert_eq!(calls, 1);
            assert!(app.install_screen_state.pipeline_arm_error.is_none());
            assert!(app.install_destination_prep_rx.is_some());
            assert_eq!(app.owner.snapshot(), before);
        }
    }

    fn working_gallery_conflict(app: &mut OrchestratorApp) {
        app.wizard_state.step1.mods_archive_folder =
            app.wizard_state.step1.global_mods_folder.clone();
    }

    fn working_gallery_armed(app: &mut OrchestratorApp) {
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.wizard_state.modlist_auto_build_active = true;
        app.wizard_state.step2.update_selected_check_running = false;
    }

    fn working_gallery_sentinel(app: &OrchestratorApp, name: &str) -> PathBuf {
        let path = app.settings_store.path().parent().unwrap().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, name.as_bytes()).unwrap();
        path
    }

    #[test]
    fn working_folders_gallery_finish_refuses_draft_before_owner_and_import_writes() {
        let mut app = working_gallery_app("working-gallery-finish-draft");
        working_gallery_saved_settings(&app);
        let destination = app.install_screen_state.destination.clone();
        app.registry
            .entries
            .push(entry_at("GUARDOWNER", "Owner", &destination));
        app.registry_store.save(&app.registry).unwrap();
        let registry_before = std::fs::read(app.registry_store.path()).unwrap();
        let owner = crate::registry::store_workspace::modlist_data_dir("GUARDOWNER");
        std::fs::create_dir_all(&owner).unwrap();
        let workspace = owner.join("workspace.json");
        std::fs::write(&workspace, b"owned workspace bytes").unwrap();
        let config = working_gallery_sentinel(&app, "import-sentinel.toml");
        let ambient_before = crate::app::mod_downloads::active_modlist_dir();
        working_gallery_conflict(&mut app);
        let draft_before = app.wizard_state.step1.mods_archive_folder.clone();
        let inputs = LivePipelineInputs::from(&app);
        let before = app.owner.snapshot();

        finish_pipeline_arm_after_destination_prep(&mut app, &inputs);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(!app.install_screen_state.pipeline_flags.armed());
        assert_eq!(app.wizard_state.step1.mods_archive_folder, draft_before);
        assert_eq!(
            std::fs::read(app.registry_store.path()).unwrap(),
            registry_before
        );
        assert_eq!(std::fs::read(workspace).unwrap(), b"owned workspace bytes");
        assert_eq!(std::fs::read(config).unwrap(), b"import-sentinel.toml");
        assert_eq!(
            crate::app::mod_downloads::active_modlist_dir(),
            ambient_before
        );
        assert!(app.registry.find("GUARDOWNER").is_some());
        assert!(app.active_install_modlist_id.is_none());
        assert!(app.pending_replaced_entry.is_none());
        assert!(!Path::new(&destination).exists());
        assert_eq!(app.owner.snapshot(), before);
    }

    #[test]
    fn working_folders_gallery_finish_refuses_invalid_saved_context_before_derivation() {
        let mut app = working_gallery_app("working-gallery-finish-saved");
        let mut saved = crate::settings::model::AppSettings {
            step1: app.wizard_state.step1.clone().into(),
            ..Default::default()
        };
        saved
            .step1
            .mods_backup_folder
            .clone_from(&saved.step1.mods_archive_folder);
        std::fs::write(
            app.settings_store.path(),
            serde_json::to_vec(&saved).unwrap(),
        )
        .unwrap();
        let saved_before = std::fs::read(app.settings_store.path()).unwrap();
        let inputs = LivePipelineInputs::from(&app);

        finish_pipeline_arm_after_destination_prep(&mut app, &inputs);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(!app.install_screen_state.pipeline_flags.armed());
        assert_eq!(
            app.registry.entries,
            [] as [crate::registry::model::ModlistEntry; 0]
        );
        assert!(app.active_install_modlist_id.is_none());
        assert!(!Path::new(&inputs.destination).exists());
        assert_eq!(
            std::fs::read(app.settings_store.path()).unwrap(),
            saved_before
        );
    }

    #[test]
    fn working_folders_gallery_finish_preserves_valid_unsaved_archive() {
        let mut app = working_gallery_app("working-gallery-finish-valid-draft");
        working_gallery_saved_settings(&app);
        let saved_before = std::fs::read(app.settings_store.path()).unwrap();
        let archive = app
            .settings_store
            .path()
            .parent()
            .unwrap()
            .join("draft-archive")
            .to_string_lossy()
            .into_owned();
        app.wizard_state
            .step1
            .mods_archive_folder
            .clone_from(&archive);
        let inputs = LivePipelineInputs::from(&app);

        finish_pipeline_arm_after_destination_prep(&mut app, &inputs);

        assert_eq!(app.install_screen_state.pipeline_arm_error, None);
        assert!(app.install_screen_state.pipeline_flags.armed());
        assert_eq!(app.wizard_state.step1.mods_archive_folder, archive);
        assert_eq!(
            std::fs::read(app.settings_store.path()).unwrap(),
            saved_before
        );
        assert!(Path::new(&inputs.destination).join("mods").is_dir());
    }

    #[test]
    fn working_folders_gallery_matching_prep_completion_rechecks_edited_paths() {
        use crate::install_runtime::destination_prep::{
            DestinationPrepReport, DestinationPrepWorker, SkipReason,
        };
        let mut app = working_gallery_app("working-gallery-prep-edited");
        let inputs = LivePipelineInputs::from(&app);
        let flow = install_destination_prep_flow(PipelineKind::Install);
        let token = app.next_destination_prep_token(flow, &inputs.destination, None);
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(Ok(DestinationPrepReport::Skipped {
                reason: SkipReason::Continue,
            }))
            .unwrap();
        let worker =
            DestinationPrepWorker::from_parts_for_test(receiver, std::thread::spawn(|| {}));
        app.install_destination_prep_rx = Some(PendingInstallDestinationPrep {
            token,
            destination: inputs.destination.clone(),
            game: inputs.game,
            workflow: inputs.workflow,
            code: inputs.code.clone(),
            worker,
        });
        working_gallery_conflict(&mut app);

        arm_pipeline_once(&mut app, &inputs);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(app.install_destination_prep_rx.is_none());
        assert!(!app.install_screen_state.pipeline_flags.armed());
        assert_eq!(
            app.registry.entries,
            [] as [crate::registry::model::ModlistEntry; 0]
        );
        assert!(!Path::new(&inputs.destination).exists());
        drop(app);
    }

    #[test]
    fn working_folders_gallery_stage_refuses_before_copy_cache_or_skip_worker() {
        let mut app = working_gallery_app("working-gallery-stage");
        working_gallery_armed(&mut app);
        let asset = test_asset("mod", "");
        let filename = crate::app::app_step2_update_download::archive_file_name(&asset);
        let stored = archive_store::stored_filename(&filename, "fixture-hash");
        working_gallery_sentinel(&app, &format!("archives/{stored}"));
        let cache = working_gallery_sentinel(&app, "archives/.bio-archive-hashcache.json");
        let index = working_gallery_sentinel(&app, "archives/.bio-archive-index.json");
        std::fs::write(
            &index,
            serde_json::to_vec(
                &serde_json::json!({"archives": {(filename.clone()): ["fixture-hash"]}}),
            )
            .unwrap(),
        )
        .unwrap();
        let lock = working_gallery_sentinel(&app, "destination/.bio-install-lock.json");
        std::fs::write(
            lock,
            serde_json::to_vec(
                &serde_json::json!({"resolved": {(filename.clone()): "fixture-hash"}}),
            )
            .unwrap(),
        )
        .unwrap();
        app.wizard_state.step2.update_selected_update_assets = vec![asset];
        app.wizard_state.step1.global_mods_folder =
            app.wizard_state.step1.mods_archive_folder.clone();
        let inputs = LivePipelineInputs::from(&app);
        let before = app.owner.snapshot();

        stage_and_kick_archive_skip_once(&mut app, &inputs);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(!app.install_screen_state.pipeline_flags.archives_staged());
        assert!(app.archive_skip_rx.is_none());
        assert_eq!(
            std::fs::read(cache).unwrap(),
            b"archives/.bio-archive-hashcache.json"
        );
        assert_eq!(app.owner.snapshot(), before);
        assert!(
            !Path::new(&app.wizard_state.step1.mods_archive_folder)
                .join(filename)
                .exists()
        );
        drop(app);
    }

    #[test]
    fn automatic_resolve_restores_imported_gitlab_session_and_retries_when_busy() {
        use crate::app::app_step2_update_check::{
            Step2UpdateCheckRequest, start_step2_update_check_with_worker,
        };
        use crate::app::github_release_list::synchronize_session;

        let mut app = working_gallery_app("automatic-gitlab-session");
        app.gitlab_auth.session = std::sync::Arc::new(crate::app::GitLabSession::default());
        working_gallery_saved_settings(&app);
        let session = std::sync::Arc::clone(&app.gitlab_auth.session);
        synchronize_session(&mut app.wizard_state.step2, &session);
        synchronize_session(&mut app.catalog_screen_state.editor_step2, &session);
        let catalog = app
            .catalog_screen_state
            .editor_step2
            .repository_session
            .clone();
        assert!(app.wizard_state.step2.repository_session.is_some());
        let inputs = LivePipelineInputs::from(&app);
        finish_pipeline_arm_after_destination_prep(&mut app, &inputs);
        assert!(app.install_screen_state.pipeline_flags.armed());
        assert!(app.wizard_state.step2.repository_session.is_none());

        kick_explicit_resolve_once_with(&mut app, |_| false, |_| panic!("busy dispatch"));
        assert!(
            !app.install_screen_state
                .pipeline_flags
                .explicit_resolve_started()
        );
        assert!(app.step2_update_check_rx.is_none());
        kick_explicit_resolve_once_with(&mut app, synchronize_install_repository_session, |app| {
            let request = Step2UpdateCheckRequest {
                provider: Some(crate::app::mod_downloads::RepositoryProvider::GitLab),
                exact_gitlab: Vec::new(),
                gitlab_context: None,
                game_tab: "BGEE".to_string(),
                tp_file: "fixture".to_string(),
                label: "Fixture".to_string(),
                source_id: "fixture".to_string(),
                repo: "fixture/mod".to_string(),
                exact_github: Vec::new(),
                source_url: "https://gitlab.com/fixture/mod".to_string(),
                channel: None,
                tag: None,
                commit: None,
                branch: None,
                release: None,
                asset: None,
                pkg: None,
                requested_version: None,
            };
            start_step2_update_check_with_worker(
                &mut app.wizard_state,
                &mut app.step2_update_check_rx,
                vec![request],
                |requests| {
                    let context = requests[0].gitlab_context.as_ref().unwrap();
                    assert!(context.is_current());
                    assert!(std::sync::Arc::ptr_eq(&context.session, &session));
                    let (_, receiver) = std::sync::mpsc::channel();
                    receiver
                },
            );
        });
        assert!(
            app.install_screen_state
                .pipeline_flags
                .explicit_resolve_started()
        );
        assert!(app.step2_update_check_rx.is_some());
        assert_eq!(
            app.catalog_screen_state.editor_step2.repository_session,
            catalog
        );
        kick_explicit_resolve_once_with(
            &mut app,
            |_| panic!("already started"),
            |_| panic!("duplicate dispatch"),
        );
    }

    #[test]
    fn working_folders_gallery_explicit_resolve_refuses_before_worker_and_flag() {
        let mut app = working_gallery_app("working-gallery-explicit");
        working_gallery_armed(&mut app);
        working_gallery_conflict(&mut app);

        kick_explicit_resolve_once(&mut app);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(
            !app.install_screen_state
                .pipeline_flags
                .explicit_resolve_started()
        );
        assert!(app.step2_update_check_rx.is_none());
        drop(app);
    }

    #[test]
    fn working_folders_gallery_manual_hold_refuses_before_watcher_and_rows() {
        let mut app = working_gallery_app("working-gallery-manual-hold");
        working_gallery_armed(&mut app);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.wizard_state.step2.update_selected_manual_downloads = vec![manual_request("mod")];
        working_gallery_conflict(&mut app);
        let inputs = LivePipelineInputs::from(&app);

        enter_manual_hold_once(&mut app, &inputs);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(app.manual_download_rx.is_none());
        assert_eq!(
            app.install_screen_state.manual_downloads.rows,
            [] as [ManualDownloadRow; 0]
        );
        assert_eq!(app.install_screen_state.manual_downloads.watched_folder, "");
        drop(app);
    }

    fn working_gallery_manual_row(app: &mut OrchestratorApp) {
        let request = manual_request("mod");
        app.install_screen_state.manual_downloads.rows = vec![manual_row_from_request(&request)];
        app.wizard_state.step2.update_selected_manual_downloads = vec![request];
    }

    #[test]
    fn working_folders_gallery_manual_apply_refuses_move_and_copy_after_path_edit() {
        for handled in [false, true] {
            let mut app = working_gallery_app("working-gallery-manual-apply");
            working_gallery_manual_row(&mut app);
            working_gallery_armed(&mut app);
            let selected = working_gallery_sentinel(&app, "picked.zip");
            if handled {
                app.install_screen_state
                    .manual_downloads
                    .handled
                    .push(selected.clone());
            }
            working_gallery_conflict(&mut app);
            let archive = PathBuf::from(&app.wizard_state.step1.mods_archive_folder);

            assert!(!apply_manual_match(
                &mut app,
                0,
                &selected,
                &archive,
                ProbeMatch::Tp2 {
                    store_name: "mod__manual__v1.zip".to_string()
                },
                &[]
            ));

            assert_eq!(std::fs::read(selected).unwrap(), b"picked.zip");
            assert!(!archive.join("mod__manual__v1.zip").exists());
            assert!(
                app.install_screen_state
                    .manual_downloads
                    .last_refusal
                    .is_some()
            );
            assert_eq!(
                app.wizard_state.step2.update_selected_downloaded_sources,
                [] as [String; 0]
            );
            assert_eq!(
                app.wizard_state.step2.update_selected_update_assets,
                [] as [Step2UpdateAsset; 0]
            );
            drop(app);
        }
    }

    #[test]
    fn working_folders_gallery_queued_manual_candidate_refuses_after_path_edit() {
        let mut app = working_gallery_app("working-gallery-manual-queued");
        working_gallery_manual_row(&mut app);
        working_gallery_armed(&mut app);
        let selected = working_gallery_sentinel(&app, "picked.zip");
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(WatchEvent::Candidate(ArchiveProbe {
                path: selected.clone(),
                file_name: "picked.zip".to_string(),
                size: 10,
                hash: None,
                tp2_names: vec!["setup-mod.tp2".to_string()],
                format: crate::install_runtime::manual_archive_probe::ProbeFormat::Zip,
            }))
            .unwrap();
        app.manual_download_rx = Some(receiver);
        working_gallery_conflict(&mut app);

        drain_manual_download_events(&mut app);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(app.manual_download_rx.is_none());
        assert_eq!(std::fs::read(selected).unwrap(), b"picked.zip");
        assert_eq!(
            app.wizard_state.step2.update_selected_downloaded_sources,
            [] as [String; 0]
        );
        assert_eq!(
            app.install_screen_state.manual_downloads.handled,
            [] as [PathBuf; 0]
        );
        drop(app);
    }

    #[test]
    fn working_folders_gallery_picker_refuses_before_chooser_dispatch() {
        let mut app = working_gallery_app("working-gallery-picker");
        working_gallery_manual_row(&mut app);
        working_gallery_armed(&mut app);
        let selected = working_gallery_sentinel(&app, "picked.zip");
        working_gallery_conflict(&mut app);
        let before = app.owner.snapshot();
        let mut calls = 0;

        pick_manual_file_with(&mut app, 0, || {
            calls += 1;
            Some(selected)
        });

        assert_eq!(calls, 0);
        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(
            app.install_screen_state
                .manual_downloads
                .last_refusal
                .is_some()
        );
        assert_eq!(app.owner.snapshot(), before);
    }

    #[test]
    fn working_folders_gallery_picker_valid_siblings_accept_injected_selection() {
        use std::io::Write;
        let mut app = working_gallery_app("working-gallery-picker-valid");
        working_gallery_manual_row(&mut app);
        working_gallery_armed(&mut app);
        let selected = app.owner.root.join("picked.zip");
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&selected).unwrap());
        archive
            .start_file(
                "mod/setup-mod.tp2",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        archive
            .write_all(b"BACKUP ~mod/backup~ AUTHOR ~fixture~")
            .unwrap();
        archive.finish().unwrap();
        let original = std::fs::read(&selected).unwrap();
        let mut calls = 0;

        pick_manual_file_with(&mut app, 0, || {
            calls += 1;
            Some(selected.clone())
        });

        assert_eq!(calls, 1);
        assert!(app.install_screen_state.pipeline_arm_error.is_none());
        assert_eq!(
            app.install_screen_state.manual_downloads.rows[0].status,
            ManualRowStatus::Found
        );
        assert_eq!(
            app.wizard_state.step2.update_selected_update_assets.len(),
            1
        );
        let stored = &app.install_screen_state.manual_downloads.handled[0];
        assert_eq!(std::fs::read(stored).unwrap(), original);
        assert!(!selected.exists());
        drop(app);
    }

    #[test]
    fn working_folders_gallery_manual_apply_rechecks_actual_placement_root() {
        let mut app = working_gallery_app("working-gallery-manual-placement");
        working_gallery_manual_row(&mut app);
        working_gallery_armed(&mut app);
        let selected = working_gallery_sentinel(&app, "picked.zip");
        let supplied_archive = PathBuf::from(&app.wizard_state.step1.global_mods_folder);
        let before = app.owner.snapshot();

        assert!(!apply_manual_match(
            &mut app,
            0,
            &selected,
            &supplied_archive,
            ProbeMatch::Tp2 {
                store_name: "mod__manual__v1.zip".to_string()
            },
            &[]
        ));

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert_eq!(app.owner.snapshot(), before);
        assert_eq!(
            app.wizard_state.step2.update_selected_downloaded_sources,
            [] as [String; 0]
        );
        drop(app);
    }

    fn working_gallery_downloaded(app: &mut OrchestratorApp) -> PathBuf {
        working_gallery_armed(app);
        app.install_screen_state
            .pipeline_flags
            .set_download_phase_started(true);
        let asset = test_asset("mod", "");
        let filename = crate::app::app_step2_update_download::archive_file_name(&asset);
        let archive = Path::new(&app.wizard_state.step1.mods_archive_folder).join(&filename);
        std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
        std::fs::write(&archive, b"wrong hash").unwrap();
        app.wizard_state.step2.update_selected_downloaded_sources =
            vec![format!("mod -> {}", archive.display())];
        app.wizard_state.step2.update_selected_update_assets = vec![asset.clone()];
        app.install_screen_state.pre_skip_assets = vec![asset];
        app.install_screen_state.expected_archive_meta =
            vec![crate::registry::share_export::ArchiveMeta {
                name: filename,
                size: 10,
                hash: "0000000000000000000000000000000000000000000000000000000000000000"
                    .to_string(),
            }];
        archive
    }

    #[test]
    fn working_folders_gallery_verify_refuses_before_mismatch_inspection() {
        let mut app = working_gallery_app("working-gallery-verify");
        let archive = working_gallery_downloaded(&mut app);
        app.wizard_state.step1.mods_backup_folder =
            app.wizard_state.step1.mods_archive_folder.clone();
        let destination = app.install_screen_state.destination.clone();

        verify_downloaded_archives_once(&mut app, &destination);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(!app.install_screen_state.pipeline_flags.archives_verified());
        assert_eq!(std::fs::read(archive).unwrap(), b"wrong hash");
        assert_eq!(
            app.wizard_state.step2.update_selected_failed_sources,
            [] as [String; 0]
        );
        drop(app);
    }

    #[test]
    fn cache_only_install_records_the_resolved_archive_in_place() {
        use crate::app::app_step2_update_extract::Step2UpdateExtractEvent;

        let mut app = working_gallery_app("cache-only-install-archive");
        working_gallery_armed(&mut app);
        app.wizard_state.step1.download_archive = true;
        let asset = test_asset(
            "fixture-cache-only-mod",
            "https://example.invalid/fixture.zip",
        );
        let name = app_step2_update_download::archive_file_name(&asset);
        let archive_dir = PathBuf::from(&app.wizard_state.step1.mods_archive_folder);
        std::fs::create_dir_all(&archive_dir).unwrap();
        let logical = archive_dir.join(&name);
        std::fs::write(&logical, b"verified archive bytes").unwrap();
        let hash = archive_store::hash_file(&logical).unwrap();
        let path = archive_dir.join(archive_store::stored_filename(&name, &hash));
        std::fs::rename(&logical, &path).unwrap();
        app.wizard_state.step2.update_selected_update_assets = vec![asset.clone()];
        app.wizard_state.step2.record_resolved_archive(
            &asset,
            archive_store::ResolvedArchive {
                path: path.clone(),
                hash: hash.clone(),
            },
        );
        app.install_screen_state.skip_indices.insert(0);
        app.install_screen_state
            .pipeline_flags
            .set_archive_skip_completed(true);

        kick_streaming_downloader_once(&mut app);

        if let Some(rx) = app.step2_update_extract_rx.take() {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while !matches!(
                rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .expect("cache-only extraction worker should finish"),
                Step2UpdateExtractEvent::Finished(_)
            ) {}
        }
        assert!(app.step2_update_download_rx.is_none());
        assert!(
            app.install_screen_state
                .pipeline_flags
                .download_phase_started()
        );
        assert!(app.install_screen_state.pipeline_flags.archives_ingested());
        assert_eq!(
            archive_store::InstallArchiveLock::load(&app.install_screen_state.destination)
                .hash_for(&name),
            Some(hash.as_str())
        );
        assert!(
            archive_dir
                .join(archive_store::ARCHIVE_INDEX_FILENAME)
                .is_file()
        );
        assert_eq!(std::fs::read(path).unwrap(), b"verified archive bytes");
        assert!(!logical.exists());
        assert_eq!(std::fs::read_dir(archive_dir).unwrap().count(), 2);
    }

    #[test]
    fn working_folders_gallery_ingest_refuses_before_index_lock_and_archive_writes() {
        let mut app = working_gallery_app("working-gallery-ingest");
        let archive = working_gallery_downloaded(&mut app);
        let index = working_gallery_sentinel(&app, "archives/.bio-archive-index.json");
        let cache = working_gallery_sentinel(&app, "archives/.bio-archive-hashcache.json");
        app.wizard_state.step1.mods_backup_folder =
            app.wizard_state.step1.mods_archive_folder.clone();
        let destination = app.install_screen_state.destination.clone();

        ingest_downloaded_archives_once(&mut app, &destination);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(!app.install_screen_state.pipeline_flags.archives_ingested());
        assert_eq!(std::fs::read(archive).unwrap(), b"wrong hash");
        assert_eq!(
            std::fs::read(index).unwrap(),
            b"archives/.bio-archive-index.json"
        );
        assert_eq!(
            std::fs::read(cache).unwrap(),
            b"archives/.bio-archive-hashcache.json"
        );
        assert!(!Path::new(&destination).exists());
        drop(app);
    }

    #[test]
    fn working_folders_gallery_downloader_refusal_stops_same_frame_followups() {
        let mut app = working_gallery_app("working-gallery-downloader");
        working_gallery_armed(&mut app);
        app.install_screen_state
            .pipeline_flags
            .set_archive_skip_completed(true);
        app.wizard_state.step2.update_selected_update_assets = vec![test_asset("mod", "")];
        working_gallery_conflict(&mut app);
        let destination = app.install_screen_state.destination.clone();
        let current_step = app.wizard_state.current_step;

        kick_streaming_downloader_once(&mut app);
        verify_downloaded_archives_once(&mut app, &destination);
        ingest_downloaded_archives_once(&mut app, &destination);

        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert!(
            !app.install_screen_state
                .pipeline_flags
                .download_phase_started()
        );
        assert!(!app.install_screen_state.pipeline_flags.archives_verified());
        assert!(!app.install_screen_state.pipeline_flags.archives_ingested());
        assert!(app.step2_update_download_rx.is_none());
        assert!(app.step2_update_extract_rx.is_none());
        assert!(!app.wizard_state.modlist_auto_build_waiting_for_install);
        assert_eq!(
            app.wizard_state.step2.update_selected_downloaded_sources,
            [] as [String; 0]
        );
        assert_eq!(app.wizard_state.current_step, current_step);
        assert!(!app.wizard_state.step5.start_install_requested);
        drop(app);
    }

    #[test]
    fn working_folders_gallery_resumed_render_refuses_old_completion_flags() {
        let mut app = working_gallery_app("working-gallery-resumed-render");
        working_gallery_armed(&mut app);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.install_screen_state
            .pipeline_flags
            .set_archive_skip_completed(true);
        app.install_screen_state
            .pipeline_flags
            .set_download_phase_started(true);
        app.install_screen_state
            .pipeline_flags
            .set_archives_verified(true);
        app.install_screen_state
            .pipeline_flags
            .set_archives_ingested(true);
        app.install_screen_state.manual_downloads.continue_without = true;
        working_gallery_conflict(&mut app);
        let step = app.wizard_state.current_step;
        let before = app.owner.snapshot();
        let context = egui::Context::default();
        crate::ui::shared::redesign_fonts::install_redesign_fonts(&context);
        let mut outcome = DownloadingOutcome::Advance;

        context
            .run_ui(egui::RawInput::default(), |root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    outcome = render_live(ui, &mut app, DownloadScreenCopy::INSTALL);
                });
            })
            .drop_without_applying_deltas();

        assert_eq!(outcome, DownloadingOutcome::Stay);
        assert!(app.install_screen_state.pipeline_arm_error.is_some());
        assert_eq!(app.wizard_state.current_step, step);
        assert!(!app.wizard_state.step5.start_install_requested);
        assert!(app.step2_update_extract_rx.is_none());
        assert_eq!(app.owner.snapshot(), before);
    }

    struct AmbientGuard(Option<std::path::PathBuf>);

    impl AmbientGuard {
        fn acquire() -> Self {
            Self(crate::app::mod_downloads::active_modlist_dir())
        }
    }

    impl Drop for AmbientGuard {
        fn drop(&mut self) {
            crate::app::mod_downloads::set_active_modlist_dir(self.0.take());
        }
    }
    use super::*;
    use std::collections::BTreeMap;

    fn row(name: &str, status: ModDownloadStatus) -> ModDownloadRow {
        ModDownloadRow {
            name: name.to_string(),
            tp_file: String::new(),
            source: "src".to_string(),
            status,
            per_byte: None,
            expected_size: None,
        }
    }

    fn row_b(status: ModDownloadStatus, per_byte: Option<(u64, Option<u64>)>) -> ModDownloadRow {
        ModDownloadRow {
            name: "m".to_string(),
            tp_file: String::new(),
            source: "src".to_string(),
            status,
            per_byte,
            expected_size: None,
        }
    }

    fn row_sz(
        status: ModDownloadStatus,
        per_byte: Option<(u64, Option<u64>)>,
        expected_size: Option<u64>,
    ) -> ModDownloadRow {
        ModDownloadRow {
            name: "m".to_string(),
            tp_file: String::new(),
            source: "src".to_string(),
            status,
            per_byte,
            expected_size,
        }
    }

    fn skipped(name: &str, size: Option<u64>) -> SkippedMod {
        SkippedMod {
            name: name.to_string(),
            source: "github".to_string(),
            size,
        }
    }

    #[test]
    fn downloading_middle_height_leaves_room_for_footer() {
        for available in [700.0_f32, 820.0, 900.0] {
            let middle = downloading_middle_height(available);
            assert!((available - middle - sub_flow_footer::FOOTER_HEIGHT_PX).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn status_text_has_no_fabricated_pct_and_unified_downloaded_caption_v3() {
        assert_eq!(ModDownloadStatus::Queued.status_text(), "queued");
        assert_eq!(
            ModDownloadStatus::Hashing.status_text(),
            "checking cache..."
        );
        assert_eq!(ModDownloadStatus::Downloading.status_text(), "downloading");
        assert_eq!(ModDownloadStatus::Extracting.status_text(), "downloaded");
        assert_eq!(ModDownloadStatus::Staged.status_text(), "downloaded");
        assert_eq!(ModDownloadStatus::Skipped.status_text(), "downloaded");
        for s in [
            ModDownloadStatus::Queued,
            ModDownloadStatus::Hashing,
            ModDownloadStatus::Downloading,
            ModDownloadStatus::Extracting,
            ModDownloadStatus::Staged,
            ModDownloadStatus::Skipped,
        ] {
            assert!(
                !s.status_text().contains('%'),
                "no fabricated per-row % in any status caption ({s:?})"
            );
        }
    }

    #[test]
    fn is_done_is_queued_is_skipped_download_complete_are_correct() {
        assert!(ModDownloadStatus::Queued.is_queued());
        assert!(!ModDownloadStatus::Queued.is_done());
        assert!(!ModDownloadStatus::Queued.download_complete());

        assert!(ModDownloadStatus::Staged.is_done());
        assert!(ModDownloadStatus::Staged.download_complete());
        assert!(!ModDownloadStatus::Staged.is_skipped());

        assert!(ModDownloadStatus::Skipped.is_done());
        assert!(ModDownloadStatus::Skipped.download_complete());
        assert!(ModDownloadStatus::Skipped.is_skipped());
        assert!(!ModDownloadStatus::Skipped.is_queued());

        assert!(ModDownloadStatus::Extracting.download_complete());
        assert!(!ModDownloadStatus::Extracting.is_done());
        assert!(!ModDownloadStatus::Downloading.download_complete());
    }

    #[test]
    fn phase_fraction_is_monotonic_with_v3_collapsed_terminals() {
        let queued = ModDownloadStatus::Queued.phase_fraction();
        let hashing = ModDownloadStatus::Hashing.phase_fraction();
        let downloading = ModDownloadStatus::Downloading.phase_fraction();
        let extracting = ModDownloadStatus::Extracting.phase_fraction();
        let staged = ModDownloadStatus::Staged.phase_fraction();
        let skipped = ModDownloadStatus::Skipped.phase_fraction();
        assert!(
            queued < hashing && hashing < downloading,
            "strictly increasing queued < hashing < downloading"
        );
        assert!(
            downloading < extracting,
            "Downloading < Extracting (collapsed terminal)"
        );
        assert!((queued - 0.0).abs() < f32::EPSILON);
        assert!(
            (extracting - 1.0).abs() < f32::EPSILON,
            "Extracting collapses to 1.0"
        );
        assert!(
            (staged - 1.0).abs() < f32::EPSILON,
            "Staged is the fully-satisfied terminal (1.0)"
        );
        assert!(
            (skipped - 1.0).abs() < f32::EPSILON,
            "Skipped is a fully-satisfied terminal (1.0)"
        );
    }

    #[test]
    fn bar_fraction_is_the_whole_byte_fraction_no_band_clamp() {
        let half = row_b(ModDownloadStatus::Downloading, Some((50, Some(100))));
        assert!((half.bar_fraction() - 0.5).abs() < 0.001, "50/100 ⇒ 0.5");

        let almost = row_b(ModDownloadStatus::Downloading, Some((999, Some(1000))));
        assert!(
            almost.bar_fraction() > 0.98,
            "byte-near-complete ⇒ a near-full bar (no 0.64 band-clamp), got {}",
            almost.bar_fraction()
        );

        let full = row_b(ModDownloadStatus::Downloading, Some((1000, Some(1000))));
        assert!((full.bar_fraction() - 1.0).abs() < f32::EPSILON);
        let over = row_b(ModDownloadStatus::Downloading, Some((1200, Some(1000))));
        assert!((over.bar_fraction() - 1.0).abs() < f32::EPSILON);

        let a = row_b(ModDownloadStatus::Downloading, Some((10, Some(100)))).bar_fraction();
        let b = row_b(ModDownloadStatus::Downloading, Some((60, Some(100)))).bar_fraction();
        assert!(b >= a);
    }

    #[test]
    fn bar_fraction_no_content_length_is_indeterminate_not_a_fake_pct() {
        let nub = row_b(ModDownloadStatus::Downloading, Some((123_456, None)));
        assert!(
            (nub.bar_fraction() - ModDownloadStatus::Downloading.phase_fraction()).abs()
                < f32::EPSILON
        );
        assert!(nub.is_indeterminate(), "no Content-Length ⇒ indeterminate");
        let zero = row_b(ModDownloadStatus::Downloading, Some((10, Some(0))));
        assert!(
            (zero.bar_fraction() - ModDownloadStatus::Downloading.phase_fraction()).abs()
                < f32::EPSILON
        );
        assert!(zero.is_indeterminate());
        assert!(!row_b(ModDownloadStatus::Downloading, Some((5, Some(10)))).is_indeterminate());
        assert!(!row_b(ModDownloadStatus::Queued, Some((0, None))).is_indeterminate());
    }

    #[test]
    fn bar_fraction_is_strictly_monotonic_from_zero_no_reverse_nub_jerk() {
        let sz = Some(600_000u64);
        let none_yet = row_sz(ModDownloadStatus::Downloading, None, sz);
        assert!(
            none_yet.bar_fraction().abs() < f32::EPSILON,
            "no bytes yet ⇒ empty bar, NOT a 0.15 nub"
        );
        assert!(
            !none_yet.is_indeterminate(),
            "a baked size ⇒ determinate (a real bytes/size bar), never the marquee"
        );
        let seq: Vec<f32> = [0u64, 65_536, 131_072, 300_000, 599_999, 600_000]
            .iter()
            .map(|&b| {
                row_sz(ModDownloadStatus::Downloading, Some((b, Some(600_000))), sz).bar_fraction()
            })
            .collect();
        for w in seq.windows(2) {
            assert!(w[1] >= w[0], "strictly monotonic from 0: {seq:?}");
        }
        assert!(seq[0].abs() < f32::EPSILON);
        assert!((seq[seq.len() - 1] - 1.0).abs() < 1e-6);
        let cl_only = row_sz(ModDownloadStatus::Downloading, Some((0, Some(1000))), None);
        assert!(cl_only.bar_fraction().abs() < f32::EPSILON);
        assert!(!cl_only.is_indeterminate());
    }

    #[test]
    fn bar_fraction_falls_back_to_phase_when_no_byte_signal() {
        for status in [
            ModDownloadStatus::Queued,
            ModDownloadStatus::Downloading,
            ModDownloadStatus::Extracting,
            ModDownloadStatus::Staged,
            ModDownloadStatus::Skipped,
        ] {
            assert!(
                (row_b(status, None).bar_fraction() - status.phase_fraction()).abs() < f32::EPSILON
            );
        }
        assert!(
            (row_b(ModDownloadStatus::Extracting, Some((100, Some(100)))).bar_fraction()
                - ModDownloadStatus::Extracting.phase_fraction())
            .abs()
                < f32::EPSILON
        );
        assert!(
            (row_b(ModDownloadStatus::Staged, Some((100, Some(100)))).bar_fraction() - 1.0).abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn download_bytes_pair_uses_baked_size_then_content_length() {
        let r = row_sz(
            ModDownloadStatus::Downloading,
            Some((30, Some(999))),
            Some(100),
        );
        assert_eq!(r.download_bytes_pair(), Some((30, 100)));
        let r2 = row_sz(ModDownloadStatus::Downloading, Some((30, Some(120))), None);
        assert_eq!(r2.download_bytes_pair(), Some((30, 120)));
        let r3 = row_sz(ModDownloadStatus::Downloading, Some((30, None)), None);
        assert_eq!(r3.download_bytes_pair(), None);
        let ex = row_sz(ModDownloadStatus::Extracting, None, Some(500));
        assert_eq!(ex.download_bytes_pair(), Some((500, 500)));
        let st = row_sz(ModDownloadStatus::Staged, None, Some(500));
        assert_eq!(st.download_bytes_pair(), Some((500, 500)));
        let sk = row_sz(ModDownloadStatus::Skipped, None, Some(500));
        assert_eq!(sk.download_bytes_pair(), Some((500, 500)));
        let over = row_sz(
            ModDownloadStatus::Downloading,
            Some((700, Some(999))),
            Some(500),
        );
        assert_eq!(over.download_bytes_pair(), Some((500, 500)));
    }

    #[test]
    fn phase_is_downloading_until_all_fetched_then_extracting() {
        let p = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Staged),
                row("b", ModDownloadStatus::Downloading),
            ],
            ..Default::default()
        };
        assert_eq!(p.phase(), InstallPhase::Downloading);
        let p2 = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Staged),
                row("b", ModDownloadStatus::Extracting),
            ],
            ..Default::default()
        };
        assert_eq!(p2.phase(), InstallPhase::Extracting);
        let p3 = DownloadProgress {
            skipped: vec![skipped("x", Some(10))],
            ..Default::default()
        };
        assert_eq!(p3.phase(), InstallPhase::Extracting);
        assert_eq!(
            DownloadProgress::default().phase(),
            InstallPhase::Downloading
        );
    }

    #[test]
    fn download_overall_is_a_true_byte_aggregate_not_n_over_m() {
        let p = DownloadProgress {
            rows: vec![
                row_sz(ModDownloadStatus::Extracting, None, Some(100)),
                row_sz(
                    ModDownloadStatus::Downloading,
                    Some((50, Some(100))),
                    Some(100),
                ),
                row_sz(
                    ModDownloadStatus::Downloading,
                    Some((0, Some(100))),
                    Some(100),
                ),
            ],
            ..Default::default()
        };
        let f = p.download_overall_fraction();
        assert!(
            (f - 0.5).abs() < 0.001,
            "Σbytes÷Σexpected = 150/300 = 0.5, got {f}"
        );
        assert_eq!(p.download_overall_pct(), 50);
    }

    #[test]
    fn fix_1a_pure_count_fallback_when_any_row_lacks_known_size() {
        let p = DownloadProgress {
            rows: vec![
                row_sz(ModDownloadStatus::Staged, None, Some(1000)),
                row_sz(ModDownloadStatus::Staged, None, Some(1000)),
                row_sz(ModDownloadStatus::Staged, None, Some(1000)),
                row_sz(ModDownloadStatus::Downloading, Some((100, None)), None),
            ],
            skipped: vec![skipped("c1", None)],
            ..Default::default()
        };
        assert!(p.any_row_lacks_known_size());
        let f = p.download_overall_fraction();
        assert!(
            (f - 0.8).abs() < 1e-4,
            "pure count = (3 complete + 1 skipped) / (4 rows + 1 skipped) = 0.8, got {f}"
        );
    }

    #[test]
    fn fix_1a_homogeneous_known_size_uses_byte_aggregate() {
        let p = DownloadProgress {
            rows: vec![
                row_sz(ModDownloadStatus::Extracting, None, Some(100)),
                row_sz(
                    ModDownloadStatus::Downloading,
                    Some((50, Some(100))),
                    Some(100),
                ),
                row_sz(ModDownloadStatus::Downloading, Some((25, Some(100))), None),
            ],
            ..Default::default()
        };
        assert!(!p.any_row_lacks_known_size(), "every row has a known size");
        let f = p.download_overall_fraction();
        assert!(
            (f - (175.0_f32 / 300.0)).abs() < 1e-4,
            "byte aggregate = 175/300, got {f}"
        );
    }

    #[test]
    fn fix_1a_all_skipped_is_full_in_both_modes() {
        let p = DownloadProgress {
            skipped: vec![skipped("a", Some(10)), skipped("b", Some(20))],
            ..Default::default()
        };
        assert!(!p.any_row_lacks_known_size());
        assert!((p.download_overall_fraction() - 1.0).abs() < 1e-6);

        let only_unknown_skipped = DownloadProgress {
            skipped: vec![skipped("a", None)],
            ..Default::default()
        };
        assert!(
            only_unknown_skipped.download_overall_fraction().abs() < f32::EPSILON,
            "no rows + skipped-with-no-size ⇒ no determinate bytes (chrome \
 still flips via all_staged / extract-complete)"
        );
    }

    #[test]
    fn fix_1a_partial_skipped_plus_unknown_to_fetch_counts_skipped_complete() {
        let p = DownloadProgress {
            rows: vec![
                row_sz(ModDownloadStatus::Downloading, Some((50, None)), None),
                row_sz(ModDownloadStatus::Queued, None, None),
            ],
            skipped: vec![skipped("c1", Some(1000)), skipped("c2", None)],
            ..Default::default()
        };
        assert!(p.any_row_lacks_known_size());
        let f = p.download_overall_fraction();
        assert!(
            (f - 0.5).abs() < 1e-4,
            "pure count = (0 row-complete + 2 skipped) / (2 + 2) = 0.5, got {f}"
        );
        let p_done = DownloadProgress {
            rows: vec![
                row_sz(ModDownloadStatus::Extracting, Some((50, None)), None),
                row_sz(ModDownloadStatus::Staged, None, None),
            ],
            skipped: vec![skipped("c1", Some(1000)), skipped("c2", None)],
            ..Default::default()
        };
        assert!(p_done.any_row_lacks_known_size());
        assert!((p_done.download_overall_fraction() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn download_overall_climbs_smoothly_with_bytes_and_is_monotonic() {
        let mk = |b0: u64, b1: u64| DownloadProgress {
            rows: vec![
                row_sz(
                    ModDownloadStatus::Downloading,
                    Some((b0, Some(1000))),
                    Some(1000),
                ),
                row_sz(
                    ModDownloadStatus::Downloading,
                    Some((b1, Some(1000))),
                    Some(1000),
                ),
            ],
            ..Default::default()
        };
        let f0 = mk(0, 0).download_overall_fraction();
        let f1 = mk(100, 50).download_overall_fraction();
        let f2 = mk(400, 300).download_overall_fraction();
        let f3 = mk(1000, 1000).download_overall_fraction();
        assert!((f0 - 0.0).abs() < 1e-6);
        assert!(f1 > f0 && f2 > f1 && f3 > f2, "strictly climbing");
        assert!((f3 - 1.0).abs() < 1e-6, "byte-complete ⇒ 1.0");
        assert!(f1 < 0.10 && f2 < 0.40);
    }

    #[test]
    fn download_overall_counts_skipped_mods_complete_so_cached_install_is_honest() {
        let skipped48: Vec<SkippedMod> = (0..48)
            .map(|i| skipped(&format!("c{i}"), Some(1000)))
            .collect();
        let p = DownloadProgress {
            rows: vec![
                row_sz(
                    ModDownloadStatus::Downloading,
                    Some((0, Some(1000))),
                    Some(1000),
                ),
                row_sz(
                    ModDownloadStatus::Downloading,
                    Some((0, Some(1000))),
                    Some(1000),
                ),
                row_sz(ModDownloadStatus::Queued, None, Some(1000)),
            ],
            skipped: skipped48,
            ..Default::default()
        };
        let f = p.download_overall_fraction();
        assert!(
            (f - (48.0_f32 / 51.0_f32)).abs() < 0.001,
            "48 of 51 cached ⇒ ~0.941 (honest, not lurched), got {f}"
        );
        assert_eq!(p.total(), 51);
        assert_eq!(p.downloaded_count(), 48, "the 48 skipped are past download");
    }

    #[test]
    fn download_overall_indeterminate_rows_get_a_count_share_so_it_reaches_one() {
        let mk = |complete: bool| DownloadProgress {
            rows: vec![
                row_sz(ModDownloadStatus::Staged, None, Some(100)),
                row_sz(
                    if complete {
                        ModDownloadStatus::Staged
                    } else {
                        ModDownloadStatus::Downloading
                    },
                    Some((9999, None)),
                    None,
                ),
            ],
            ..Default::default()
        };
        let mid = mk(false).download_overall_fraction();
        assert!(
            (mid - 0.5).abs() < 1e-6,
            "any-lacks-known-size ⇒ pure count = 1/2 = 0.5, got {mid}"
        );
        assert!((mk(true).download_overall_fraction() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn extract_overall_is_separate_zero_until_extract_begins_never_inherits_download() {
        let downloading = DownloadProgress {
            rows: vec![
                row_sz(ModDownloadStatus::Extracting, None, Some(100)),
                row_sz(
                    ModDownloadStatus::Downloading,
                    Some((50, Some(100))),
                    Some(100),
                ),
            ],
            ..Default::default()
        };
        assert!(
            downloading.download_overall_fraction() > 0.0,
            "download is in progress"
        );
        assert!(
            downloading.extract_overall_fraction().abs() < f32::EPSILON,
            "Extract is 0 until the extract phase begins (never inherits Download)"
        );
        assert_eq!(downloading.extract_overall_pct(), 0);

        let extracting = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Staged),
                row("b", ModDownloadStatus::Extracting),
            ],
            ..Default::default()
        };
        assert_eq!(extracting.phase(), InstallPhase::Extracting);
        assert!(
            (extracting.extract_overall_fraction() - 0.5).abs() < 0.001,
            "1 of 2 extracted ⇒ 0.5 (its OWN 0→100, count-granular)"
        );
        let done = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Staged),
                row("b", ModDownloadStatus::Staged),
            ],
            ..Default::default()
        };
        assert!((done.extract_overall_fraction() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn fix_1c_extract_overall_uses_live_snapshot_when_present() {
        let mut p = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Extracting),
                row("b", ModDownloadStatus::Extracting),
            ],
            ..Default::default()
        };
        assert_eq!(p.phase(), InstallPhase::Extracting);
        assert_eq!(p.extract_overall_pct(), 0);
        p.extract_progress = Some((3, 10));
        assert_eq!(
            p.extract_overall_pct(),
            30,
            "live snapshot (3/10) ⇒ 30%, not the count fallback (0/2)"
        );
        assert_eq!(p.extract_completed_total(), (3, 10));
        assert_eq!(p.completed(), 3, "chrome N tracks the live snapshot");
        p.extract_progress = None;
        assert_eq!(p.extract_completed_total(), (0, 2));
        assert_eq!(p.extract_overall_pct(), 0);
    }

    #[test]
    fn fix_1c_extract_snapshot_only_drives_bar_during_extract_phase() {
        let p = DownloadProgress {
            rows: vec![row_sz(
                ModDownloadStatus::Downloading,
                Some((50, Some(100))),
                Some(100),
            )],
            extract_progress: Some((7, 10)),
            ..Default::default()
        };
        assert_eq!(p.phase(), InstallPhase::Downloading);
        assert_eq!(
            p.extract_overall_pct(),
            0,
            "Extract is 0 during Download phase, even with a snapshot present"
        );
    }

    #[test]
    fn extract_starts_at_exactly_zero_even_with_skipped_mods() {
        let p = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Extracting),
                row("b", ModDownloadStatus::Extracting),
            ],
            skipped: vec![skipped("c1", Some(1000)), skipped("c2", Some(2000))],
            ..Default::default()
        };
        assert_eq!(p.phase(), InstallPhase::Extracting);
        assert_eq!(
            p.extract_overall_pct(),
            0,
            "extract MUST start at exactly 0% (skipped mods don't pre-fill it)"
        );
        assert_eq!(p.download_overall_pct(), 100);
        let mut p2 = p;
        p2.rows[0].status = ModDownloadStatus::Staged;
        assert!(
            (p2.extract_overall_fraction() - 0.5).abs() < 0.001,
            "1 of 2 to-fetch extracted ⇒ 0.5 (skipped NOT in the extract denominator)"
        );
        p2.rows[1].status = ModDownloadStatus::Staged;
        assert!((p2.extract_overall_fraction() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn fully_cached_install_extract_phase_is_complete_not_a_stuck_zero() {
        let p = DownloadProgress {
            skipped: vec![skipped("a", Some(10)), skipped("b", Some(20))],
            ..Default::default()
        };
        assert_eq!(p.phase(), InstallPhase::Extracting, "nothing to fetch");
        assert_eq!(p.download_overall_pct(), 100, "all cached ⇒ download done");
        assert_eq!(
            p.extract_overall_pct(),
            100,
            "no extract work ⇒ extract complete (not a stuck 0)"
        );
        assert!(p.all_staged(), "fully-cached ⇒ auto-advance");
    }

    #[test]
    fn extract_never_shows_70_at_51_of_51_downloaded() {
        let p = DownloadProgress {
            rows: (0..51)
                .map(|_| row("m", ModDownloadStatus::Extracting))
                .collect(),
            ..Default::default()
        };
        assert_eq!(p.phase(), InstallPhase::Extracting);
        assert_eq!(
            p.extract_overall_pct(),
            0,
            "0 extracted ⇒ Extract is 0%, never a conflated 70%"
        );
        assert_eq!(p.downloaded_count(), 51);
    }

    #[test]
    fn completed_tracks_the_live_phase_count() {
        let dl = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Extracting),
                row("b", ModDownloadStatus::Downloading),
            ],
            skipped: vec![skipped("s", Some(1))],
            ..Default::default()
        };
        assert_eq!(dl.phase(), InstallPhase::Downloading);
        assert_eq!(
            dl.completed(),
            dl.downloaded_count(),
            "while downloading the N is the download count"
        );
        assert_eq!(dl.downloaded_count(), 2, "1 Extracting + 1 skipped");
        let ex = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Staged),
                row("b", ModDownloadStatus::Extracting),
            ],
            ..Default::default()
        };
        assert_eq!(ex.phase(), InstallPhase::Extracting);
        assert_eq!(ex.completed(), ex.extracted_count());
    }

    #[test]
    fn total_counts_rows_plus_skipped() {
        let p = DownloadProgress {
            rows: vec![row("a", ModDownloadStatus::Queued)],
            skipped: vec![skipped("s1", Some(1)), skipped("s2", None)],
            ..Default::default()
        };
        assert_eq!(p.total(), 3, "1 to-fetch + 2 skipped");
    }

    #[test]
    fn all_staged_only_when_every_fetch_row_truly_staged() {
        let mut p = DownloadProgress {
            rows: vec![
                row("a", ModDownloadStatus::Staged),
                row("b", ModDownloadStatus::Staged),
            ],
            ..Default::default()
        };
        assert!(p.all_staged());
        p.rows[1].status = ModDownloadStatus::Extracting;
        assert!(
            !p.all_staged(),
            "an Extracting row must NOT auto-advance the stage"
        );
        let cached = DownloadProgress {
            skipped: vec![skipped("s", Some(1))],
            ..Default::default()
        };
        assert!(
            cached.all_staged(),
            "fully-cached (no fetch rows) ⇒ all_staged (auto-advance)"
        );
        assert!(!DownloadProgress::default().all_staged());
    }

    #[test]
    fn empty_progress_is_zero_and_not_complete() {
        let p = DownloadProgress::default();
        assert_eq!(p.completed(), 0);
        assert_eq!(p.total(), 0);
        assert_eq!(p.download_overall_pct(), 0);
        assert_eq!(p.extract_overall_pct(), 0);
        assert!(!p.all_staged());
    }

    #[test]
    fn state_bytes_drive_rows_across_rebuild() {
        use crate::app::state::Step2UpdateAsset;
        let mut st = WizardState::default();
        let mk = |label: &str, src: &str| Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".into(),
            tp_file: format!("{label}/{label}.TP2"),
            label: label.into(),
            source_id: src.into(),
            tag: "v1".into(),
            asset_name: format!("{label}.zip"),
            asset_url: format!("http://x/{label}"),
            installed_source_ref: None,
        };
        st.step2.update_selected_update_assets = vec![mk("A", "github"), mk("B", "weasel")];
        st.step2.update_selected_download_running = true;
        st.step2
            .update_selected_download_bytes
            .insert(0, (512, Some(2048)));

        let p = DownloadProgress::from_wizard_state(&st);
        assert_eq!(p.rows[0].name, "A");
        assert_eq!(p.rows[0].per_byte, Some((512, Some(2048))));

        let mut expected = BTreeMap::new();
        expected.insert(0usize, 2048u64);
        let p2 = DownloadProgress::from_wizard_state_full(
            &st,
            &[skipped("CACHED", Some(4096))],
            &expected,
            None,
        );
        assert_eq!(
            p2.rows[0].per_byte,
            Some((512, Some(2048))),
            "the state byte map drives every per-frame row rebuild"
        );
        assert_eq!(
            p2.rows[0].expected_size,
            Some(2048),
            "the share-code expected size is merged onto the row"
        );
        assert_eq!(p2.rows[1].per_byte, None, "asset 1 had no byte event yet");
        assert!(
            p2.skipped.is_empty(),
            ": `skipped` is vestigial; not populated"
        );
        assert!((p2.rows[0].bar_fraction() - 0.25).abs() < 0.001);

        st.step2
            .update_selected_download_bytes
            .insert(0, (1024, Some(2048)));
        let p3 = DownloadProgress::from_wizard_state_full(&st, &[], &expected, None);
        assert!((p3.rows[0].bar_fraction() - 0.5).abs() < 0.001);
    }

    #[test]
    fn from_wizard_state_full_v3_classifies_lifecycle_and_sorts_rows() {
        let mut st = WizardState::default();
        let asset = |label: &str, src: &str| crate::app::state::Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: format!("{label}/{label}.TP2"),
            label: label.to_string(),
            source_id: src.to_string(),
            tag: "v1".to_string(),
            asset_name: format!("{label}.zip"),
            asset_url: format!("https://x/{label}.zip"),
            installed_source_ref: None,
        };
        st.step2.update_selected_update_assets = vec![
            asset("EET", "github:eet"),
            asset("cdtweaks", "github:cdt"),
            asset("stratagems", "github:scs"),
            asset("spell_rev", "weasel:sr"),
        ];
        st.step2.update_selected_downloaded_sources = vec![
            "EET -> C:/a/EET.zip".to_string(),
            "cdtweaks -> C:/a/cdt.zip".to_string(),
        ];
        st.step2.update_selected_extracted_sources = vec!["EET -> C:/m/EET".to_string()];
        st.step2.update_selected_download_running = true;
        st.step2
            .update_selected_download_bytes
            .insert(3, (10, Some(100)));

        let sk = vec![skipped("ALREADY_HERE", Some(7777))];
        let p = DownloadProgress::from_wizard_state_full(&st, &sk, &BTreeMap::new(), None);
        assert_eq!(p.rows.len(), 4);
        let statuses: Vec<_> = p.rows.iter().map(|r| r.status).collect();
        let names: Vec<_> = p.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(statuses[0], ModDownloadStatus::Downloading);
        assert_eq!(names[0], "spell_rev", "the in-flight row sits on top");
        assert_eq!(statuses[1], ModDownloadStatus::Queued);
        assert_eq!(names[1], "stratagems", "a row with no bytes yet is queued");
        assert!(statuses[2..].iter().all(|s| s.download_complete()));
        assert_eq!(
            p.skipped.len(),
            0,
            "v3: skipped is not populated by from_wizard_state_full"
        );
        assert_eq!(p.total(), 4, "4 rows (no phantom skipped row)");
    }

    #[test]
    fn failed_row_leaves_downloading_the_frame_its_done_lands() {
        let mut st = WizardState::default();
        let asset = |label: &str| crate::app::state::Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: format!("{label}/{label}.TP2"),
            label: label.to_string(),
            source_id: "github".to_string(),
            tag: "v1".to_string(),
            asset_name: format!("{label}.zip"),
            asset_url: format!("https://x/{label}.zip"),
            installed_source_ref: None,
        };
        st.step2.update_selected_update_assets = vec![asset("failed"), asset("streaming")];
        st.step2.update_selected_download_running = true;
        st.step2
            .update_selected_download_bytes
            .insert(0, (100, Some(100)));
        st.step2.update_selected_download_done.insert(0);
        st.step2
            .update_selected_download_failed_sources
            .push("failed: HTTP 404".to_string());
        st.step2
            .update_selected_download_bytes
            .insert(1, (10, Some(100)));

        let p = DownloadProgress::from_wizard_state_full(&st, &[], &BTreeMap::new(), None);
        let rows: Vec<_> = p.rows.iter().map(|r| (r.name.as_str(), r.status)).collect();
        assert_eq!(
            rows,
            vec![
                ("streaming", ModDownloadStatus::Downloading),
                ("failed", ModDownloadStatus::Queued),
            ]
        );
    }

    #[test]
    fn hashing_classification_drives_hashing_status_while_hash_pass_alive() {
        let mut st = WizardState::default();
        let asset = |label: &str| crate::app::state::Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: format!("{label}/{label}.TP2"),
            label: label.to_string(),
            source_id: "github".to_string(),
            tag: "v1".to_string(),
            asset_name: format!("{label}.zip"),
            asset_url: format!("https://x/{label}.zip"),
            installed_source_ref: None,
        };
        st.step2.update_selected_update_assets =
            vec![asset("A"), asset("B"), asset("C"), asset("D")];
        st.step2.update_selected_download_running = false;

        let mut hashed = std::collections::HashSet::new();
        hashed.insert(0usize);
        hashed.insert(2usize);
        let p = DownloadProgress::from_wizard_state_full(&st, &[], &BTreeMap::new(), Some(&hashed));
        assert_eq!(p.rows.len(), 4);
        let hashing_labels: Vec<&str> = p
            .rows
            .iter()
            .filter(|r| r.status == ModDownloadStatus::Hashing)
            .map(|r| r.name.as_str())
            .collect();
        let queued_labels: Vec<&str> = p
            .rows
            .iter()
            .filter(|r| r.status == ModDownloadStatus::Queued)
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(
            hashing_labels,
            vec!["B", "D"],
            "indices NOT in hashed_indices are in-flight Hashing"
        );
        assert_eq!(
            queued_labels,
            vec!["A", "C"],
            "indices in hashed_indices that are not yet downloaded show as Queued"
        );
        assert_eq!(p.phase(), InstallPhase::Hashing);
    }

    #[test]
    fn hashing_classification_off_after_pass_completes_no_more_hashing_rows() {
        let mut st = WizardState::default();
        let asset = |label: &str| crate::app::state::Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: format!("{label}/{label}.TP2"),
            label: label.to_string(),
            source_id: "github".to_string(),
            tag: "v1".to_string(),
            asset_name: format!("{label}.zip"),
            asset_url: format!("https://x/{label}.zip"),
            installed_source_ref: None,
        };
        st.step2.update_selected_update_assets = vec![asset("A"), asset("B")];
        st.step2.update_selected_download_running = false;
        let p = DownloadProgress::from_wizard_state_full(&st, &[], &BTreeMap::new(), None);
        assert!(
            p.rows
                .iter()
                .all(|r| r.status != ModDownloadStatus::Hashing),
            "after the hash pass finishes the classifier must not produce Hashing rows"
        );
    }

    #[test]
    fn install_copy_is_spec_4_3_verbatim() {
        let c = DownloadScreenCopy::INSTALL;
        assert_eq!(c.title, "Downloading & extracting");
        assert_eq!(
            c.sub,
            "fetching mod archives \u{2014} install starts automatically when ready"
        );
        assert_eq!(
            c.hint,
            Some("after download: install runs without further prompts (no review step)")
        );
    }

    #[test]
    fn render_outcome_chassis_stay_until_all_staged() {
        let mut st = WizardState::default();
        let asset = crate::app::state::Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".into(),
            tp_file: "A/A.TP2".into(),
            label: "A".into(),
            source_id: "gh".into(),
            tag: "v1".into(),
            asset_name: "A.zip".into(),
            asset_url: "http://x/A".into(),
            installed_source_ref: None,
        };
        st.step2.update_selected_update_assets = vec![asset];
        let p = DownloadProgress::from_wizard_state(&st);
        assert!(!p.all_staged());
    }

    #[test]
    fn install_phase_verbs() {
        assert_eq!(InstallPhase::Downloading.verb(), "Downloading");
        assert_eq!(InstallPhase::Extracting.verb(), "Extracting");
        assert_eq!(InstallPhase::default(), InstallPhase::Downloading);
    }

    #[test]
    fn build_version_override_toast_single_entry() {
        let warnings = vec!["ISNF (6.5.5 -> 6.5.6)".to_string()];
        let msg = build_version_override_toast(&warnings);
        assert_eq!(
            msg,
            "Pinned versions of the following mods not available. Latest will be installed:\n- ISNF (6.5.5 -> 6.5.6)"
        );
    }

    #[test]
    fn pipeline_kind_picks_the_destination_prep_flow() {
        assert_eq!(
            install_destination_prep_flow(PipelineKind::Install),
            DestinationPrepFlow::InstallPipeline
        );
        assert_eq!(
            install_destination_prep_flow(PipelineKind::Fork),
            DestinationPrepFlow::CreateForkDownload
        );
    }

    #[test]
    fn build_version_override_toast_multiple_entries() {
        let warnings = vec![
            "ISNF (6.5.5 -> 6.5.6)".to_string(),
            "OtherMod (v0.3 -> v1.0)".to_string(),
        ];
        let msg = build_version_override_toast(&warnings);
        assert_eq!(
            msg,
            "Pinned versions of the following mods not available. Latest will be installed:\n- ISNF (6.5.5 -> 6.5.6)\n- OtherMod (v0.3 -> v1.0)"
        );
    }

    struct ClaimRouteDestGuard(std::path::PathBuf);

    impl ClaimRouteDestGuard {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("bio_claim_route_{tag}_{}", std::process::id()));
            Self(path)
        }

        fn as_string(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for ClaimRouteDestGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn claim_route_share_payload(name: &str) -> String {
        format!(
            r#"{{
                "format_version": 1,
                "game_install": "BGEE",
                "install_mode": "start_from_scratch",
                "weidu_logs": {{ "bgee": "~MOD/MOD.TP2~ #0 #0 // A component" }},
                "name": "{name}"
            }}"#
        )
    }

    fn claim_route_share_code(name: &str) -> String {
        crate::app::modlist_share::encode_share_payload_text(&claim_route_share_payload(name))
            .expect("mint code")
    }

    fn entry_at(id: &str, name: &str, dest: &str) -> crate::registry::model::ModlistEntry {
        crate::registry::model::ModlistEntry {
            id: id.to_string(),
            name: name.to_string(),
            game: crate::registry::model::Game::EET,
            destination_folder: dest.to_string(),
            state: crate::registry::model::ModlistState::Installed,
            ..Default::default()
        }
    }

    fn arm_with_code(
        app: &mut crate::ui::orchestrator::orchestrator_app::OrchestratorApp,
        dest: &str,
        name: &str,
        workflow: crate::install_runtime::flag_policies::InstallWorkflow,
    ) {
        let code = claim_route_share_code(name);
        let preview = crate::app::modlist_share::preview_modlist_share_code(&code)
            .expect("share code decodes");
        app.install_screen_state.destination = dest.to_string();
        app.install_screen_state.import_code = code;
        app.install_screen_state.parsed_preview = Some(preview);
        app.install_screen_state.preview_cached = true;
        app.install_screen_state.destination_choice =
            Some(crate::ui::install::state_install::DestChoice::Clear);
        let inputs = LivePipelineInputs::from_workflow(app, workflow);
        finish_pipeline_arm_after_destination_prep(app, &inputs);
    }

    #[test]
    fn gallery_install_into_an_owned_folder_replaces_that_list() {
        let _ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient_guard = AmbientGuard::acquire();
        let dest = ClaimRouteDestGuard::new("gallery-replace");
        let dest_s = dest.as_string();
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "claim-gallery-replace",
            );
        assert_eq!(app.wizard_state.step1.bgee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.bg2ee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_pre_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_new_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.mods_folder.len(), 0);

        app.registry
            .entries
            .push(entry_at("OLD", "OLD name", &dest_s));
        app.install_screen_state.pipeline_kind = PipelineKind::Install;

        let old_data_dir = crate::registry::store_workspace::modlist_data_dir("OLD");
        std::fs::create_dir_all(&old_data_dir).expect("seed OLD data dir");
        assert!(old_data_dir.is_dir());

        arm_with_code(
            &mut app,
            &dest_s,
            "New name",
            crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
        );

        assert_eq!(app.install_screen_state.pipeline_arm_error, None);
        let at_dest: Vec<_> = app
            .registry
            .entries
            .iter()
            .filter(|e| e.destination_folder.trim() == dest_s)
            .collect();
        assert_eq!(
            at_dest.len(),
            1,
            "exactly one entry now owns the destination"
        );
        assert_eq!(at_dest[0].name, "New name");
        assert_ne!(at_dest[0].id, "OLD");
        assert!(app.registry.find("OLD").is_none());
        assert!(app.pending_replaced_entry.is_none());
        assert_eq!(
            app.active_install_modlist_id.as_deref(),
            Some(at_dest[0].id.as_str())
        );
        assert!(!old_data_dir.is_dir(), "OLD's data dir is gone");
    }

    #[test]
    fn fork_route_adopts_the_fork_it_minted() {
        let _ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient_guard = AmbientGuard::acquire();
        let dest = ClaimRouteDestGuard::new("fork-adopt");
        let dest_s = dest.as_string();
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "claim-fork-adopt",
            );
        assert_eq!(app.wizard_state.step1.bgee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.bg2ee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_pre_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_new_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.mods_folder.len(), 0);

        app.registry
            .entries
            .push(entry_at("FORK", "My fork", &dest_s));
        app.active_install_modlist_id = Some("FORK".to_string());
        app.install_screen_state.pipeline_kind = PipelineKind::Fork;

        arm_with_code(
            &mut app,
            &dest_s,
            "Parent",
            crate::install_runtime::flag_policies::InstallWorkflow::ForkAndModify,
        );

        assert_eq!(app.install_screen_state.pipeline_arm_error, None);
        assert_eq!(app.registry.entries.len(), 1);
        assert_eq!(
            app.registry.find("FORK").expect("FORK still present").name,
            "My fork"
        );
        assert_eq!(app.active_install_modlist_id.as_deref(), Some("FORK"));
        assert!(app.pending_replaced_entry.is_none());
    }

    #[test]
    fn reinstall_route_adopts_the_reinstalled_list() {
        let _ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient_guard = AmbientGuard::acquire();
        let dest = ClaimRouteDestGuard::new("reinstall-adopt");
        let dest_s = dest.as_string();
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "claim-reinstall-adopt",
            );
        assert_eq!(app.wizard_state.step1.bgee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.bg2ee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_pre_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_new_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.mods_folder.len(), 0);

        app.registry
            .entries
            .push(entry_at("RE", "RE name", &dest_s));
        app.pending_reinstall_id = Some("RE".to_string());
        app.install_screen_state.pipeline_kind = PipelineKind::Install;

        arm_with_code(
            &mut app,
            &dest_s,
            "Ignored",
            crate::install_runtime::flag_policies::InstallWorkflow::Reinstall,
        );

        assert_eq!(app.install_screen_state.pipeline_arm_error, None);
        assert_eq!(app.registry.entries.len(), 1);
        assert_eq!(
            app.registry.find("RE").expect("RE still present").name,
            "RE name"
        );
        assert_eq!(app.active_install_modlist_id.as_deref(), Some("RE"));
    }

    #[test]
    fn arming_into_a_folder_another_install_is_using_is_refused() {
        let _ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient_guard = AmbientGuard::acquire();
        let dest = ClaimRouteDestGuard::new("busy-refused");
        let dest_s = dest.as_string();
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "claim-busy-refused",
            );
        assert_eq!(app.wizard_state.step1.bgee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.bg2ee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_pre_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_new_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.mods_folder.len(), 0);

        app.registry
            .entries
            .push(entry_at("BUSY", "Busy List", &dest_s));
        app.active_install_modlist_id = Some("BUSY".to_string());
        app.install_screen_state.pipeline_kind = PipelineKind::Install;
        app.pending_reinstall_id = None;

        arm_with_code(
            &mut app,
            &dest_s,
            "New name",
            crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
        );

        let err = app
            .install_screen_state
            .pipeline_arm_error
            .as_deref()
            .expect("arm error");
        assert!(
            err.contains("is installing into this folder right now"),
            "got {err:?}"
        );
        assert_eq!(app.registry.entries.len(), 1);
        assert!(app.registry.find("BUSY").is_some());
        assert!(app.pending_replaced_entry.is_none());
    }

    #[test]
    fn arming_with_no_preview_on_an_owned_folder_is_refused_and_both_lists_survive() {
        let _ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root =
            crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot::new(
                "claim-noprev-refused",
            );
        let dest_s = root.root.join("destination").to_string_lossy().into_owned();
        let mut app = root.app();
        assert_eq!(app.wizard_state.step1.bgee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.bg2ee_game_folder.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_pre_dir.len(), 0);
        assert_eq!(app.wizard_state.step1.eet_new_dir.len(), 0);

        app.registry
            .entries
            .push(entry_at("OLD", "OLD name", &dest_s));
        app.install_screen_state.destination = dest_s.clone();
        app.install_screen_state.parsed_preview = None;
        app.install_screen_state.import_code = claim_route_share_code("No preview");
        app.install_screen_state.destination_choice =
            Some(crate::ui::install::state_install::DestChoice::Clear);
        app.install_screen_state.pipeline_kind = PipelineKind::Install;

        let inputs = LivePipelineInputs::from_workflow(
            &app,
            crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
        );
        finish_pipeline_arm_after_destination_prep(&mut app, &inputs);

        let err = app
            .install_screen_state
            .pipeline_arm_error
            .as_deref()
            .expect("arm error");
        assert!(err.contains("could not be replaced"), "got {err:?}");
        let old = app.registry.find("OLD").expect("OLD still present");
        assert_eq!(old.destination_folder, dest_s);
    }

    struct ManualDlTempRoot {
        path: std::path::PathBuf,
    }

    impl ManualDlTempRoot {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "bio_manualdl_{}_{}_{tag}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for ManualDlTempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn test_asset(label: &str, url: &str) -> Step2UpdateAsset {
        Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: format!("{label}/setup-{label}.tp2"),
            label: label.to_string(),
            source_id: "github".to_string(),
            tag: "v1".to_string(),
            asset_name: format!("{label}.zip"),
            asset_url: url.to_string(),
            installed_source_ref: None,
        }
    }

    fn manual_request(label: &str) -> ManualDownloadRequest {
        ManualDownloadRequest {
            game_tab: "BGEE".to_string(),
            tp_file: format!("{label}/setup-{label}.tp2"),
            label: label.to_string(),
            source_id: String::new(),
            page_url: "https://www.nexusmods.com/baldursgate2ee/mods/1".to_string(),
            reason: ManualDownloadReason::NotAutoResolvable,
            aliases: Vec::new(),
            display_name: String::new(),
        }
    }

    #[test]
    fn cache_check_fires_while_manual_row_waits() {
        let root = ManualDlTempRoot::new("cache-beside-hold");
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-cache-beside-hold",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.wizard_state.step2.update_selected_check_running = false;
        app.wizard_state.step1.mods_archive_folder =
            root.path.join("archives").to_string_lossy().into_owned();
        app.wizard_state.step2.update_selected_update_assets =
            vec![test_asset("ModA", "https://example.com/a.zip")];
        app.wizard_state.step2.update_selected_manual_downloads = vec![manual_request("Ascension")];
        let inputs = LivePipelineInputs {
            destination: "C:/dest".to_string(),
            game: crate::registry::model::Game::BGEE,
            workflow: crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
            code: String::new(),
        };

        let alive = enter_manual_hold_once_with_poll(&mut app, &inputs, Duration::from_millis(20));
        stage_and_kick_archive_skip_once(&mut app, &inputs);

        assert!(
            app.install_screen_state
                .manual_downloads
                .manual_hold_active(),
            "the manual hold is still active"
        );
        assert!(
            app.install_screen_state.pipeline_flags.archives_staged(),
            "the cache check fires on the same frame a manual row is still waiting"
        );
        app.manual_download_rx = None;
        if let Some(alive) = alive {
            manual_download_watcher::wait_for_thread_exit(&alive);
        }
    }

    #[test]
    fn panel_reads_the_extract_counter_only_for_a_pipeline_origin_run() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-panel-extract-origin",
            );
        app.wizard_state.step2.update_selected_update_assets =
            vec![test_asset("ModA", "https://example.com/a.zip")];
        app.wizard_state.step2.update_selected_extract_progress = Some((11, 11));

        app.wizard_state.step2.update_selected_download_origin = DownloadOrigin::Workspace;
        assert_eq!(
            build_and_hold_progress(&mut app).extract_progress,
            None,
            "a drawer fetch's counter never reaches the install panel"
        );

        app.wizard_state.step2.update_selected_download_origin = DownloadOrigin::InstallPipeline;
        assert_eq!(
            build_and_hold_progress(&mut app).extract_progress,
            Some((11, 11))
        );
    }

    #[test]
    fn cache_check_kick_clears_stale_download_bytes_from_a_previous_run() {
        let root = ManualDlTempRoot::new("cache-clears-stale-bytes");
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-cache-clears-stale-bytes",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.wizard_state.step1.mods_archive_folder =
            root.path.join("archives").to_string_lossy().into_owned();
        app.wizard_state.step2.update_selected_update_assets =
            vec![test_asset("ModA", "https://example.com/a.zip")];
        app.wizard_state
            .step2
            .update_selected_download_bytes
            .insert(0, (50, Some(50)));
        app.wizard_state
            .step2
            .update_selected_download_done
            .insert(0);
        app.wizard_state.step2.update_selected_extract_progress = Some((11, 11));
        app.wizard_state
            .step2
            .update_selected_extract_jobs
            .entry("moda".to_string())
            .or_default()
            .done = 1;
        let inputs = LivePipelineInputs {
            destination: "C:/dest".to_string(),
            game: crate::registry::model::Game::BGEE,
            workflow: crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
            code: String::new(),
        };

        stage_and_kick_archive_skip_once(&mut app, &inputs);

        assert_eq!(
            app.wizard_state.step2.update_selected_extract_progress,
            None
        );
        assert!(
            app.wizard_state
                .step2
                .update_selected_extract_jobs
                .is_empty()
        );
        assert_eq!(build_and_hold_progress(&mut app).extract_progress, None);
        assert!(
            app.wizard_state
                .step2
                .update_selected_download_bytes
                .is_empty(),
            "a re-armed run starts with no bytes from the previous run"
        );
        assert!(
            app.wizard_state
                .step2
                .update_selected_download_done
                .is_empty()
        );
        let rows = DownloadProgress::from_wizard_state(&app.wizard_state).rows;
        assert_eq!(rows[0].per_byte, None);
        app.archive_skip_rx = None;
    }

    #[test]
    fn no_requests_never_enters_hold() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-no-requests",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.wizard_state.step2.update_selected_update_assets =
            vec![test_asset("ModA", "https://example.com/a.zip")];
        let inputs = LivePipelineInputs {
            destination: "C:/dest".to_string(),
            game: crate::registry::model::Game::BGEE,
            workflow: crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
            code: String::new(),
        };

        enter_manual_hold_once(&mut app, &inputs);
        assert_eq!(app.install_screen_state.manual_downloads.rows.len(), 0);
        assert!(app.manual_download_rx.is_none());

        stage_and_kick_archive_skip_once(&mut app, &inputs);
        assert!(
            app.install_screen_state.pipeline_flags.archives_staged(),
            "the cache-check kick still fires on the same frame when there are no manual requests"
        );
    }

    #[test]
    fn all_manual_list_enters_hold_without_assets() {
        let root = ManualDlTempRoot::new("all-manual");
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-all-manual",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.wizard_state.step2.update_selected_check_running = false;
        app.wizard_state.step1.mods_archive_folder =
            root.path.join("archives").to_string_lossy().into_owned();
        app.wizard_state.step2.update_selected_manual_downloads = vec![manual_request("Ascension")];
        let inputs = LivePipelineInputs {
            destination: "C:/dest".to_string(),
            game: crate::registry::model::Game::BGEE,
            workflow: crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
            code: String::new(),
        };

        let alive = enter_manual_hold_once_with_poll(&mut app, &inputs, Duration::from_millis(20));
        assert_eq!(app.install_screen_state.manual_downloads.rows.len(), 1);
        assert!(
            app.install_screen_state
                .manual_downloads
                .manual_hold_active()
        );
        assert!(app.manual_download_rx.is_some());
        assert!(install_empty_asset_clean_finish(&mut app).is_none());
        assert!(app.install_screen_state.pipeline_arm_error.is_none());
        app.manual_download_rx = None;
        if let Some(alive) = alive {
            manual_download_watcher::wait_for_thread_exit(&alive);
        }
    }

    #[test]
    fn baseline_files_are_matched_but_never_listed_unmatched() {
        let root = ManualDlTempRoot::new("baseline");
        let archive_dir = root.path.join("archives");
        std::fs::create_dir_all(&archive_dir).unwrap();
        let preexisting = archive_dir.join("setup-ascension__manual__2.1.zip");
        std::fs::write(&preexisting, b"content").unwrap();

        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-baseline",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.wizard_state.step1.mods_archive_folder = archive_dir.to_string_lossy().into_owned();
        app.wizard_state.step2.update_selected_manual_downloads = vec![manual_request("Ascension")];
        let inputs = LivePipelineInputs {
            destination: "C:/dest".to_string(),
            game: crate::registry::model::Game::BGEE,
            workflow: crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
            code: String::new(),
        };

        let alive = enter_manual_hold_once_with_poll(&mut app, &inputs, Duration::from_millis(20));
        assert!(
            app.install_screen_state
                .manual_downloads
                .baseline
                .iter()
                .any(|(path, _, _)| path == &preexisting),
            "the archive present before the hold started is recorded as baseline"
        );
        app.manual_download_rx = None;
        if let Some(alive) = alive {
            manual_download_watcher::wait_for_thread_exit(&alive);
        }

        let probe = ArchiveProbe {
            path: preexisting,
            file_name: "notes.txt".to_string(),
            size: 7,
            hash: None,
            tp2_names: Vec::new(),
            format: manual_archive_probe::ProbeFormat::Unsupported,
        };
        handle_manual_candidate(&mut app, &probe);

        assert!(
            app.install_screen_state
                .manual_downloads
                .unmatched
                .is_empty(),
            "a pre-existing archive that matches nothing must not flood the unmatched list"
        );
    }

    #[test]
    fn file_overwritten_over_baseline_is_reported() {
        let root = ManualDlTempRoot::new("baseline-overwritten");
        let archive_dir = root.path.join("archives");
        std::fs::create_dir_all(&archive_dir).unwrap();
        let preexisting = archive_dir.join("setup-ascension__manual__2.1.zip");
        std::fs::write(&preexisting, b"content").unwrap();

        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-baseline-overwritten",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.wizard_state.step1.mods_archive_folder = archive_dir.to_string_lossy().into_owned();
        app.wizard_state.step2.update_selected_manual_downloads = vec![manual_request("Ascension")];
        let inputs = LivePipelineInputs {
            destination: "C:/dest".to_string(),
            game: crate::registry::model::Game::BGEE,
            workflow: crate::install_runtime::flag_policies::InstallWorkflow::PasteAndInstall,
            code: String::new(),
        };

        let alive = enter_manual_hold_once_with_poll(&mut app, &inputs, Duration::from_millis(20));
        app.manual_download_rx = None;
        if let Some(alive) = alive {
            manual_download_watcher::wait_for_thread_exit(&alive);
        }

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&preexisting, b"different content, longer").unwrap();
        let metadata = std::fs::metadata(&preexisting).unwrap();

        let probe = ArchiveProbe {
            path: preexisting,
            file_name: "notes.txt".to_string(),
            size: metadata.len(),
            hash: None,
            tp2_names: Vec::new(),
            format: manual_archive_probe::ProbeFormat::Unsupported,
        };
        handle_manual_candidate(&mut app, &probe);

        assert_eq!(
            app.install_screen_state.manual_downloads.unmatched,
            vec!["notes.txt".to_string()],
            "a file saved over a pre-existing baseline name must be reported once it changes"
        );
    }

    #[test]
    fn one_archive_satisfies_both_eet_rows() {
        let root = ManualDlTempRoot::new("eet-dup");
        let dropped = root.path.join("Ascension-v2.1.zip");
        std::fs::write(&dropped, b"content").unwrap();
        let archive_dir = root.path.join("archives");

        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-eet-dup",
            );
        let mut first_tab_request = manual_request("Ascension");
        first_tab_request.game_tab = "BGEE".to_string();
        let mut second_tab_request = manual_request("Ascension");
        second_tab_request.game_tab = "BG2EE".to_string();
        app.wizard_state.step2.update_selected_manual_downloads =
            vec![first_tab_request, second_tab_request];
        app.wizard_state.step1.mods_archive_folder = archive_dir.to_string_lossy().into_owned();
        app.install_screen_state.manual_downloads.rows = vec![
            ManualDownloadRow {
                tp_file: String::new(),
                label: "Ascension".to_string(),
                from: "nexusmods.com".to_string(),
                page_url: String::new(),
                status: ManualRowStatus::Waiting,
            },
            ManualDownloadRow {
                tp_file: String::new(),
                label: "Ascension".to_string(),
                from: "nexusmods.com".to_string(),
                page_url: String::new(),
                status: ManualRowStatus::Waiting,
            },
        ];

        let probe = ArchiveProbe {
            path: dropped.clone(),
            file_name: "Ascension-v2.1.zip".to_string(),
            size: std::fs::metadata(&dropped).unwrap().len(),
            hash: None,
            tp2_names: vec!["setup-ascension.tp2".to_string()],
            format: manual_archive_probe::ProbeFormat::Zip,
        };
        handle_manual_candidate(&mut app, &probe);

        assert_eq!(
            app.install_screen_state.manual_downloads.rows[0].status,
            ManualRowStatus::Found
        );
        assert_eq!(
            app.install_screen_state.manual_downloads.rows[1].status,
            ManualRowStatus::Found
        );
        assert_eq!(
            app.wizard_state.step2.update_selected_update_assets.len(),
            2,
            "one landed archive satisfies both EET-duplicate rows"
        );
        assert!(!dropped.exists());
        assert!(
            archive_dir
                .join("setup-ascension__manual__2.1.zip")
                .exists()
        );
    }

    #[test]
    fn second_store_name_copies_instead_of_renaming() {
        let root = ManualDlTempRoot::new("second-store");
        let dropped = root.path.join("EETpack.zip");
        std::fs::write(&dropped, b"content").unwrap();
        let archive_dir = root.path.join("archives");

        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-second-store",
            );
        app.wizard_state.step2.update_selected_manual_downloads =
            vec![manual_request("eet"), manual_request("eet_end")];
        app.wizard_state.step1.mods_archive_folder = archive_dir.to_string_lossy().into_owned();
        app.install_screen_state.manual_downloads.rows = vec![
            ManualDownloadRow {
                tp_file: String::new(),
                label: "eet".to_string(),
                from: "nexusmods.com".to_string(),
                page_url: String::new(),
                status: ManualRowStatus::Waiting,
            },
            ManualDownloadRow {
                tp_file: String::new(),
                label: "eet_end".to_string(),
                from: "nexusmods.com".to_string(),
                page_url: String::new(),
                status: ManualRowStatus::Waiting,
            },
        ];

        let probe = ArchiveProbe {
            path: dropped.clone(),
            file_name: "EETpack.zip".to_string(),
            size: std::fs::metadata(&dropped).unwrap().len(),
            hash: None,
            tp2_names: vec!["setup-eet.tp2".to_string(), "setup-eet_end.tp2".to_string()],
            format: manual_archive_probe::ProbeFormat::Zip,
        };
        handle_manual_candidate(&mut app, &probe);

        assert_eq!(
            app.install_screen_state.manual_downloads.rows[0].status,
            ManualRowStatus::Found
        );
        assert_eq!(
            app.install_screen_state.manual_downloads.rows[1].status,
            ManualRowStatus::Found
        );
        let first_target = archive_dir.join("setup-eet__manual__manual.zip");
        let second_target = archive_dir.join("setup-eet_end__manual__manual.zip");
        assert!(
            first_target.exists(),
            "the first row's placed file must still exist after a second row claims a different store name"
        );
        assert!(second_target.exists());
    }

    #[test]
    fn existing_store_file_is_verified_before_acceptance() {
        let root = ManualDlTempRoot::new("verify-existing");
        let archive_dir = root.path.join("archives");
        std::fs::create_dir_all(&archive_dir).unwrap();
        let store_name = "setup-ascension__manual__manual.zip";
        let existing_target = archive_dir.join(store_name);
        std::fs::write(&existing_target, b"not a zip").unwrap();
        let landed = root.path.join("Ascension.zip");
        std::fs::write(&landed, b"also not a zip").unwrap();

        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-verify-existing",
            );
        app.wizard_state.step2.update_selected_manual_downloads = vec![manual_request("Ascension")];
        app.install_screen_state.manual_downloads.rows = vec![ManualDownloadRow {
            tp_file: String::new(),
            label: "Ascension".to_string(),
            from: "nexusmods.com".to_string(),
            page_url: "https://www.nexusmods.com/baldursgate2ee/mods/1".to_string(),
            status: ManualRowStatus::Waiting,
        }];

        let placed = apply_manual_match(
            &mut app,
            0,
            &landed,
            &archive_dir,
            ProbeMatch::Tp2 {
                store_name: store_name.to_string(),
            },
            &[],
        );

        assert!(!placed);
        match &app.install_screen_state.manual_downloads.rows[0].status {
            ManualRowStatus::Refused(reason) => {
                assert!(
                    reason.contains("a different file already sits at"),
                    "got {reason:?}"
                );
            }
            other => panic!("expected Refused, got {other:?}"),
        }
        assert!(landed.exists(), "the landed file must be left untouched");
        assert_eq!(
            std::fs::read(&existing_target).unwrap(),
            b"not a zip",
            "the existing store file must be left untouched"
        );
    }

    #[test]
    fn blank_archive_folder_refuses_pick() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-blank-folder",
            );
        app.wizard_state.step1.mods_archive_folder = "   ".to_string();
        app.install_screen_state.manual_downloads.rows = vec![ManualDownloadRow {
            tp_file: String::new(),
            label: "Ascension".to_string(),
            from: "nexusmods.com".to_string(),
            page_url: "https://www.nexusmods.com/baldursgate2ee/mods/1".to_string(),
            status: ManualRowStatus::Waiting,
        }];

        pick_manual_file(&mut app, 0);

        match &app.install_screen_state.manual_downloads.rows[0].status {
            ManualRowStatus::Refused(reason) => {
                assert!(
                    reason.contains("set your Mods archive folder in Settings"),
                    "got {reason:?}"
                );
            }
            other => panic!("expected Refused, got {other:?}"),
        }
    }

    #[test]
    fn found_row_appends_empty_url_asset_and_clears_bucket() {
        let root = ManualDlTempRoot::new("found");
        let dropped = root.path.join("Ascension-v2.1.zip");
        std::fs::write(&dropped, b"content").unwrap();
        let archive_dir = root.path.join("archives");

        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-found",
            );
        let request = manual_request("Ascension");
        app.wizard_state.step2.update_selected_manual_downloads = vec![request];
        app.wizard_state.step2.update_selected_manual_sources = vec!["Ascension".to_string()];
        app.install_screen_state.manual_downloads.rows = vec![ManualDownloadRow {
            tp_file: String::new(),
            label: "Ascension".to_string(),
            from: "nexusmods.com".to_string(),
            page_url: "https://www.nexusmods.com/baldursgate2ee/mods/1".to_string(),
            status: ManualRowStatus::Waiting,
        }];

        apply_manual_match(
            &mut app,
            0,
            &dropped,
            &archive_dir,
            ProbeMatch::Tp2 {
                store_name: "setup-ascension__manual__2.1.zip".to_string(),
            },
            &[],
        );

        assert_eq!(
            app.install_screen_state.manual_downloads.rows[0].status,
            ManualRowStatus::Found
        );
        assert_eq!(
            app.wizard_state.step2.update_selected_update_assets.len(),
            1
        );
        let asset = &app.wizard_state.step2.update_selected_update_assets[0];
        assert_eq!(asset.asset_url, "");
        assert_eq!(asset.asset_name, "setup-ascension__manual__2.1.zip");
        assert_eq!(asset.source_id, "manual");
        assert_eq!(asset.tag, "2.1");
        assert!(
            !app.wizard_state
                .step2
                .update_selected_manual_sources
                .contains(&"Ascension".to_string())
        );
        assert!(
            app.install_screen_state
                .manual_downloads
                .handled
                .contains(&archive_dir.join("setup-ascension__manual__2.1.zip"))
        );
    }

    #[test]
    fn continue_without_records_the_lists_own_label() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-skip-label",
            );
        let mut request = manual_request("WL_HOUSERULES");
        request.display_name = "House Rules".to_string();
        app.install_screen_state.manual_downloads.rows = vec![manual_row_from_request(&request)];
        app.wizard_state.step2.update_selected_manual_downloads = vec![request];

        confirm_continue_without(&mut app);

        assert_eq!(
            app.install_screen_state.manual_downloads.rows[0].label,
            "House Rules"
        );
        assert_eq!(
            app.wizard_state.step2.skipped_manual_downloads,
            vec!["WL_HOUSERULES".to_string()],
            "the workspace toast names the mod the way the list does"
        );
    }

    #[test]
    fn found_row_records_download_once() {
        let root = ManualDlTempRoot::new("found-once");
        let dropped = root.path.join("Ascension-v2.1.zip");
        std::fs::write(&dropped, b"content").unwrap();
        let archive_dir = root.path.join("archives");

        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-found-once",
            );
        let request = manual_request("Ascension");
        app.wizard_state.step2.update_selected_manual_downloads = vec![request];
        app.wizard_state.step2.update_selected_manual_sources = vec!["Ascension".to_string()];
        app.install_screen_state.manual_downloads.rows = vec![ManualDownloadRow {
            tp_file: String::new(),
            label: "Ascension".to_string(),
            from: "nexusmods.com".to_string(),
            page_url: "https://www.nexusmods.com/baldursgate2ee/mods/1".to_string(),
            status: ManualRowStatus::Waiting,
        }];

        apply_manual_match(
            &mut app,
            0,
            &dropped,
            &archive_dir,
            ProbeMatch::Tp2 {
                store_name: "setup-ascension__manual__2.1.zip".to_string(),
            },
            &[],
        );

        assert_eq!(
            app.wizard_state
                .step2
                .update_selected_downloaded_sources
                .len(),
            1,
            "the found archive is recorded as downloaded exactly once"
        );
        assert!(
            app.wizard_state.step2.update_selected_downloaded_sources[0]
                .starts_with("Ascension -> ")
        );

        let mut skip_indices = std::collections::HashSet::new();
        mark_empty_url_assets_as_cache_hits(&mut app, &mut skip_indices);

        assert_eq!(
            app.wizard_state
                .step2
                .update_selected_downloaded_sources
                .len(),
            1,
            "the empty-URL pass does not record the same label twice"
        );
        assert!(
            skip_indices.contains(&0),
            "the found asset's index is skipped"
        );
    }

    #[test]
    fn empty_url_assets_join_skip_indices() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-skip-indices",
            );
        app.wizard_state.step2.update_selected_update_assets = vec![
            test_asset("ModA", "https://example.com/a.zip"),
            test_asset("ModB", ""),
        ];
        let mut skip_indices = std::collections::HashSet::new();

        mark_empty_url_assets_as_cache_hits(&mut app, &mut skip_indices);

        assert!(!skip_indices.contains(&0));
        assert!(skip_indices.contains(&1));
        assert_eq!(
            app.wizard_state
                .step2
                .update_selected_downloaded_sources
                .len(),
            1
        );
        assert!(
            app.wizard_state.step2.update_selected_downloaded_sources[0].starts_with("ModB -> ")
        );
    }

    #[test]
    fn continue_without_bypasses_blockers() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-continue-without",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.install_screen_state
            .pipeline_flags
            .set_archives_ingested(true);
        app.wizard_state.modlist_auto_build_active = true;
        app.wizard_state.step2.update_selected_manual_sources = vec!["Ascension".to_string()];
        app.install_screen_state.manual_downloads.continue_without = true;

        gate_pre_step5_blocker_once(&mut app);

        assert!(app.install_screen_state.pipeline_arm_error.is_none());
        assert!(app.install_screen_state.pre_step5_blocker_checked);
        assert!(app.wizard_state.modlist_auto_build_active);
    }

    #[test]
    fn open_workspace_outcome_when_continue_without_and_no_assets() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-open-workspace",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.wizard_state.modlist_auto_build_active = true;
        app.install_screen_state.manual_downloads.continue_without = true;

        let outcome = install_empty_asset_clean_finish(&mut app);

        assert_eq!(outcome, Some(DownloadingOutcome::OpenWorkspace));
    }

    #[test]
    fn open_workspace_outcome_waits_out_the_post_extract_scan() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-open-workspace-scanning",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.wizard_state.modlist_auto_build_active = true;
        app.install_screen_state.manual_downloads.continue_without = true;
        app.wizard_state.step2.is_scanning = true;

        let outcome = install_empty_asset_clean_finish(&mut app);

        assert_eq!(
            outcome, None,
            "the workspace must not open while the post-extract scan is still running"
        );
    }

    #[test]
    fn ingest_waits_for_manual_hold() {
        let mut app = working_gallery_app("manualdl-ingest-waits");
        working_gallery_armed(&mut app);
        let destination = app.install_screen_state.destination.clone();
        let asset = test_asset("Ascension", "");
        let archive = Path::new(&app.wizard_state.step1.mods_archive_folder).join(
            crate::app::app_step2_update_download::archive_file_name(&asset),
        );
        std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
        std::fs::write(&archive, b"owned archive").unwrap();
        app.wizard_state.step2.update_selected_update_assets = vec![asset];
        app.install_screen_state
            .pipeline_flags
            .set_download_phase_started(true);
        app.wizard_state.step2.update_selected_downloaded_sources =
            vec![format!("Ascension -> {}", archive.display())];
        app.install_screen_state.manual_downloads.rows = vec![ManualDownloadRow {
            tp_file: String::new(),
            label: "Ascension".to_string(),
            from: "nexusmods.com".to_string(),
            page_url: String::new(),
            status: ManualRowStatus::Waiting,
        }];

        ingest_downloaded_archives_once(&mut app, &destination);
        assert!(
            !app.install_screen_state.pipeline_flags.archives_ingested(),
            "the store-and-lock step waits for the manual hold"
        );

        app.install_screen_state.manual_downloads.rows[0].status = ManualRowStatus::Found;
        ingest_downloaded_archives_once(&mut app, &destination);
        assert!(
            app.install_screen_state.pipeline_flags.archives_ingested(),
            "ingest proceeds once every manual row is found"
        );
        drop(app);
    }

    #[test]
    fn continue_without_waits_for_deferred_extract() {
        let mut app =
            crate::ui::orchestrator::orchestrator_app::OrchestratorApp::new_isolated_for_test(
                "manualdl-continue-without-deferred",
            );
        app.install_screen_state.pipeline_flags.set_armed(true);
        app.install_screen_state
            .pipeline_flags
            .set_explicit_resolve_started(true);
        app.wizard_state.modlist_auto_build_active = true;
        app.install_screen_state.manual_downloads.continue_without = true;
        app.install_screen_state.manual_downloads.extract_deferred = true;

        let outcome = install_empty_asset_clean_finish(&mut app);

        assert_eq!(
            outcome, None,
            "the workspace must not open while an extract is still deferred"
        );
    }

    #[test]
    fn manual_row_prefers_display_name_and_strips_www() {
        let mut request = manual_request("Ascension");
        request.display_name = "House Rules".to_string();
        request.page_url = "https://www.nexusmods.com/baldursgate2ee/mods/1".to_string();
        let row = manual_row_from_request(&request);
        assert_eq!(row.label, "House Rules");
        assert_eq!(row.from, "nexusmods.com");

        let mut fallback = manual_request("Ascension");
        fallback.display_name = String::new();
        let fallback_row = manual_row_from_request(&fallback);
        assert_eq!(fallback_row.label, "Ascension");
    }

    #[test]
    fn manual_row_keeps_source_check_error_and_fallback_link() {
        let mut request = manual_request("Forgotten Armament");
        request.page_url = "https://gitlab.com/owner/mod".to_string();
        request.reason =
            ManualDownloadReason::SourceCheckFailed("HTTP 403: access denied".to_string());
        let row = manual_row_from_request(&request);
        assert_eq!(
            row.from,
            "gitlab.com\nsource check failed: HTTP 403: access denied"
        );
        assert_eq!(row.page_url, request.page_url);
        assert_eq!(row.status, ManualRowStatus::Waiting);
        request.page_url.clear();
        assert_eq!(
            manual_row_from_request(&request).from,
            "source check failed: HTTP 403: access denied"
        );
        request.reason = ManualDownloadReason::NoSourceEntry;
        assert_eq!(manual_row_from_request(&request).from, "no source entry");
    }

    struct RewriteLogGuard(std::path::PathBuf);

    impl RewriteLogGuard {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "bio_install_language_hook_{tag}_{}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).expect("create hook temp root");
            Self(path)
        }

        fn log(&self) -> std::path::PathBuf {
            self.0.join("weidu.log")
        }
    }

    impl Drop for RewriteLogGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const HOOK_LOG: &str = "~MOD/MOD.TP2~ #0 #2 // Comp: v1 // @wlb-inputs: y\n";
    const HOOK_REWRITTEN: &str = "~MOD/MOD.TP2~ #1 #2 // Comp: v1 // @wlb-inputs: t\n";

    fn scanned_mod(raw_line: &str) -> crate::app::state::Step2ModState {
        crate::app::state::Step2ModState {
            name: "MOD".to_string(),
            tp_file: "MOD.TP2".to_string(),
            tp2_path: "/mods/MOD/MOD.TP2".to_string(),
            readme_path: None,
            ini_path: None,
            web_url: None,
            package_marker: None,
            latest_checked_version: None,
            update_locked: false,
            mod_prompt_summary: None,
            mod_prompt_events: Vec::new(),
            checked: true,
            hidden_components: Vec::new(),
            components: vec![crate::app::state::Step2ComponentState {
                component_id: "2".to_string(),
                label: "Comp".to_string(),
                weidu_group: None,
                collapsible_group: None,
                collapsible_group_is_umbrella: false,
                collapsible_group_combinable: false,
                raw_line: raw_line.to_string(),
                prompt_summary: None,
                prompt_events: Vec::new(),
                is_meta_mode_component: false,
                disabled: false,
                compat_kind: None,
                compat_source: None,
                compat_related_mod: None,
                compat_related_component: None,
                compat_graph: None,
                compat_evidence: None,
                disabled_reason: None,
                checked: true,
                selected_order: Some(1),
            }],
        }
    }

    fn hook_app(tag: &str, log: &std::path::Path) -> OrchestratorApp {
        std::fs::write(log, HOOK_LOG).expect("write imported log");
        let mut app = OrchestratorApp::new_isolated_for_test(tag);
        app.wizard_state.step1.game_install = "BGEE".to_string();
        app.wizard_state.step1.have_weidu_logs = true;
        app.wizard_state.step1.bgee_log_file = log.to_string_lossy().into_owned();
        app.wizard_state.step2.bgee_mods = vec![scanned_mod(HOOK_REWRITTEN.trim_end())];
        app.install_screen_state.pipeline_kind = PipelineKind::Install;
        app
    }

    type SetRoute = fn(&mut OrchestratorApp);

    fn read_log(log: &std::path::Path) -> String {
        std::fs::read_to_string(log).expect("read imported log")
    }

    #[test]
    fn rewrite_runs_once_on_install_route_only() {
        let root = RewriteLogGuard::new("route");
        let log = root.log();

        {
            let mut app = hook_app("language-hook-install", &log);
            rewrite_install_languages_once(&mut app);
            assert_eq!(read_log(&log), HOOK_REWRITTEN);
            assert!(
                app.install_screen_state
                    .pipeline_flags
                    .install_languages_rewritten()
            );
            assert!(!install_language_rewrite_failed(&app));
            std::fs::write(&log, HOOK_LOG).expect("restore imported log");
            rewrite_install_languages_once(&mut app);
            assert_eq!(
                read_log(&log),
                HOOK_LOG,
                "the rewrite runs once per pipeline"
            );
        }

        let skipped_routes: [(&str, SetRoute); 4] = [
            ("language-hook-reinstall-id", |app| {
                app.pending_reinstall_id = Some("RE".to_string());
            }),
            ("language-hook-reinstall-origin", |app| {
                app.install_screen_state.review.origin = ReviewOrigin::Reinstall;
            }),
            ("language-hook-fork", |app| {
                app.install_screen_state.pipeline_kind = PipelineKind::Fork;
            }),
            ("language-hook-started", |app| {
                app.wizard_state.step5.start_install_requested = true;
            }),
        ];
        for (tag, route) in skipped_routes {
            let mut app = hook_app(tag, &log);
            route(&mut app);
            rewrite_install_languages_once(&mut app);
            assert_eq!(read_log(&log), HOOK_LOG, "{tag}");
            assert!(
                !app.install_screen_state
                    .pipeline_flags
                    .install_languages_rewritten(),
                "{tag}"
            );
        }
    }

    #[test]
    fn a_failed_rewrite_holds_the_install() {
        let root = RewriteLogGuard::new("failed");
        let log = root.log();
        let mut app = hook_app("language-hook-failed", &log);
        std::fs::remove_file(&log).expect("remove imported log");

        rewrite_install_languages_once(&mut app);

        assert!(install_language_rewrite_failed(&app));
        let error = app
            .install_screen_state
            .pipeline_arm_error
            .clone()
            .expect("the failure is shown on the stage");
        assert!(error.contains(&log.display().to_string()), "{error}");
    }
}
