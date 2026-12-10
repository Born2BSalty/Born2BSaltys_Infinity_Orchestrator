// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::BTreeMap;
use std::collections::HashSet;
use std::sync::mpsc::Receiver;

use crate::app::game_authority::{self, GameSlot};
use crate::app::mod_downloads::{self, ModDownloadSource, ModDownloadsLoad};
use crate::app::state::{
    ManualDownloadReason, ManualDownloadRequest, Step2Selection, WizardState,
    push_manual_download_request, update_selection_signature,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateCheckScope {
    Selection,
    WholeFolder,
    LogPending,
}

pub(crate) fn preview_update_selected(
    state: &mut WizardState,
    step2_update_check_rx: &mut Option<
        Receiver<super::app_step2_update_check_worker::Step2UpdateCheckEvent>,
    >,
    sources: &ModDownloadsLoad,
    scope: UpdateCheckScope,
) {
    let exact_log_mode = state.step1.installs_exactly_from_weidu_logs();
    let selected_source_ids = state.step2.selected_source_ids.clone();
    state.step2.update_selected_target_game_tab = None;
    state.step2.update_selected_target_tp_file = None;
    state.step2.whole_folder_check_active = scope == UpdateCheckScope::WholeFolder;

    let FullUpdatePreviewCollection {
        mut known,
        mut manual,
        mut manual_requests,
        mut unknown,
        locked,
        mut update_requests,
        mut queued_tp2,
    } = collect_full_update_preview(state, sources, &selected_source_ids, exact_log_mode, scope);
    let mut pending_preview = PendingLogUpdatePreview {
        known: &mut known,
        manual: &mut manual,
        manual_requests: &mut manual_requests,
        unknown: &mut unknown,
        update_requests: &mut update_requests,
    };
    extend_log_pending_update_requests(
        state,
        sources,
        &selected_source_ids,
        &mut queued_tp2,
        &mut pending_preview,
        scope,
    );

    let preview = FullUpdatePreviewResult {
        known,
        manual,
        manual_requests,
        unknown,
        locked,
        update_requests,
    };
    let update_requests = apply_full_update_preview_state(state, preview, exact_log_mode);
    if scope == UpdateCheckScope::LogPending {
        state.step2.update_selected_last_selection_signature = None;
        state.step2.update_selected_last_was_full_selection = false;
    }
    start_full_update_preview_check(
        state,
        step2_update_check_rx,
        update_requests,
        exact_log_mode,
    );
}

pub(crate) fn preview_update_selected_mod(
    state: &mut WizardState,
    step2_update_check_rx: &mut Option<
        Receiver<super::app_step2_update_check_worker::Step2UpdateCheckEvent>,
    >,
    sources: &ModDownloadsLoad,
    target: (String, String),
) {
    let (game_tab, tp_file) = target;
    state.step2.whole_folder_check_active = target_is_pending_download(state, &game_tab, &tp_file);
    state.step2.update_selected_target_game_tab = Some(game_tab.clone());
    state.step2.update_selected_target_tp_file = Some(tp_file.clone());
    let selected_source_ids = state.step2.selected_source_ids.clone();
    let mut preview =
        collect_target_update_preview(state, sources, &selected_source_ids, &game_tab, &tp_file);
    if preview.target_label.is_none() {
        collect_pending_target_update_preview(
            state,
            sources,
            &selected_source_ids,
            &game_tab,
            &tp_file,
            &mut preview,
        );
    }
    apply_target_update_preview(state, &game_tab, &tp_file, preview, step2_update_check_rx);
}

fn target_is_pending_download(state: &WizardState, game_tab: &str, tp_file: &str) -> bool {
    let target_tp2 = mod_downloads::normalize_mod_download_tp2(tp_file);
    let scanned = state
        .step2
        .bgee_mods
        .iter()
        .chain(state.step2.bg2ee_mods.iter())
        .any(|mod_state| {
            mod_downloads::normalize_mod_download_tp2(&mod_state.tp_file) == target_tp2
        });
    !scanned
        && state.step2.log_pending_downloads.iter().any(|pending| {
            pending.game_tab == game_tab
                && mod_downloads::normalize_mod_download_tp2(&pending.tp_file) == target_tp2
        })
}

struct FullUpdatePreviewCollection {
    known: Vec<String>,
    manual: Vec<String>,
    manual_requests: Vec<ManualDownloadRequest>,
    unknown: Vec<String>,
    locked: Vec<String>,
    update_requests: Vec<super::app_step2_update_check::Step2UpdateCheckRequest>,
    queued_tp2: HashSet<String>,
}

struct FullUpdatePreviewResult {
    known: Vec<String>,
    manual: Vec<String>,
    manual_requests: Vec<ManualDownloadRequest>,
    unknown: Vec<String>,
    locked: Vec<String>,
    update_requests: Vec<super::app_step2_update_check::Step2UpdateCheckRequest>,
}

struct TargetUpdatePreview {
    target_label: Option<String>,
    known: Vec<String>,
    manual: Vec<String>,
    manual_requests: Vec<ManualDownloadRequest>,
    unknown: Vec<String>,
    update_requests: Vec<super::app_step2_update_check::Step2UpdateCheckRequest>,
}

fn collect_full_update_preview(
    state: &mut WizardState,
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    exact_log_mode: bool,
    scope: UpdateCheckScope,
) -> FullUpdatePreviewCollection {
    let mut preview = FullUpdatePreviewCollection {
        known: Vec::new(),
        manual: Vec::new(),
        manual_requests: Vec::new(),
        unknown: Vec::new(),
        locked: Vec::new(),
        update_requests: Vec::new(),
        queued_tp2: HashSet::new(),
    };
    let active_tabs = [state.step2.active_game_tab.clone()];
    let all_tabs = ["BGEE".to_string(), "BG2EE".to_string()];
    let game_tabs = if state.step1.game_install == "EET" {
        all_tabs.as_slice()
    } else {
        active_tabs.as_slice()
    };
    for game_tab in game_tabs {
        collect_game_tab_update_preview(
            state,
            sources,
            selected_source_ids,
            exact_log_mode,
            scope,
            game_tab,
            &mut preview,
        );
    }
    preview
}

fn collect_game_tab_update_preview(
    state: &mut WizardState,
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    exact_log_mode: bool,
    scope: UpdateCheckScope,
    game_tab: &str,
    preview: &mut FullUpdatePreviewCollection,
) {
    let mods = if game_authority::slot_for_tab(game_tab) == GameSlot::First {
        &mut state.step2.bgee_mods
    } else {
        &mut state.step2.bg2ee_mods
    };
    for mod_state in mods.iter_mut() {
        mod_state.package_marker = None;
        if exact_log_mode || !mod_in_check_scope(scope, mod_state) {
            continue;
        }
        let label = mod_update_label(mod_state);
        let tp2_key = mod_downloads::normalize_mod_download_tp2(&mod_state.tp_file);
        let first_seen =
            scope == UpdateCheckScope::Selection || !preview.queued_tp2.contains(&tp2_key);
        if mod_state.update_locked {
            if first_seen {
                preview.locked.push(label);
            }
        } else {
            queue_mod_update_preview(
                game_tab,
                mod_state,
                &label,
                sources,
                selected_source_ids,
                first_seen,
                preview,
            );
        }
        if scope == UpdateCheckScope::WholeFolder {
            preview.queued_tp2.insert(tp2_key);
        }
    }
}

fn mod_in_check_scope(
    scope: UpdateCheckScope,
    mod_state: &crate::app::state::Step2ModState,
) -> bool {
    match scope {
        UpdateCheckScope::Selection => mod_selected_for_update(mod_state),
        UpdateCheckScope::WholeFolder => true,
        UpdateCheckScope::LogPending => false,
    }
}

fn mod_selected_for_update(mod_state: &crate::app::state::Step2ModState) -> bool {
    mod_state.checked
        || mod_state
            .components
            .iter()
            .any(|component| component.checked)
}

fn mod_update_label(mod_state: &crate::app::state::Step2ModState) -> String {
    if mod_state.name.trim().is_empty() {
        mod_state.tp_file.clone()
    } else {
        mod_state.name.clone()
    }
}

fn queue_mod_update_preview(
    game_tab: &str,
    mod_state: &mut crate::app::state::Step2ModState,
    label: &str,
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    first_seen: bool,
    preview: &mut FullUpdatePreviewCollection,
) {
    let source = resolve_selected_source(sources, selected_source_ids, &mod_state.tp_file);
    if let Some(source) = source {
        if mod_downloads::source_is_auto_resolvable(&source) {
            let tp2_key = mod_downloads::normalize_mod_download_tp2(&mod_state.tp_file);
            if preview.queued_tp2.insert(tp2_key) {
                queue_source_request(
                    game_tab,
                    &mod_state.tp_file,
                    label,
                    None,
                    &source,
                    &mut preview.update_requests,
                );
            }
            if first_seen {
                preview.known.push(label.to_string());
            }
        } else {
            mod_state.package_marker = Some('!');
            if !first_seen {
                return;
            }
            preview.manual.push(label.to_string());
            push_manual_download_request(
                &mut preview.manual_requests,
                ManualDownloadRequest {
                    game_tab: game_tab.to_string(),
                    tp_file: mod_state.tp_file.clone(),
                    label: label.to_string(),
                    source_id: source.source_id.clone(),
                    page_url: source.url.clone(),
                    reason: ManualDownloadReason::NotAutoResolvable,
                    aliases: source.declared_tp2_names(),
                    display_name: source.name.clone(),
                },
            );
        }
    } else {
        mod_state.package_marker = Some('!');
        if !first_seen {
            return;
        }
        preview.unknown.push(label.to_string());
        push_manual_download_request(
            &mut preview.manual_requests,
            ManualDownloadRequest {
                game_tab: game_tab.to_string(),
                tp_file: mod_state.tp_file.clone(),
                label: label.to_string(),
                source_id: String::new(),
                page_url: String::new(),
                reason: ManualDownloadReason::NoSourceEntry,
                aliases: Vec::new(),
                display_name: String::new(),
            },
        );
    }
}

fn apply_full_update_preview_state(
    state: &mut WizardState,
    preview: FullUpdatePreviewResult,
    exact_log_mode: bool,
) -> Vec<super::app_step2_update_check::Step2UpdateCheckRequest> {
    let known_count = preview.known.len();
    let manual_count = preview.manual.len();
    let unknown_count = preview.unknown.len();
    let locked_count = preview.locked.len();
    let request_count = preview.update_requests.len();
    state.step2.update_selected_known_sources = preview.known;
    state.step2.update_selected_manual_sources = preview.manual;
    state.step2.update_selected_manual_downloads = preview.manual_requests;
    state.step2.update_selected_unknown_sources = preview.unknown;
    clear_full_update_preview_results(state);
    state.step2.update_selected_check_total_count = request_count;
    state.step2.update_selected_popup_open = true;
    state.step2.update_selected_has_run = true;
    state.step2.update_selected_last_selection_signature =
        Some(update_selection_signature(&state.step2));
    state.step2.update_selected_last_was_full_selection = true;
    if exact_log_mode {
        state.step2.exact_log_mod_list_checked = true;
    }
    state.step2.scan_status = full_update_preview_status(
        exact_log_mode,
        known_count,
        manual_count,
        unknown_count,
        locked_count,
    );
    preview.update_requests
}

fn clear_full_update_preview_results(state: &mut WizardState) {
    state.step2.update_selected_update_assets.clear();
    state.step2.clear_manual_archives();
    state.step2.update_selected_update_sources.clear();
    state.step2.update_selected_locked_update_assets.clear();
    state.step2.update_selected_locked_update_sources.clear();
    state.step2.update_selected_in_sync_assets.clear();
    state.step2.update_selected_missing_sources.clear();
    state.step2.update_selected_downloaded_sources.clear();
    state.step2.update_selected_download_failed_sources.clear();
    state.step2.update_selected_extracted_sources.clear();
    state.step2.update_selected_extract_failed_sources.clear();
    state
        .step2
        .update_selected_exact_version_failed_sources
        .clear();
    state.step2.update_selected_failed_sources.clear();
    state.step2.update_selected_remote_file_facts.clear();
    state.step2.update_selected_unverified_sources.clear();
    state.step2.update_selected_check_requests.clear();
    state
        .step2
        .update_selected_exact_version_retry_requests
        .clear();
    state.step2.update_selected_confirm_latest_fallback_open = false;
    state.step2.update_selected_merge_latest_fallback = false;
    state.step2.update_selected_check_done_count = 0;
}

fn full_update_preview_status(
    exact_log_mode: bool,
    known_count: usize,
    manual_count: usize,
    unknown_count: usize,
    locked_count: usize,
) -> String {
    if exact_log_mode {
        let missing_count = known_count + manual_count + unknown_count;
        format!(
            "Check mod list: {missing_count} missing, {known_count} auto, {manual_count} manual, {unknown_count} no source"
        )
    } else {
        format!(
            "Compare versions: {known_count} auto, {manual_count} manual, {unknown_count} missing, {locked_count} locked"
        )
    }
}

fn start_full_update_preview_check(
    state: &mut WizardState,
    step2_update_check_rx: &mut Option<
        Receiver<super::app_step2_update_check_worker::Step2UpdateCheckEvent>,
    >,
    update_requests: Vec<super::app_step2_update_check::Step2UpdateCheckRequest>,
    exact_log_mode: bool,
) {
    if update_requests.is_empty() {
        state.step2.update_selected_check_running = false;
        *step2_update_check_rx = None;
    } else {
        state.step2.scan_status = if exact_log_mode {
            format!("Checking missing mod sources: {}", update_requests.len())
        } else {
            format!("Checking version sources: {}", update_requests.len())
        };
        super::app_step2_update_check::start_step2_update_check(
            state,
            step2_update_check_rx,
            update_requests,
        );
    }
}

#[must_use]
pub(crate) fn selected_mod_target(state: &WizardState) -> Option<(String, String)> {
    match state.step2.selected.clone()? {
        Step2Selection::Mod { game_tab, tp_file }
        | Step2Selection::Component {
            game_tab, tp_file, ..
        } => Some((game_tab, tp_file)),
    }
}

fn collect_target_update_preview(
    state: &mut WizardState,
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    game_tab: &str,
    tp_file: &str,
) -> TargetUpdatePreview {
    let mut preview = TargetUpdatePreview {
        target_label: None,
        known: Vec::new(),
        manual: Vec::new(),
        manual_requests: Vec::new(),
        unknown: Vec::new(),
        update_requests: Vec::new(),
    };
    let mods = if game_authority::slot_for_tab(game_tab) == GameSlot::First {
        &mut state.step2.bgee_mods
    } else {
        &mut state.step2.bg2ee_mods
    };
    if let Some(mod_state) = mods
        .iter_mut()
        .find(|mod_state| mod_state.tp_file == tp_file)
    {
        mod_state.package_marker = None;
        let label = mod_update_label(mod_state);
        preview.target_label = Some(label.clone());
        if !mod_state.update_locked {
            queue_target_mod_update_preview(
                game_tab,
                mod_state,
                &label,
                sources,
                selected_source_ids,
                &mut preview,
            );
        }
    }
    preview
}

fn queue_target_mod_update_preview(
    game_tab: &str,
    mod_state: &mut crate::app::state::Step2ModState,
    label: &str,
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    preview: &mut TargetUpdatePreview,
) {
    let source = resolve_selected_source(sources, selected_source_ids, &mod_state.tp_file);
    if let Some(source) = source {
        if mod_downloads::source_is_auto_resolvable(&source) {
            queue_source_request(
                game_tab,
                &mod_state.tp_file,
                label,
                None,
                &source,
                &mut preview.update_requests,
            );
            preview.known.push(label.to_string());
        } else {
            mod_state.package_marker = Some('!');
            preview.manual.push(label.to_string());
            push_manual_download_request(
                &mut preview.manual_requests,
                ManualDownloadRequest {
                    game_tab: game_tab.to_string(),
                    tp_file: mod_state.tp_file.clone(),
                    label: label.to_string(),
                    source_id: source.source_id.clone(),
                    page_url: source.url.clone(),
                    reason: ManualDownloadReason::NotAutoResolvable,
                    aliases: source.declared_tp2_names(),
                    display_name: source.name.clone(),
                },
            );
        }
    } else {
        mod_state.package_marker = Some('!');
        preview.unknown.push(label.to_string());
        push_manual_download_request(
            &mut preview.manual_requests,
            ManualDownloadRequest {
                game_tab: game_tab.to_string(),
                tp_file: mod_state.tp_file.clone(),
                label: label.to_string(),
                source_id: String::new(),
                page_url: String::new(),
                reason: ManualDownloadReason::NoSourceEntry,
                aliases: Vec::new(),
                display_name: String::new(),
            },
        );
    }
}

fn collect_pending_target_update_preview(
    state: &WizardState,
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    game_tab: &str,
    tp_file: &str,
    preview: &mut TargetUpdatePreview,
) {
    let target_tp2 = mod_downloads::normalize_mod_download_tp2(tp_file);
    for pending in &state.step2.log_pending_downloads {
        if pending.game_tab != game_tab
            || mod_downloads::normalize_mod_download_tp2(&pending.tp_file) != target_tp2
        {
            continue;
        }
        queue_pending_target_update_preview(state, sources, selected_source_ids, pending, preview);
        break;
    }
}

fn queue_pending_target_update_preview(
    state: &WizardState,
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    pending: &crate::app::state::Step2LogPendingDownload,
    preview: &mut TargetUpdatePreview,
) {
    let source = resolve_selected_source(sources, selected_source_ids, &pending.tp_file);
    if let Some(source) = source {
        if mod_downloads::source_is_auto_resolvable(&source) {
            queue_source_request(
                &pending.game_tab,
                &pending.tp_file,
                &pending.label,
                state
                    .step1
                    .installs_exactly_from_weidu_logs()
                    .then_some(pending.requested_version.as_deref())
                    .flatten(),
                &source,
                &mut preview.update_requests,
            );
            preview.known.push(pending.label.clone());
        } else {
            preview.manual.push(pending.label.clone());
            push_manual_download_request(
                &mut preview.manual_requests,
                ManualDownloadRequest {
                    game_tab: pending.game_tab.clone(),
                    tp_file: pending.tp_file.clone(),
                    label: pending.label.clone(),
                    source_id: source.source_id.clone(),
                    page_url: source.url.clone(),
                    reason: ManualDownloadReason::NotAutoResolvable,
                    aliases: source.declared_tp2_names(),
                    display_name: source.name.clone(),
                },
            );
        }
    } else {
        preview.unknown.push(pending.label.clone());
        push_manual_download_request(
            &mut preview.manual_requests,
            ManualDownloadRequest {
                game_tab: pending.game_tab.clone(),
                tp_file: pending.tp_file.clone(),
                label: pending.label.clone(),
                source_id: String::new(),
                page_url: String::new(),
                reason: ManualDownloadReason::NoSourceEntry,
                aliases: Vec::new(),
                display_name: String::new(),
            },
        );
    }
    preview.target_label = Some(pending.label.clone());
}

fn apply_target_update_preview(
    state: &mut WizardState,
    game_tab: &str,
    tp_file: &str,
    preview: TargetUpdatePreview,
    step2_update_check_rx: &mut Option<
        Receiver<super::app_step2_update_check_worker::Step2UpdateCheckEvent>,
    >,
) {
    let update_requests = preview.update_requests;
    if let Some(label) = preview.target_label.as_deref() {
        replace_label_entries(
            &mut state.step2.update_selected_known_sources,
            label,
            preview.known,
        );
        replace_label_entries(
            &mut state.step2.update_selected_manual_sources,
            label,
            preview.manual,
        );
        replace_label_entries(
            &mut state.step2.update_selected_unknown_sources,
            label,
            preview.unknown,
        );
        state
            .step2
            .update_selected_manual_downloads
            .retain(|request| request.game_tab != game_tab || request.tp_file != tp_file);
        for request in preview.manual_requests {
            push_manual_download_request(
                &mut state.step2.update_selected_manual_downloads,
                request,
            );
        }
        super::app_step2_update_check::clear_update_check_result_for_mod(
            state, game_tab, tp_file, label,
        );
    }
    state.step2.update_selected_confirm_latest_fallback_open = false;
    state.step2.update_selected_merge_latest_fallback = false;
    state.step2.update_selected_check_done_count = 0;
    state.step2.update_selected_check_total_count = update_requests.len();
    state.step2.update_selected_popup_open = true;
    state.step2.update_selected_has_run = true;
    state.step2.update_selected_last_selection_signature = None;
    state.step2.update_selected_last_was_full_selection = false;
    start_target_update_preview_check(state, step2_update_check_rx, update_requests);
}

fn start_target_update_preview_check(
    state: &mut WizardState,
    step2_update_check_rx: &mut Option<
        Receiver<super::app_step2_update_check_worker::Step2UpdateCheckEvent>,
    >,
    update_requests: Vec<super::app_step2_update_check::Step2UpdateCheckRequest>,
) {
    if update_requests.is_empty() {
        state.step2.update_selected_check_running = false;
        *step2_update_check_rx = None;
    } else {
        state.step2.scan_status = "Checking version source: 1".to_string();
        super::app_step2_update_check::start_step2_update_check(
            state,
            step2_update_check_rx,
            update_requests,
        );
    }
}

fn replace_label_entries(target: &mut Vec<String>, label: &str, replacement: Vec<String>) {
    target.retain(|entry| entry != label);
    target.extend(replacement);
}

fn normalized_requested_version(requested_version: Option<&str>) -> Option<String> {
    requested_version
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn queue_source_request(
    game_tab: &str,
    tp_file: &str,
    label: &str,
    requested_version: Option<&str>,
    source: &ModDownloadSource,
    update_requests: &mut Vec<super::app_step2_update_check::Step2UpdateCheckRequest>,
) {
    if let Some((provider, repo)) = source.repository() {
        update_requests.push(super::app_step2_update_check::Step2UpdateCheckRequest {
            game_tab: game_tab.to_string(),
            tp_file: tp_file.to_string(),
            label: label.to_string(),
            source_id: source.source_id.clone(),
            provider: Some(provider),
            exact_gitlab: source.exact_gitlab.clone(),
            gitlab_context: None,
            repo: repo.to_string(),
            exact_github: source.exact_github.clone(),
            source_url: mod_downloads::source_open_url(source).unwrap_or_default(),
            channel: source.channel.clone(),
            tag: source.tag.clone(),
            commit: source.commit.clone(),
            branch: source.branch.clone(),
            release: source.release.clone(),
            asset: if source.commit.is_none() && source.tag.is_none() && source.branch.is_none() {
                source.asset.clone()
            } else {
                None
            },
            pkg: if source.commit.is_none() && source.tag.is_none() && source.branch.is_none() {
                mod_downloads::preferred_pkg_for_current_platform(source)
            } else {
                None
            },
            requested_version: normalized_requested_version(requested_version),
        });
    } else if mod_downloads::source_is_page_archive_url(&source.url) {
        update_requests.push(super::app_step2_update_check::Step2UpdateCheckRequest {
            game_tab: game_tab.to_string(),
            tp_file: tp_file.to_string(),
            label: label.to_string(),
            source_id: source.source_id.clone(),
            provider: None,
            exact_gitlab: Vec::new(),
            gitlab_context: None,
            repo: String::new(),
            exact_github: Vec::new(),
            source_url: source.url.clone(),
            channel: None,
            tag: None,
            commit: None,
            branch: None,
            release: None,
            asset: None,
            pkg: None,
            requested_version: normalized_requested_version(requested_version),
        });
    } else if mod_downloads::source_is_sentrizeal_download_url(&source.url) {
        update_requests.push(super::app_step2_update_check::Step2UpdateCheckRequest {
            game_tab: game_tab.to_string(),
            tp_file: tp_file.to_string(),
            label: label.to_string(),
            source_id: source.source_id.clone(),
            provider: None,
            exact_gitlab: Vec::new(),
            gitlab_context: None,
            repo: String::new(),
            exact_github: Vec::new(),
            source_url: super::app_step2_update_sentrizeal::PAGE_URL.to_string(),
            channel: None,
            tag: None,
            commit: None,
            branch: None,
            release: None,
            asset: None,
            pkg: None,
            requested_version: normalized_requested_version(requested_version),
        });
    } else if mod_downloads::is_direct_archive_url(&source.url) {
        update_requests.push(super::app_step2_update_check::Step2UpdateCheckRequest {
            game_tab: game_tab.to_string(),
            tp_file: tp_file.to_string(),
            label: label.to_string(),
            source_id: source.source_id.clone(),
            provider: None,
            exact_gitlab: Vec::new(),
            gitlab_context: None,
            repo: String::new(),
            exact_github: Vec::new(),
            source_url: source.url.clone(),
            channel: None,
            tag: None,
            commit: None,
            branch: None,
            release: None,
            asset: None,
            pkg: None,
            requested_version: normalized_requested_version(requested_version),
        });
    }
}

struct PendingLogUpdatePreview<'a> {
    known: &'a mut Vec<String>,
    manual: &'a mut Vec<String>,
    manual_requests: &'a mut Vec<ManualDownloadRequest>,
    unknown: &'a mut Vec<String>,
    update_requests: &'a mut Vec<super::app_step2_update_check::Step2UpdateCheckRequest>,
}

fn extend_log_pending_update_requests(
    state: &WizardState,
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    queued_tp2: &mut HashSet<String>,
    pending_preview: &mut PendingLogUpdatePreview<'_>,
    scope: UpdateCheckScope,
) {
    let include_all_tabs = state.step1.game_install == "EET";
    let game_tab = state.step2.active_game_tab.as_str();
    for pending in &state.step2.log_pending_downloads {
        if !include_all_tabs && pending.game_tab != game_tab {
            continue;
        }
        if scope == UpdateCheckScope::LogPending
            && pending.origin != crate::app::state::LogPendingOrigin::WeiduLog
        {
            continue;
        }
        let tp2_key = mod_downloads::normalize_mod_download_tp2(&pending.tp_file);
        if tp2_key.is_empty() || !queued_tp2.insert(tp2_key) {
            continue;
        }
        let source = resolve_selected_source(sources, selected_source_ids, &pending.tp_file);
        if let Some(source) = source {
            if mod_downloads::source_is_auto_resolvable(&source) {
                queue_source_request(
                    &pending.game_tab,
                    &pending.tp_file,
                    &pending.label,
                    forwarded_version(state, pending.requested_version.as_deref()),
                    &source,
                    pending_preview.update_requests,
                );
                pending_preview.known.push(pending.label.clone());
            } else {
                pending_preview.manual.push(pending.label.clone());
                push_manual_download_request(
                    pending_preview.manual_requests,
                    ManualDownloadRequest {
                        game_tab: pending.game_tab.clone(),
                        tp_file: pending.tp_file.clone(),
                        label: pending.label.clone(),
                        source_id: source.source_id.clone(),
                        page_url: source.url.clone(),
                        reason: ManualDownloadReason::NotAutoResolvable,
                        aliases: source.declared_tp2_names(),
                        display_name: source.name,
                    },
                );
            }
        } else {
            pending_preview.unknown.push(pending.label.clone());
            push_manual_download_request(
                pending_preview.manual_requests,
                ManualDownloadRequest {
                    game_tab: pending.game_tab.clone(),
                    tp_file: pending.tp_file.clone(),
                    label: pending.label.clone(),
                    source_id: String::new(),
                    page_url: String::new(),
                    reason: ManualDownloadReason::NoSourceEntry,
                    aliases: Vec::new(),
                    display_name: String::new(),
                },
            );
        }
    }
}

#[must_use]
fn forwarded_version<'a>(state: &WizardState, pending_version: Option<&'a str>) -> Option<&'a str> {
    if state.step1.installs_exactly_from_weidu_logs()
        || super::app_step2_update_check::reproduce_exact_gate(state)
    {
        pending_version
    } else {
        None
    }
}

fn resolve_selected_source(
    sources: &ModDownloadsLoad,
    selected_source_ids: &BTreeMap<String, String>,
    tp2: &str,
) -> Option<ModDownloadSource> {
    let tp2_key = mod_downloads::normalize_mod_download_tp2(tp2);
    sources.resolve_source(tp2, selected_source_ids.get(&tp2_key).map(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentrizeal_preview_canonicalizes_legacy_source_and_preserves_requested_version() {
        use crate::app::app_step2_update_sentrizeal::PAGE_URL;
        use crate::app::app_step2_update_sentrizeal::test_support::DOWNLOAD_URL;

        for url in [PAGE_URL, DOWNLOAD_URL] {
            let source = ModDownloadSource {
                tp2: "Sentrizeal_AA_Pack.tp2".to_string(),
                source_id: "primary".to_string(),
                url: url.to_string(),
                ..Default::default()
            };
            let mut requests = Vec::new();
            queue_source_request(
                "BGEE",
                &source.tp2,
                "Sentrizeal",
                Some("1.5"),
                &source,
                &mut requests,
            );
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].source_url, PAGE_URL);
            assert_eq!(requests[0].requested_version.as_deref(), Some("1.5"));
            assert_eq!(source.url, url);
        }
    }

    #[test]
    fn repository_queue_preserves_github_fallback_url_and_pin() {
        let source = ModDownloadSource {
            tp2: "setup-mod.tp2".to_string(),
            github: Some("owner/mod".to_string()),
            commit: Some("abc123".to_string()),
            ..ModDownloadSource::default()
        };
        let mut requests = Vec::new();
        queue_source_request("BGEE", &source.tp2, "Mod", None, &source, &mut requests);
        assert_eq!(requests[0].source_url, "https://github.com/owner/mod");
        assert_eq!(requests[0].repo, "owner/mod");
        assert_eq!(requests[0].commit, source.commit);
    }

    #[test]
    fn clear_full_update_preview_results_clears_extracted_and_failed_lists() {
        let mut state = WizardState::default();
        state.step2.update_selected_extracted_sources = vec!["EET -> C:/m/EET".to_string()];
        state.step2.update_selected_extract_failed_sources =
            vec!["BadMod: unpack failed".to_string()];

        clear_full_update_preview_results(&mut state);

        assert!(
            state.step2.update_selected_extracted_sources.is_empty(),
            "the post-extract Extracted list must clear on a fresh full update check"
        );
        assert!(
            state
                .step2
                .update_selected_extract_failed_sources
                .is_empty(),
            "the extract-failed list must clear alongside it"
        );
    }

    #[test]
    fn reproduce_mode_forwards_pinned_version() {
        let state = WizardState {
            modlist_auto_build_active: true,
            reproduce_exact: true,
            ..Default::default()
        };
        assert_eq!(forwarded_version(&state, Some("8.39")), Some("8.39"));
    }

    #[test]
    fn non_reproduce_non_exact_drops_version() {
        let state = WizardState::default();
        assert_eq!(forwarded_version(&state, Some("8.39")), None);
    }

    #[test]
    fn selected_mod_target_from_mod_row() {
        let state = WizardState {
            step2: crate::app::state::Step2State {
                selected: Some(Step2Selection::Mod {
                    game_tab: "BGEE".to_string(),
                    tp_file: "modA/modA.tp2".to_string(),
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            selected_mod_target(&state),
            Some(("BGEE".to_string(), "modA/modA.tp2".to_string()))
        );
    }

    #[test]
    fn selected_mod_target_from_component_row_is_its_mod() {
        let state = WizardState {
            step2: crate::app::state::Step2State {
                selected: Some(Step2Selection::Component {
                    game_tab: "BG2EE".to_string(),
                    tp_file: "modC/modC.tp2".to_string(),
                    component_id: "3".to_string(),
                    component_key: "3".to_string(),
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            selected_mod_target(&state),
            Some(("BG2EE".to_string(), "modC/modC.tp2".to_string()))
        );
    }

    #[test]
    fn selected_mod_target_none_without_selection() {
        let state = WizardState::default();
        assert_eq!(selected_mod_target(&state), None);
    }

    #[test]
    fn check_this_mod_target_follows_the_selection() {
        let state = WizardState {
            step2: crate::app::state::Step2State {
                update_selected_target_game_tab: Some("BGEE".to_string()),
                update_selected_target_tp_file: Some("modA/modA.tp2".to_string()),
                selected: Some(Step2Selection::Mod {
                    game_tab: "BG2EE".to_string(),
                    tp_file: "modB/modB.tp2".to_string(),
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            selected_mod_target(&state),
            Some(("BG2EE".to_string(), "modB/modB.tp2".to_string())),
            "the sticky fields must no longer act as a fallback over the live selection"
        );
    }

    #[test]
    fn preview_writes_the_target_fields() {
        let mut state = WizardState::default();
        let mut rx = None;
        let sources = ModDownloadsLoad::default();
        preview_update_selected_mod(
            &mut state,
            &mut rx,
            &sources,
            ("BGEE".to_string(), "modA/modA.tp2".to_string()),
        );
        assert_eq!(
            state.step2.update_selected_target_game_tab,
            Some("BGEE".to_string())
        );
        assert_eq!(
            state.step2.update_selected_target_tp_file,
            Some("modA/modA.tp2".to_string())
        );
        assert!(rx.is_none());
    }

    #[test]
    fn update_preview_tabs_follow_the_lists_game() {
        use crate::app::state::Step2ModState;

        let mut state = WizardState::default();
        state.step1.game_install = "IWDEE".to_string();
        state.step2.active_game_tab = "IWDEE".to_string();
        state.step2.bgee_mods = vec![Step2ModState {
            name: "Mod".to_string(),
            tp_file: "mod/mod.tp2".to_string(),
            tp2_path: String::new(),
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
            components: Vec::new(),
        }];
        let sources = ModDownloadsLoad::default();
        let preview = collect_full_update_preview(
            &mut state,
            &sources,
            &BTreeMap::new(),
            false,
            UpdateCheckScope::Selection,
        );
        assert_eq!(preview.unknown, vec!["Mod".to_string()]);
        assert_eq!(preview.known.len(), 0);
        assert_eq!(preview.manual.len(), 0);
    }

    fn archive_sources() -> ModDownloadsLoad {
        ModDownloadsLoad {
            sources: vec![ModDownloadSource {
                tp2: "mod/setup-mod.tp2".to_string(),
                url: "https://example.test/mod.zip".to_string(),
                ..ModDownloadSource::default()
            }],
            categories: BTreeMap::new(),
            error: None,
            ..ModDownloadsLoad::default()
        }
    }

    fn unticked_mod() -> crate::app::state::Step2ModState {
        crate::app::state::Step2ModState {
            name: "Mod".to_string(),
            tp_file: "mod/setup-mod.tp2".to_string(),
            tp2_path: String::new(),
            readme_path: None,
            ini_path: None,
            web_url: None,
            package_marker: None,
            latest_checked_version: None,
            update_locked: false,
            mod_prompt_summary: None,
            mod_prompt_events: Vec::new(),
            checked: false,
            hidden_components: Vec::new(),
            components: Vec::new(),
        }
    }

    #[test]
    fn every_scanned_mod_is_checked() {
        let sources = archive_sources();
        let mut state = WizardState::default();
        state.step2.active_game_tab = "BGEE".to_string();
        let empty = collect_full_update_preview(
            &mut state,
            &sources,
            &BTreeMap::new(),
            false,
            UpdateCheckScope::WholeFolder,
        );
        assert_eq!(empty.update_requests.len(), 0);
        assert_eq!(empty.known.len(), 0);

        state.step2.bgee_mods = vec![unticked_mod()];
        let preview = collect_full_update_preview(
            &mut state,
            &sources,
            &BTreeMap::new(),
            false,
            UpdateCheckScope::WholeFolder,
        );
        assert_eq!(preview.known, vec!["Mod".to_string()]);
        assert_eq!(preview.update_requests.len(), 1);
    }

    #[test]
    fn selection_scope_skips_unticked_mods() {
        let sources = archive_sources();
        let mut state = WizardState::default();
        state.step2.active_game_tab = "BGEE".to_string();
        state.step2.bgee_mods = vec![unticked_mod()];
        let preview = collect_full_update_preview(
            &mut state,
            &sources,
            &BTreeMap::new(),
            false,
            UpdateCheckScope::Selection,
        );
        assert_eq!(preview.update_requests.len(), 0);
        assert_eq!(preview.known.len(), 0);
        assert_eq!(preview.queued_tp2.len(), 0);
    }

    #[test]
    fn the_log_pending_scope_checks_no_scanned_mod() {
        let sources = archive_sources();
        let mut state = WizardState::default();
        state.step1.game_install = "EET".to_string();
        let mut ticked = unticked_mod();
        ticked.checked = true;
        let mut locked = unticked_mod();
        locked.update_locked = true;
        state.step2.bgee_mods = vec![ticked];
        state.step2.bg2ee_mods = vec![locked];
        state.step2.log_pending_downloads = vec![crate::app::state::Step2LogPendingDownload {
            game_tab: "BG2EE".to_string(),
            tp_file: "missing/setup-missing.tp2".to_string(),
            label: "Missing".to_string(),
            requested_version: None,
            origin: crate::app::state::LogPendingOrigin::WeiduLog,
        }];
        let mut preview = collect_full_update_preview(
            &mut state,
            &sources,
            &BTreeMap::new(),
            false,
            UpdateCheckScope::LogPending,
        );
        assert_eq!(preview.update_requests.len(), 0);
        assert_eq!(preview.known.len(), 0);
        assert_eq!(preview.locked.len(), 0);
        assert_eq!(preview.queued_tp2.len(), 0);

        let mut pending_preview = PendingLogUpdatePreview {
            known: &mut preview.known,
            manual: &mut preview.manual,
            manual_requests: &mut preview.manual_requests,
            unknown: &mut preview.unknown,
            update_requests: &mut preview.update_requests,
        };
        extend_log_pending_update_requests(
            &state,
            &sources,
            &BTreeMap::new(),
            &mut preview.queued_tp2,
            &mut pending_preview,
            UpdateCheckScope::LogPending,
        );
        assert_eq!(preview.unknown, vec!["Missing".to_string()]);
        assert_eq!(preview.update_requests.len(), 0);
        assert_eq!(preview.known.len(), 0);
    }

    fn pending_entry(
        tp_file: &str,
        label: &str,
        origin: crate::app::state::LogPendingOrigin,
    ) -> crate::app::state::Step2LogPendingDownload {
        crate::app::state::Step2LogPendingDownload {
            game_tab: "BGEE".to_string(),
            tp_file: tp_file.to_string(),
            label: label.to_string(),
            requested_version: None,
            origin,
        }
    }

    fn pending_check_unknowns(state: &WizardState, scope: UpdateCheckScope) -> Vec<String> {
        let mut known = Vec::new();
        let mut manual = Vec::new();
        let mut manual_requests = Vec::new();
        let mut unknown = Vec::new();
        let mut update_requests = Vec::new();
        let mut pending_preview = PendingLogUpdatePreview {
            known: &mut known,
            manual: &mut manual,
            manual_requests: &mut manual_requests,
            unknown: &mut unknown,
            update_requests: &mut update_requests,
        };
        extend_log_pending_update_requests(
            state,
            &ModDownloadsLoad::default(),
            &BTreeMap::new(),
            &mut HashSet::new(),
            &mut pending_preview,
            scope,
        );
        unknown
    }

    #[test]
    fn the_missing_scope_checks_only_log_entries() {
        use crate::app::state::LogPendingOrigin;

        let mut state = WizardState::default();
        state.step2.active_game_tab = "BGEE".to_string();
        state.step2.bgee_mods = vec![unticked_mod()];
        state.step2.log_pending_downloads = vec![
            pending_entry("gone/setup-gone.tp2", "Gone", LogPendingOrigin::WeiduLog),
            pending_entry("added.tp2", "Added", LogPendingOrigin::AddedMod),
        ];

        assert_eq!(
            pending_check_unknowns(&state, UpdateCheckScope::LogPending),
            vec!["Gone".to_string()]
        );
        assert_eq!(
            pending_check_unknowns(&state, UpdateCheckScope::WholeFolder),
            vec!["Gone".to_string(), "Added".to_string()]
        );
    }

    #[test]
    fn whole_folder_scope_counts_a_mod_once_across_eet_tabs() {
        let sources = archive_sources();
        let mut state = WizardState::default();
        state.step1.game_install = "EET".to_string();
        state.step2.bgee_mods = vec![unticked_mod()];
        state.step2.bg2ee_mods = vec![unticked_mod()];
        let preview = collect_full_update_preview(
            &mut state,
            &sources,
            &BTreeMap::new(),
            false,
            UpdateCheckScope::WholeFolder,
        );
        assert_eq!(preview.update_requests.len(), 1);
        assert_eq!(preview.known, vec!["Mod".to_string()]);
    }

    #[test]
    fn requests_collected_for_manual_source_with_url() {
        use crate::app::mod_downloads::ModDownloadSource;
        use crate::app::state::Step2ModState;

        let mut state = WizardState::default();
        state.step2.bgee_mods = vec![Step2ModState {
            name: "Ascension".to_string(),
            tp_file: "ascension/setup-ascension.tp2".to_string(),
            tp2_path: String::new(),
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
            components: Vec::new(),
        }];
        let sources = ModDownloadsLoad {
            sources: vec![ModDownloadSource {
                tp2: "ascension/setup-ascension.tp2".to_string(),
                url: "https://www.nexusmods.com/baldursgateenhancededition/mods/1".to_string(),
                ..ModDownloadSource::default()
            }],
            categories: BTreeMap::new(),
            error: None,
            ..ModDownloadsLoad::default()
        };
        let mut rx = None;
        preview_update_selected(&mut state, &mut rx, &sources, UpdateCheckScope::Selection);

        assert_eq!(state.step2.update_selected_manual_downloads.len(), 1);
        let request = &state.step2.update_selected_manual_downloads[0];
        assert_eq!(request.reason, ManualDownloadReason::NotAutoResolvable);
        assert_eq!(
            request.page_url,
            "https://www.nexusmods.com/baldursgateenhancededition/mods/1"
        );
    }

    #[test]
    fn manual_request_carries_source_name() {
        use crate::app::mod_downloads::ModDownloadSource;
        use crate::app::state::Step2ModState;

        let mut state = WizardState::default();
        state.step2.bgee_mods = vec![Step2ModState {
            name: "Ascension".to_string(),
            tp_file: "ascension/setup-ascension.tp2".to_string(),
            tp2_path: String::new(),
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
            components: Vec::new(),
        }];
        let sources = ModDownloadsLoad {
            sources: vec![ModDownloadSource {
                tp2: "ascension/setup-ascension.tp2".to_string(),
                url: "https://www.nexusmods.com/baldursgateenhancededition/mods/1".to_string(),
                name: "House Rules".to_string(),
                ..ModDownloadSource::default()
            }],
            categories: BTreeMap::new(),
            error: None,
            ..ModDownloadsLoad::default()
        };
        let mut rx = None;
        preview_update_selected(&mut state, &mut rx, &sources, UpdateCheckScope::Selection);

        assert_eq!(state.step2.update_selected_manual_downloads.len(), 1);
        let request = &state.step2.update_selected_manual_downloads[0];
        assert_eq!(request.display_name, "House Rules");
    }

    #[test]
    fn requests_collected_for_manual_source_via_target_preview() {
        use crate::app::mod_downloads::ModDownloadSource;
        use crate::app::state::Step2ModState;

        let mut state = WizardState::default();
        state.step2.bgee_mods = vec![Step2ModState {
            name: "Ascension".to_string(),
            tp_file: "ascension/setup-ascension.tp2".to_string(),
            tp2_path: String::new(),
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
            components: Vec::new(),
        }];
        let sources = ModDownloadsLoad {
            sources: vec![ModDownloadSource {
                tp2: "ascension/setup-ascension.tp2".to_string(),
                url: "https://www.nexusmods.com/baldursgateenhancededition/mods/1".to_string(),
                ..ModDownloadSource::default()
            }],
            categories: BTreeMap::new(),
            error: None,
            ..ModDownloadsLoad::default()
        };
        let mut rx = None;
        preview_update_selected_mod(
            &mut state,
            &mut rx,
            &sources,
            (
                "BGEE".to_string(),
                "ascension/setup-ascension.tp2".to_string(),
            ),
        );

        assert_eq!(state.step2.update_selected_manual_downloads.len(), 1);
        let request = &state.step2.update_selected_manual_downloads[0];
        assert_eq!(request.reason, ManualDownloadReason::NotAutoResolvable);
        assert_eq!(
            request.page_url,
            "https://www.nexusmods.com/baldursgateenhancededition/mods/1"
        );
    }
}

#[cfg(test)]
mod gitlab_gl4_tests {
    use super::*;
    #[test]
    fn gitlab_actual_versions_queue_preserves_provider_alternatives_and_requested_version() {
        let source = ModDownloadSource {
            tp2: "setup-mod.tp2".to_string(),
            source_id: "stable-id".to_string(),
            name: "Chosen name".to_string(),
            gitlab: Some("Group/Sub/Mod".to_string()),
            exact_gitlab: vec!["Other/Sub/Mod".to_string()],
            release: Some("v1".to_string()),
            asset: Some("mod.zip".to_string()),
            ..ModDownloadSource::default()
        };
        let mut requests = Vec::new();
        queue_source_request(
            "BGEE",
            &source.tp2,
            &source.name,
            Some(" v2 "),
            &source,
            &mut requests,
        );
        let request = &requests[0];
        assert_eq!(
            request.provider,
            Some(mod_downloads::RepositoryProvider::GitLab)
        );
        assert_eq!(request.repo, "Group/Sub/Mod");
        assert_eq!(request.source_url, "https://gitlab.com/Group/Sub/Mod");
        assert_eq!(request.exact_gitlab, source.exact_gitlab);
        assert_eq!(request.source_id, "stable-id");
        assert_eq!(request.label, "Chosen name");
        assert_eq!(request.release.as_deref(), Some("v1"));
        assert_eq!(request.asset.as_deref(), Some("mod.zip"));
        assert_eq!(request.requested_version.as_deref(), Some("v2"));
        assert_eq!(request.exact_github, Vec::<String>::new());
    }
}
