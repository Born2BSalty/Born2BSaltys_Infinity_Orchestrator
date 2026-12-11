// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

#[path = "state/state_step1.rs"]
mod state_step1;
#[path = "state/state_step2.rs"]
mod state_step2;
#[path = "state/state_step3.rs"]
mod state_step3;
#[path = "state/state_step5.rs"]
mod state_step5;
#[path = "state/state_wizard.rs"]
mod state_wizard;

pub use state_step1::Step1State;
pub use state_step2::{
    DownloadOrigin, LogPendingOrigin, ManualDownloadReason, ManualDownloadRequest, PromptPopupMode,
    Step2ComponentState, Step2DiscoveredFork, Step2ForksPopupTarget, Step2HiddenComponentAudit,
    Step2LogLine, Step2LogLineOutcome, Step2LogPendingDownload, Step2LogTarget, Step2LogUnticked,
    Step2ModState, Step2ScanReport, Step2Selection, Step2State, Step2Tp2ProbeReport,
    Step2UpdateAsset, Step2UpdateRetryRequest, exact_log_ready_to_install,
    push_manual_download_request, update_selection_signature,
};
pub use state_step2::{
    VersionsChip, VersionsDrawerUi, VersionsMenu, VersionsSheet, update_pipeline_busy,
    update_selection_stale,
};
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Step2UpdateRunState {
    pub(in crate::app) update_check_gitlab_context:
        Option<crate::app::github_release_list::RepositorySession>,
    download_failed_assets: Vec<Step2UpdateAsset>,
    download_assets: Option<Vec<Option<Step2UpdateAsset>>>,
    manual_archive_assets: Vec<(Step2UpdateAsset, bool)>,
    resolved_archives: Vec<(
        Step2UpdateAsset,
        crate::install_runtime::archive_store::ResolvedArchive,
    )>,
}

pub use state_step3::{InstallerAnswerDraft, InstallerAnswerTarget, InstallerAnswersEditor};
pub use state_step3::{Step3ItemState, Step3State};
pub use state_step5::{BasicInstallToolVersionLookup, ResumeTargets, Step5State};
pub use state_wizard::WizardState;
