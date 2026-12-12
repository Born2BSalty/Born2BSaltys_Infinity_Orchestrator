// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::app_step2_update_gitlab_http::{
    GitLabClock, GitLabHttpRequest, RATE_LIMIT_HEADERS, SystemGitLabClock,
    gitlab_download_bearer_allowed, rate_limit_error, safe_download_url,
};
use super::github_release_list::RepositorySession;
use crate::app::mod_downloads;
use crate::app::state::{DownloadOrigin, Step2UpdateAsset, WizardState};
use crate::install_runtime::archive_store::{
    ArchiveIndex, OwnedArchivePart, ResolvedArchive, ambiguous_archive_names,
    record_downloaded_archives,
};
use crate::registry::share_export::ArchiveMeta;
pub(crate) use crate::settings::working_folders::destination_key;
use crate::settings::working_folders::destinations_overlap;

static CATALOG_DESTINATIONS: Mutex<std::collections::BTreeSet<String>> =
    Mutex::new(std::collections::BTreeSet::new());

pub(crate) struct CatalogDestinationLease(Vec<String>);

impl Drop for CatalogDestinationLease {
    fn drop(&mut self) {
        let mut destinations = CATALOG_DESTINATIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for key in &self.0 {
            destinations.remove(key);
        }
    }
}

pub(crate) fn reserve_catalog_destination(
    mods: &Path,
    archives: &Path,
    backups: &Path,
) -> Result<CatalogDestinationLease, String> {
    let keys = [mods, archives, backups]
        .into_iter()
        .map(destination_key)
        .collect::<Vec<_>>();
    let mut destinations = CATALOG_DESTINATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if keys.iter().any(|key| {
        destinations
            .iter()
            .any(|active| destinations_overlap(key, active))
    }) {
        return Err("A Catalog transfer using these folders is already running".to_string());
    }
    destinations.extend(keys.iter().cloned());
    drop(destinations);
    Ok(CatalogDestinationLease(keys))
}

pub(crate) fn catalog_destination_busy(path: &str) -> bool {
    let key = destination_key(Path::new(path.trim()));
    CATALOG_DESTINATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|active| destinations_overlap(&key, active))
}

pub const DOWNLOAD_POOL_SIZE: usize = 10;

pub type AssetBytes = (u64, Option<u64>);

const BYTES_EVENT_INTERVAL: Duration = Duration::from_millis(250);
const BYTES_EVENT_STEP: u64 = 1024 * 1024;
const READ_CHUNK: usize = 64 * 1024;
const NOTHING_TO_DOWNLOAD: &str = "No update archives to download";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Step2UpdateDownloadResult {
    pub(crate) downloaded: Vec<String>,
    pub(crate) failed: Vec<String>,
}

pub(crate) enum Step2UpdateDownloadEvent {
    AssetProgress {
        index: usize,
        bytes: u64,
        total: Option<u64>,
    },
    AssetDone {
        index: usize,
        ok: bool,
        final_bytes: u64,
        total: Option<u64>,
        error: Option<String>,
        archive: Option<ResolvedArchive>,
    },
    Finished(Step2UpdateDownloadResult),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DownloadRefusal {
    AlreadyRunning,
    ArchiveDisabled,
    ArchiveFolderBlank,
    InvalidWorkingFolders,
    NothingToDownload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DownloadPoll {
    Idle,
    Finished,
}

struct DownloadGroup {
    leader: usize,
    destination: PathBuf,
    streams: Vec<(String, Vec<usize>)>,
}

struct AssetOutcome {
    index: usize,
    result: Result<ResolvedArchive, String>,
}

#[derive(Clone, Copy)]
struct ArchiveTarget<'a> {
    logical: &'a Path,
    expected_hash: Option<&'a str>,
    index: &'a ArchiveIndex,
}

#[derive(Debug)]
struct AssetTransfer {
    bytes: AssetBytes,
    archive: ResolvedArchive,
}

impl ArchiveTarget<'_> {
    fn open(self) -> io::Result<(OwnedArchivePart, fs::File)> {
        let directory = self.logical.parent().unwrap_or_else(|| Path::new("."));
        OwnedArchivePart::create(directory, "part")
    }

    fn publish(
        self,
        part: &OwnedArchivePart,
        require_current: impl Fn() -> Result<(), String>,
    ) -> Result<ResolvedArchive, String> {
        part.publish(
            self.logical,
            self.expected_hash,
            self.index,
            require_current,
        )
    }
}

#[derive(Debug)]
pub(crate) struct StreamFailure {
    pub(crate) bytes: u64,
    pub(crate) total: Option<u64>,
    pub(crate) error: String,
}

impl StreamFailure {
    const fn new(bytes: u64, total: Option<u64>, error: String) -> Self {
        Self {
            bytes,
            total,
            error,
        }
    }
}

pub(crate) fn start_step2_update_download(
    state: &mut WizardState,
    step2_update_download_rx: &mut Option<Receiver<Step2UpdateDownloadEvent>>,
) -> Result<(), DownloadRefusal> {
    start_step2_update_download_scoped(
        state,
        step2_update_download_rx,
        None,
        &HashSet::new(),
        DownloadOrigin::Workspace,
    )
}

pub(crate) fn start_step2_update_download_scoped(
    state: &mut WizardState,
    step2_update_download_rx: &mut Option<Receiver<Step2UpdateDownloadEvent>>,
    scope_tp2: Option<String>,
    skipped: &HashSet<usize>,
    origin: DownloadOrigin,
) -> Result<(), DownloadRefusal> {
    start_download(
        state,
        step2_update_download_rx,
        scope_tp2,
        skipped,
        origin,
        None,
    )
}

pub(crate) fn start_install_archive_download(
    state: &mut WizardState,
    rx: &mut Option<Receiver<Step2UpdateDownloadEvent>>,
    skipped: &HashSet<usize>,
    expected: &[ArchiveMeta],
) -> Result<(), DownloadRefusal> {
    let ambiguous = ambiguous_archive_names(&state.step2.update_selected_update_assets);
    let expected = expected
        .iter()
        .filter(|meta| !ambiguous.contains(&meta.name))
        .map(|meta| (meta.name.clone(), meta.hash.clone()))
        .collect();
    start_download(
        state,
        rx,
        None,
        skipped,
        DownloadOrigin::InstallPipeline,
        Some(expected),
    )
}

fn start_download(
    state: &mut WizardState,
    step2_update_download_rx: &mut Option<Receiver<Step2UpdateDownloadEvent>>,
    scope_tp2: Option<String>,
    skipped: &HashSet<usize>,
    origin: DownloadOrigin,
    expected: Option<BTreeMap<String, String>>,
) -> Result<(), DownloadRefusal> {
    if let Err(reason) = crate::app::state_validation::validate_working_folders(&state.step1) {
        state.step2.scan_status = reason;
        return Err(DownloadRefusal::InvalidWorkingFolders);
    }
    if catalog_destination_busy(&state.step1.mods_folder)
        || catalog_destination_busy(&state.step1.mods_archive_folder)
        || catalog_destination_busy(&state.step1.mods_backup_folder)
    {
        state.step2.scan_status =
            "Wait for the Catalog transfer using these folders to finish".to_string();
        return Err(DownloadRefusal::AlreadyRunning);
    }
    if state.step2.update_selected_download_running {
        return Err(DownloadRefusal::AlreadyRunning);
    }
    if !state.step1.download_archive {
        refuse_start(state, "Download Archive is disabled in Step 1");
        return Err(DownloadRefusal::ArchiveDisabled);
    }
    let archive_dir = PathBuf::from(state.step1.mods_archive_folder.trim());
    if archive_dir.as_os_str().is_empty() {
        refuse_start(state, "Mods Archive folder is empty");
        return Err(DownloadRefusal::ArchiveFolderBlank);
    }
    let assets = state.step2.update_selected_update_assets.clone();
    let skip = run_skip_set(&assets, scope_tp2.as_deref(), skipped);
    let pending = (0..assets.len())
        .filter(|index| !skip.contains(index))
        .count();
    if origin == DownloadOrigin::Workspace && pending == 0 {
        refuse_start(state, NOTHING_TO_DOWNLOAD);
        return Err(DownloadRefusal::NothingToDownload);
    }
    state.step2.set_download_assets(&assets, &skip);
    reset_run_state(state, &assets, scope_tp2, origin, pending);
    if pending == 0 {
        state.step2.scan_status = NOTHING_TO_DOWNLOAD.to_string();
        return Err(DownloadRefusal::NothingToDownload);
    }

    let (tx, rx) = mpsc::channel::<Step2UpdateDownloadEvent>();
    *step2_update_download_rx = Some(rx);
    state.step2.update_selected_download_running = true;
    state.step2.scan_status = format!("Downloading updates: 0/{pending}");

    let context = state.step2.repository_session.clone();
    thread::spawn(move || {
        let result = run_download_inner(
            &archive_dir,
            &assets,
            &skip,
            &tx,
            None,
            context.as_ref(),
            expected.as_ref(),
        );
        let _ = tx.send(Step2UpdateDownloadEvent::Finished(result));
    });
    Ok(())
}

pub(crate) fn spawn_global_download(
    archive_dir: PathBuf,
    assets: Vec<Step2UpdateAsset>,
    cancel: Arc<AtomicBool>,
) -> Receiver<Step2UpdateDownloadEvent> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result =
            run_download_cancellable(&archive_dir, &assets, &HashSet::new(), &tx, Some(&cancel));
        let _ = tx.send(Step2UpdateDownloadEvent::Finished(result));
    });
    rx
}

pub(crate) fn spawn_global_download_with_session(
    archive_dir: PathBuf,
    assets: Vec<Step2UpdateAsset>,
    cancel: Arc<AtomicBool>,
    context: Option<RepositorySession>,
) -> Receiver<Step2UpdateDownloadEvent> {
    let Some(context) = context else {
        return spawn_global_download(archive_dir, assets, cancel);
    };
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = run_download_with_session(
            &archive_dir,
            &assets,
            &HashSet::new(),
            &tx,
            Some(&cancel),
            Some(&context),
        );
        let _ = tx.send(Step2UpdateDownloadEvent::Finished(result));
    });
    rx
}

fn refuse_start(state: &mut WizardState, status: &str) {
    state.step2.update_selected_download_scope = None;
    state.step2.scan_status = status.to_string();
}

fn run_skip_set(
    assets: &[Step2UpdateAsset],
    scope_tp2: Option<&str>,
    skipped: &HashSet<usize>,
) -> HashSet<usize> {
    let mut skip = skipped.clone();
    if let Some(scope) = scope_tp2 {
        skip.extend(
            assets
                .iter()
                .enumerate()
                .filter(|(_, asset)| {
                    mod_downloads::normalize_mod_download_tp2(&asset.tp_file) != scope
                })
                .map(|(index, _)| index),
        );
    }
    skip
}

fn reset_run_state(
    state: &mut WizardState,
    assets: &[Step2UpdateAsset],
    scope_tp2: Option<String>,
    origin: DownloadOrigin,
    pending: usize,
) {
    match origin {
        DownloadOrigin::Workspace => {
            let labels = scope_tp2
                .as_deref()
                .map(|scope| scoped_labels(assets, scope));
            clear_download_result_buckets(state, labels.as_deref());
        }
        DownloadOrigin::InstallPipeline => clear_pipeline_result_buckets(state),
    }
    let step2 = &mut state.step2;
    if origin == DownloadOrigin::Workspace && scope_tp2.is_none() && pending < assets.len() {
        step2.reset_attempted_download_asset_failures();
    } else {
        step2.reset_download_asset_failures(match origin {
            DownloadOrigin::Workspace => scope_tp2.as_deref(),
            DownloadOrigin::InstallPipeline => None,
        });
    }
    step2.update_selected_download_origin = origin;
    step2.update_selected_download_scope = scope_tp2;
    step2.update_selected_download_bytes.clear();
    step2.update_selected_download_done.clear();
    step2.update_selected_extract_progress = None;
    step2.update_selected_extract_jobs.clear();
    step2.update_selected_download_finished.clear();
    step2.update_selected_download_total = pending;
    step2.update_selected_extract_running = false;
}

fn scoped_labels(assets: &[Step2UpdateAsset], scope: &str) -> Vec<String> {
    let mut labels = assets
        .iter()
        .filter(|asset| mod_downloads::normalize_mod_download_tp2(&asset.tp_file) == scope)
        .map(|asset| asset.label.clone())
        .collect::<Vec<_>>();
    labels.dedup();
    labels
}

fn clear_pipeline_result_buckets(state: &mut WizardState) {
    state.step2.update_selected_download_failed_sources.clear();
    state.step2.update_selected_extracted_sources.clear();
    state.step2.update_selected_extract_failed_sources.clear();
}

fn clear_download_result_buckets(state: &mut WizardState, scoped_labels: Option<&[String]>) {
    let Some(labels) = scoped_labels else {
        state.step2.update_selected_downloaded_sources.clear();
        state.step2.update_selected_download_failed_sources.clear();
        state.step2.update_selected_extracted_sources.clear();
        state.step2.update_selected_extract_failed_sources.clear();
        return;
    };
    state
        .step2
        .update_selected_downloaded_sources
        .retain(|entry| {
            !labels
                .iter()
                .any(|label| entry.starts_with(&format!("{label} -> ")))
        });
    state
        .step2
        .update_selected_download_failed_sources
        .retain(|entry| {
            !labels
                .iter()
                .any(|label| entry.starts_with(&format!("{label}: ")))
        });
    state
        .step2
        .update_selected_extracted_sources
        .retain(|entry| {
            !labels
                .iter()
                .any(|label| entry.starts_with(&format!("{label} -> ")))
        });
    state
        .step2
        .update_selected_extract_failed_sources
        .retain(|entry| {
            !labels
                .iter()
                .any(|label| entry.starts_with(&format!("{label}: ")))
        });
}

pub(crate) fn poll_step2_update_download(
    state: &mut WizardState,
    step2_update_download_rx: &mut Option<Receiver<Step2UpdateDownloadEvent>>,
) -> DownloadPoll {
    let Some(rx) = step2_update_download_rx.as_ref() else {
        return DownloadPoll::Idle;
    };
    let finished = loop {
        match rx.try_recv() {
            Ok(Step2UpdateDownloadEvent::AssetProgress {
                index,
                bytes,
                total,
            }) => {
                state
                    .step2
                    .update_selected_download_bytes
                    .insert(index, (bytes, total));
            }
            Ok(Step2UpdateDownloadEvent::AssetDone {
                index,
                ok,
                final_bytes,
                total,
                error,
                archive,
            }) => {
                if !ok {
                    tracing::warn!(
                        target = "orchestrator",
                        index,
                        final_bytes,
                        ?total,
                        error = error.as_deref().unwrap_or("unknown error"),
                        "update asset download failed"
                    );
                }
                record_asset_done(state, index, ok, final_bytes, error.as_deref(), archive);
            }
            Ok(Step2UpdateDownloadEvent::Finished(result)) => break Some(result),
            Err(TryRecvError::Empty) => return DownloadPoll::Idle,
            Err(TryRecvError::Disconnected) => break None,
        }
    };

    *step2_update_download_rx = None;
    state.step2.update_selected_download_running = false;
    state.step2.update_selected_download_finished.clear();
    let Some(result) = finished else {
        state.step2.fail_unresolved_downloads();
        state.step2.update_selected_download_scope = None;
        state.step2.pending_log_ticks.clear();
        state.step2.scan_status = "Download updates failed: worker disconnected".to_string();
        return DownloadPoll::Idle;
    };
    tracing::info!(
        target = "orchestrator",
        downloaded = result.downloaded.len(),
        failed = result.failed.len(),
        "update download finished"
    );
    let downloaded = state.step2.update_selected_downloaded_sources.len();
    let failed = state.step2.update_selected_download_failed_sources.len();
    state.step2.scan_status =
        format!("Download updates finished: {downloaded} downloaded, {failed} failed");
    DownloadPoll::Finished
}

fn record_asset_done(
    state: &mut WizardState,
    index: usize,
    ok: bool,
    final_bytes: u64,
    error: Option<&str>,
    archive: Option<ResolvedArchive>,
) {
    state
        .step2
        .update_selected_download_bytes
        .insert(index, (final_bytes, Some(final_bytes)));
    state.step2.update_selected_download_done.insert(index);
    let archive_dir = PathBuf::from(state.step1.mods_archive_folder.trim());
    if let Some(asset) = state.step2.download_event_asset(index).cloned() {
        state.step2.record_download_asset_outcome(&asset, ok);
        if ok {
            let destination = archive.map_or_else(
                || archive_dir.join(archive_file_name(&asset)),
                |archive| {
                    let path = archive.path.clone();
                    state.step2.record_resolved_archive(&asset, archive);
                    path
                },
            );
            state.step2.update_selected_downloaded_sources.push(format!(
                "{} -> {}",
                asset.label,
                destination.display()
            ));
            record_finished_asset(state, &asset.tp_file);
        } else {
            state
                .step2
                .update_selected_download_failed_sources
                .push(format!(
                    "{}: {}",
                    asset.label,
                    error.unwrap_or("unknown error")
                ));
        }
    }
    let done = state.step2.update_selected_download_done.len();
    let total = state.step2.update_selected_download_total;
    state.step2.scan_status = format!("Downloading updates: {done}/{total}");
}

fn record_finished_asset(state: &mut WizardState, tp_file: &str) {
    let key = mod_downloads::normalize_mod_download_tp2(tp_file);
    let finished = &mut state.step2.update_selected_download_finished;
    if !key.is_empty() && !finished.contains(&key) {
        finished.push(key);
    }
}

fn run_download_cancellable(
    archive_dir: &Path,
    assets: &[Step2UpdateAsset],
    skipped: &HashSet<usize>,
    tx: &Sender<Step2UpdateDownloadEvent>,
    cancel: Option<&AtomicBool>,
) -> Step2UpdateDownloadResult {
    run_download_with_session(archive_dir, assets, skipped, tx, cancel, None)
}

pub(crate) fn run_download_with_session(
    archive_dir: &Path,
    assets: &[Step2UpdateAsset],
    skipped: &HashSet<usize>,
    tx: &Sender<Step2UpdateDownloadEvent>,
    cancel: Option<&AtomicBool>,
    context: Option<&RepositorySession>,
) -> Step2UpdateDownloadResult {
    run_download_inner(archive_dir, assets, skipped, tx, cancel, context, None)
}

fn run_download_inner(
    archive_dir: &Path,
    assets: &[Step2UpdateAsset],
    skipped: &HashSet<usize>,
    tx: &Sender<Step2UpdateDownloadEvent>,
    cancel: Option<&AtomicBool>,
    context: Option<&RepositorySession>,
    expected: Option<&BTreeMap<String, String>>,
) -> Step2UpdateDownloadResult {
    let mut result = Step2UpdateDownloadResult::default();
    if let Err(err) = fs::create_dir_all(archive_dir) {
        let error = format!("Mods Archive: {err}");
        for (index, asset) in assets.iter().enumerate() {
            if skipped.contains(&index) {
                continue;
            }
            let _ = tx.send(Step2UpdateDownloadEvent::AssetDone {
                index,
                ok: false,
                final_bytes: 0,
                total: None,
                error: Some(error.clone()),
                archive: None,
            });
            result.failed.push(format!("{}: {error}", asset.label));
        }
        return result;
    }
    let groups = destination_groups(archive_dir, assets, skipped);
    let archive_index = ArchiveIndex::load(archive_dir);
    let agent = crate::app::http_agent_config()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_mins(2)))
        .build()
        .new_agent();
    let next = AtomicUsize::new(0);
    let outcomes = Mutex::new(Vec::<AssetOutcome>::new());
    thread::scope(|scope| {
        for _ in 0..DOWNLOAD_POOL_SIZE.min(groups.len()) {
            scope.spawn(|| {
                while let Some(group) = groups.get(next.fetch_add(1, Ordering::SeqCst)) {
                    let target = ArchiveTarget {
                        logical: &group.destination,
                        expected_hash: group
                            .destination
                            .file_name()
                            .and_then(|name| name.to_str())
                            .and_then(|name| expected.and_then(|expected| expected.get(name)))
                            .map(String::as_str),
                        index: &archive_index,
                    };
                    let group_outcomes = if group
                        .streams
                        .iter()
                        .flat_map(|(_, members)| members)
                        .any(|&index| assets[index].resolved_repository.is_some())
                    {
                        download_gitlab_group(&agent, group, assets, tx, cancel, context, target)
                    } else {
                        download_group(&agent, group, tx, cancel, target)
                    };
                    outcomes
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(group_outcomes);
                }
            });
        }
    });
    let mut outcomes = outcomes
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    outcomes.sort_by_key(|outcome| outcome.index);
    let mut resolved = Vec::new();
    for outcome in outcomes {
        let Some(asset) = assets.get(outcome.index) else {
            continue;
        };
        match outcome.result {
            Ok(archive) => {
                result
                    .downloaded
                    .push(format!("{} -> {}", asset.label, archive.path.display()));
                resolved.push((archive_file_name(asset), archive));
            }
            Err(err) => result.failed.push(format!("{}: {err}", asset.label)),
        }
    }
    if !resolved.is_empty() {
        record_downloaded_archives(archive_dir, resolved);
    }
    result
}

#[cfg(test)]
fn part_path(destination: &Path) -> PathBuf {
    let mut name = destination.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

#[cfg(test)]
fn assert_no_owned_parts(directory: &Path) {
    assert!(fs::read_dir(directory).unwrap().all(|entry| {
        let file_name = entry.unwrap().file_name();
        let name = file_name.to_string_lossy();
        !(name.starts_with(".bio-archive-") && (name.ends_with(".part") || name.ends_with(".tmp")))
    }));
}

#[cfg(test)]
fn downloaded_archive(events: &[Step2UpdateDownloadEvent], index: usize) -> &ResolvedArchive {
    events
        .iter()
        .find_map(|event| match event {
            Step2UpdateDownloadEvent::AssetDone {
                index: member,
                archive: Some(archive),
                ..
            } if *member == index => Some(archive),
            _ => None,
        })
        .expect("success includes the resolved archive")
}

fn destination_groups(
    archive_dir: &Path,
    assets: &[Step2UpdateAsset],
    skipped: &HashSet<usize>,
) -> Vec<DownloadGroup> {
    let mut by_destination = BTreeMap::<PathBuf, Vec<usize>>::new();
    for (index, asset) in assets.iter().enumerate() {
        if skipped.contains(&index) {
            continue;
        }
        by_destination
            .entry(archive_dir.join(archive_file_name(asset)))
            .or_default()
            .push(index);
    }
    let mut groups = by_destination
        .into_iter()
        .filter_map(|(destination, indices)| {
            let leader = *indices.first()?;
            Some(DownloadGroup {
                leader,
                destination,
                streams: url_streams(assets, &indices),
            })
        })
        .collect::<Vec<_>>();
    groups.sort_by_key(|group| group.leader);
    groups
}

fn url_streams(assets: &[Step2UpdateAsset], indices: &[usize]) -> Vec<(String, Vec<usize>)> {
    let mut streams = Vec::<(String, Vec<usize>)>::new();
    for &index in indices {
        let Some(asset) = assets.get(index) else {
            continue;
        };
        if let Some((_, members)) = streams.iter_mut().find(|(url, _)| *url == asset.asset_url) {
            members.push(index);
        } else {
            streams.push((asset.asset_url.clone(), vec![index]));
        }
    }
    streams
}

fn download_group(
    agent: &ureq::Agent,
    group: &DownloadGroup,
    tx: &Sender<Step2UpdateDownloadEvent>,
    cancel: Option<&AtomicBool>,
    target: ArchiveTarget<'_>,
) -> Vec<AssetOutcome> {
    let mut outcomes = Vec::new();
    for (url, members) in &group.streams {
        let outcome = stream_to_destination(agent, url, target, members, tx, cancel);
        report_stream_outcome(outcome, members, tx, &mut outcomes);
    }
    outcomes
}

fn download_gitlab_group(
    agent: &ureq::Agent,
    group: &DownloadGroup,
    assets: &[Step2UpdateAsset],
    tx: &Sender<Step2UpdateDownloadEvent>,
    cancel: Option<&AtomicBool>,
    context: Option<&RepositorySession>,
    target: ArchiveTarget<'_>,
) -> Vec<AssetOutcome> {
    let mut outcomes = Vec::new();
    for (url, members) in &group.streams {
        let result = if members
            .iter()
            .any(|&index| assets[index].resolved_repository.is_some())
        {
            let token = AtomicBool::new(false);
            let clock = SystemGitLabClock {
                cancel: cancel.unwrap_or(&token),
            };
            let transport = UreqGitLabDownloadTransport::default();
            let api = super::app_step2_update_gitlab_http::UreqGitLabTransport::default();
            let oauth = super::app_step1_gitlab_oauth::UreqGitLabOAuthTransport::default();
            context.map_or_else(
                || {
                    Err(StreamFailure::new(
                        0,
                        None,
                        "GitLab session is unavailable".to_string(),
                    ))
                },
                |context| {
                    GitLabDownloadContext {
                        session: context,
                        client_id: super::public_client_id(),
                        oauth: &oauth,
                        api: &api,
                        clock: &clock,
                        transport: &transport,
                    }
                    .stream(url, target, members, tx)
                },
            )
        } else {
            stream_to_destination(agent, url, target, members, tx, cancel)
        };
        report_stream_outcome(result, members, tx, &mut outcomes);
    }
    outcomes
}

fn report_stream_outcome(
    result: Result<AssetTransfer, StreamFailure>,
    members: &[usize],
    tx: &Sender<Step2UpdateDownloadEvent>,
    outcomes: &mut Vec<AssetOutcome>,
) {
    let ((final_bytes, total), result) = match result {
        Ok(transfer) => (transfer.bytes, Ok(transfer.archive)),
        Err(failure) => ((failure.bytes, failure.total), Err(failure.error)),
    };
    for &index in members {
        let _ = tx.send(Step2UpdateDownloadEvent::AssetDone {
            index,
            ok: result.is_ok(),
            final_bytes,
            total,
            error: result.as_ref().err().cloned(),
            archive: result.as_ref().ok().cloned(),
        });
        outcomes.push(AssetOutcome {
            index,
            result: result.clone(),
        });
    }
}

struct GitLabDownloadContext<'a, T, A, C, D> {
    session: &'a RepositorySession,
    client_id: Option<&'a str>,
    oauth: &'a T,
    api: &'a A,
    clock: &'a C,
    transport: &'a D,
}

impl<T, A, C, D> GitLabDownloadContext<'_, T, A, C, D>
where
    T: super::app_step1_gitlab_oauth::GitLabOAuthTransport,
    A: super::app_step2_update_gitlab_http::GitLabTransport,
    C: GitLabClock,
    D: GitLabDownloadTransport,
{
    fn stream(
        &self,
        url: &str,
        target: ArchiveTarget<'_>,
        members: &[usize],
        tx: &Sender<Step2UpdateDownloadEvent>,
    ) -> Result<AssetTransfer, StreamFailure> {
        let mut failure = None;
        self.session
            .with_credentials(
                self.client_id,
                self.oauth,
                self.api,
                self.clock,
                |bearer, clock| {
                    stream_gitlab_to_destination(
                        self.transport,
                        clock,
                        bearer,
                        url,
                        target,
                        members,
                        tx,
                    )
                    .map_err(|error| {
                        let message = error.error.clone();
                        failure = Some(error);
                        message
                    })
                },
            )
            .map_err(|error| failure.unwrap_or_else(|| StreamFailure::new(0, None, error)))
    }
}

pub(crate) struct GitLabDownloadResponse {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Box<dyn Read + Send>,
}

impl GitLabDownloadResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(value.as_str()))
    }
}

pub(crate) trait GitLabDownloadTransport {
    fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabDownloadResponse, String>;
}

pub(crate) struct UreqGitLabDownloadTransport {
    agent: ureq::Agent,
}

impl Default for UreqGitLabDownloadTransport {
    fn default() -> Self {
        Self {
            agent: crate::app::http_agent_config()
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_connect(Some(Duration::from_secs(20)))
                .timeout_per_read(Some(Duration::from_mins(2)))
                .build()
                .new_agent(),
        }
    }
}

impl UreqGitLabDownloadTransport {
    pub(crate) fn request(
        &self,
        request: &GitLabHttpRequest<'_>,
    ) -> Result<ureq::RequestBuilder<ureq::typestate::WithoutBody>, String> {
        let mut outgoing = self
            .agent
            .get(
                crate::app::http_uri(request.url)
                    .map_err(|_| "GitLab download transport failed".to_string())?,
            )
            .header("User-Agent", "BIO-update-download");
        if let Some(bearer) = request.bearer {
            if !gitlab_download_bearer_allowed(request.url)
                || bearer.is_empty()
                || bearer
                    .bytes()
                    .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
            {
                return Err(
                    "GitLab download credentials require an approved API endpoint".to_string(),
                );
            }
            outgoing = outgoing.header("Authorization", format!("Bearer {bearer}"));
        }
        Ok(outgoing)
    }
}

impl GitLabDownloadTransport for UreqGitLabDownloadTransport {
    fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabDownloadResponse, String> {
        let response = self
            .request(request)?
            .call()
            .map_err(|_| "GitLab download transport failed".to_string())?;
        let headers = ["Location", "Content-Length"]
            .into_iter()
            .chain(RATE_LIMIT_HEADERS)
            .filter_map(|name| {
                crate::app::http_header(response.headers(), name)
                    .map(|value| (name.to_string(), value.to_string()))
            })
            .collect();
        Ok(GitLabDownloadResponse {
            status: response.status().as_u16(),
            headers,
            body: Box::new(response.into_body().into_reader()),
        })
    }
}

pub(crate) const GITLAB_DOWNLOAD_MAX_REDIRECTS: usize = 5;

fn gitlab_stream_response<T: GitLabDownloadTransport, C: GitLabClock>(
    transport: &T,
    clock: &C,
    bearer: Option<&str>,
    initial: &str,
) -> Result<GitLabDownloadResponse, String> {
    let mut url = initial.to_string();
    let mut visited = HashSet::new();
    let mut credentials_allowed = gitlab_download_bearer_allowed(initial);
    for hop in 0..=GITLAB_DOWNLOAD_MAX_REDIRECTS {
        if !safe_download_url(&url) || !visited.insert(url.clone()) {
            return Err("Unsafe or cyclic GitLab download redirect refused".to_string());
        }
        credentials_allowed &= gitlab_download_bearer_allowed(&url);
        require_current_download(clock)?;
        let response = transport
            .get(&GitLabHttpRequest {
                url: &url,
                bearer: if credentials_allowed { bearer } else { None },
            })
            .map_err(|_| "GitLab download transport failed".to_string())?;
        require_current_download(clock)?;
        match response.status {
            200..=299 => return Ok(response),
            301 | 302 | 303 | 307 | 308 => {
                if hop == GITLAB_DOWNLOAD_MAX_REDIRECTS { return Err("GitLab download redirect limit reached".to_string()); }
                let location = response.header("Location").filter(|value| !value.is_empty())
                    .ok_or_else(|| "GitLab download redirect has no destination".to_string())?;
                if location.chars().any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\') {
                    return Err("Unsafe GitLab download redirect refused".to_string());
                }
                let base = url::Url::parse(&url).map_err(|_| "Invalid GitLab download URL".to_string())?;
                url = base.join(location).map_err(|_| "Invalid GitLab download redirect".to_string())?.to_string();
            }
            401 | 403 if !credentials_allowed => return Err("This external or registry download requires authentication unsupported by GitLab OAuth; choose a public link or download it manually".to_string()),
            401 => return Err("GitLab download authentication was rejected; reconnect".to_string()),
            403 => return Err("GitLab download access denied; check account permissions".to_string()),
            404 => return Err("GitLab download not found or inaccessible to this account".to_string()),
            429 => return Err(rate_limit_error(|name| response.header(name), clock.now_unix())),
            _ => return Err(format!("GitLab download returned status {}", response.status)),
        }
    }
    Err("GitLab download redirect limit reached".to_string())
}

fn require_current_download(clock: &impl GitLabClock) -> Result<(), String> {
    if clock.cancelled() {
        Err("GitLab download canceled or account changed".to_string())
    } else {
        Ok(())
    }
}

fn stream_gitlab_to_destination<T: GitLabDownloadTransport, C: GitLabClock>(
    transport: &T,
    clock: &C,
    bearer: Option<&str>,
    url: &str,
    target: ArchiveTarget<'_>,
    members: &[usize],
    tx: &Sender<Step2UpdateDownloadEvent>,
) -> Result<AssetTransfer, StreamFailure> {
    let mut metrics = (0, None);
    let outcome = (|| {
        let response = gitlab_stream_response(transport, clock, bearer, url)?;
        let total = response
            .header("Content-Length")
            .and_then(|value| value.parse::<u64>().ok());
        metrics.1 = total;
        let mut reader = response.body;
        require_current_download(clock)?;
        let (part, mut file) = target
            .open()
            .map_err(|_| "GitLab download part file could not be created".to_string())?;
        send_progress(tx, members, 0, total);
        let mut buffer = vec![0_u8; READ_CHUNK];
        let (mut done, mut sent_done, mut sent_at) = (0_u64, 0_u64, Instant::now());
        loop {
            require_current_download(clock)?;
            let read = match reader.read(&mut buffer) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err("GitLab download body could not be read".to_string()),
            };
            require_current_download(clock)?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])
                .map_err(|_| "GitLab download part file could not be written".to_string())?;
            done = done.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
            metrics.0 = done;
            if done - sent_done >= BYTES_EVENT_STEP || sent_at.elapsed() >= BYTES_EVENT_INTERVAL {
                send_progress(tx, members, done, total);
                (sent_done, sent_at) = (done, Instant::now());
            }
        }
        if total.is_some_and(|total| total != done) {
            return Err("GitLab download body was incomplete".to_string());
        }
        file.flush()
            .map_err(|_| "GitLab download part file could not be flushed".to_string())?;
        drop(file);
        let archive = target.publish(&part, || require_current_download(clock))?;
        send_progress(tx, members, done, total);
        Ok(AssetTransfer {
            bytes: (done, total),
            archive,
        })
    })();
    outcome.map_err(|error| StreamFailure::new(metrics.0, metrics.1, error))
}

fn stream_to_destination(
    agent: &ureq::Agent,
    url: &str,
    target: ArchiveTarget<'_>,
    members: &[usize],
    tx: &Sender<Step2UpdateDownloadEvent>,
    cancel: Option<&AtomicBool>,
) -> Result<AssetTransfer, StreamFailure> {
    if cancel.is_some_and(|token| token.load(Ordering::Relaxed)) {
        return Err(StreamFailure::new(0, None, "Canceled".to_string()));
    }
    let response = super::app_step2_update_sentrizeal::download_request(agent, url)
        .map_err(|err| StreamFailure::new(0, None, err.to_string()))?
        .header("User-Agent", "BIO-update-download")
        .call()
        .map_err(|err| StreamFailure::new(0, None, err.to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(StreamFailure::new(
            0,
            None,
            format!("HTTP {}", status.as_u16()),
        ));
    }
    let total = crate::app::http_header(response.headers(), "Content-Length")
        .and_then(|value| value.trim().parse::<u64>().ok());
    let mut reader = response.into_body().into_reader();
    let prefix = if super::app_step2_update_sentrizeal::download_referer(url).is_some() {
        super::app_step2_update_sentrizeal::archive_prefix(&mut reader)
            .map_err(|error| StreamFailure::new(0, total, error))?
            .to_vec()
    } else {
        Vec::new()
    };
    let mut reader = io::Cursor::new(prefix).chain(reader);
    let (part, mut file) = target
        .open()
        .map_err(|err| StreamFailure::new(0, total, err.to_string()))?;
    send_progress(tx, members, 0, total);
    let mut buffer = vec![0_u8; READ_CHUNK];
    let (mut done, mut sent_done, mut sent_at) = (0_u64, 0_u64, Instant::now());
    loop {
        if cancel.is_some_and(|token| token.load(Ordering::Relaxed)) {
            return Err(StreamFailure::new(done, total, "Canceled".to_string()));
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(StreamFailure::new(done, total, err.to_string())),
        };
        file.write_all(&buffer[..read])
            .map_err(|err| StreamFailure::new(done, total, err.to_string()))?;
        done = done.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        if done - sent_done >= BYTES_EVENT_STEP || sent_at.elapsed() >= BYTES_EVENT_INTERVAL {
            send_progress(tx, members, done, total);
            (sent_done, sent_at) = (done, Instant::now());
        }
    }
    file.flush()
        .map_err(|err| StreamFailure::new(done, total, err.to_string()))?;
    drop(file);
    send_progress(tx, members, done, total);
    if total.is_some_and(|total| total != done) {
        return Err(StreamFailure::new(
            done,
            total,
            "download body was incomplete".to_string(),
        ));
    }
    let archive = target
        .publish(&part, || {
            if cancel.is_some_and(|token| token.load(Ordering::Relaxed)) {
                Err("Canceled".to_string())
            } else {
                Ok(())
            }
        })
        .map_err(|error| StreamFailure::new(done, total, error))?;
    Ok(AssetTransfer {
        bytes: (done, total),
        archive,
    })
}

fn send_progress(
    tx: &Sender<Step2UpdateDownloadEvent>,
    members: &[usize],
    bytes: u64,
    total: Option<u64>,
) {
    for &index in members {
        let _ = tx.send(Step2UpdateDownloadEvent::AssetProgress {
            index,
            bytes,
            total,
        });
    }
}

pub(crate) fn archive_file_name(asset: &Step2UpdateAsset) -> String {
    let tp2 = safe_archive_segment(&tp2_archive_name(&asset.tp_file));
    let source = safe_archive_segment(&asset.source_id);
    let tag = safe_archive_segment(&asset.tag);
    let ext = archive_extension(&asset.asset_name);
    format!("{tp2}__{source}__{tag}{ext}")
}

pub(crate) fn tp2_archive_name(tp_file: &str) -> String {
    let replaced = tp_file.replace('\\', "/");
    let file = replaced.rsplit('/').next().unwrap_or(&replaced).trim();
    let lower = file.to_ascii_lowercase();
    let without_ext = lower.strip_suffix(".tp2").unwrap_or(&lower);
    without_ext.to_string()
}

pub(crate) fn archive_extension(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for ext in [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".zip", ".7z", ".rar", ".tgz", ".tbz2", ".txz",
    ] {
        if lower.ends_with(ext) {
            return ext.to_string();
        }
    }
    ".zip".to_string()
}

pub(crate) fn safe_archive_segment(value: &str) -> String {
    let sanitized = value
        .trim()
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '@' => '-',
            _ if ch.is_control() || ch.is_whitespace() => '-',
            _ => ch,
        })
        .collect::<String>();
    let sanitized = sanitized.trim_matches([' ', '.', '-']).trim();
    if sanitized.is_empty() {
        "unknown".to_string()
    } else {
        sanitized.to_string()
    }
}

#[cfg(test)]
pub(crate) fn test_download_assets(
    agent: &ureq::Agent,
    assets: &[Step2UpdateAsset],
    destination: &Path,
) -> Vec<Result<PathBuf, String>> {
    let (tx, _rx) = mpsc::channel();
    let index = ArchiveIndex::load(destination);
    destination_groups(destination, assets, &HashSet::new())
        .iter()
        .flat_map(|group| {
            download_group(
                agent,
                group,
                &tx,
                None,
                ArchiveTarget {
                    logical: &group.destination,
                    expected_hash: None,
                    index: &index,
                },
            )
        })
        .map(|outcome| outcome.result.map(|archive| archive.path))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    struct EngineTestRoot {
        path: PathBuf,
        readonly: Vec<(PathBuf, fs::Permissions)>,
    }

    impl EngineTestRoot {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "bio_dl_engine_{}_{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let root = Self {
                path,
                readonly: Vec::new(),
            };
            fs::create_dir_all(&root.path).unwrap();
            root
        }

        fn archive_dir(&self) -> PathBuf {
            self.path.join("archives")
        }

        #[cfg(windows)]
        fn make_readonly(&mut self, file: &Path) {
            let original = fs::metadata(file).unwrap().permissions();
            let mut readonly = original.clone();
            readonly.set_readonly(true);
            self.readonly.push((file.to_path_buf(), original));
            fs::set_permissions(file, readonly).unwrap();
        }
    }

    impl Drop for EngineTestRoot {
        fn drop(&mut self) {
            for (file, original) in self.readonly.drain(..) {
                let _ = fs::set_permissions(&file, original);
            }
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[derive(Default)]
    struct FixtureLog {
        hits: Mutex<Vec<String>>,
        spans: Mutex<Vec<(String, Instant, Instant)>>,
    }

    impl FixtureLog {
        fn span(&self, path: &str) -> (Instant, Instant) {
            self.spans
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .find(|(span_path, _, _)| span_path == path)
                .map(|(_, started, last_write)| (*started, *last_write))
                .expect("request served")
        }

        fn hits(&self) -> Vec<String> {
            self.hits
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        fn hit_count(&self, path: &str) -> usize {
            self.hits().iter().filter(|hit| *hit == path).count()
        }
    }

    struct Fixture {
        base: String,
        log: Arc<FixtureLog>,
    }

    fn serve(bodies: Vec<(&'static str, Vec<u8>)>) -> Fixture {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(FixtureLog::default());
        let bodies = Arc::new(bodies);
        let server_log = Arc::clone(&log);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let bodies = Arc::clone(&bodies);
                let log = Arc::clone(&server_log);
                thread::spawn(move || answer(stream, &bodies, &log));
            }
        });
        Fixture { base, log }
    }

    fn answer(mut stream: TcpStream, bodies: &[(&'static str, Vec<u8>)], log: &FixtureLog) {
        let mut request = [0_u8; 2048];
        let read = stream.read(&mut request).unwrap_or(0);
        let path = String::from_utf8_lossy(&request[..read])
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        let started = Instant::now();
        let mut last_write = started;
        log.hits
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(path.clone());
        let name = path.rsplit('/').next().unwrap_or_default();
        let body = bodies
            .iter()
            .find(|(body_name, _)| *body_name == name)
            .map_or_else(Default::default, |(_, body)| body.clone());
        let mode = path.split('/').nth(1).unwrap_or_default();
        match mode {
            "404" => {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
            "nocl" => {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(&body);
            }
            "cut" => {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len() + 4096
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
            "slow" => {
                write_ok_header(&mut stream, body.len());
                for chunk in body.chunks(body.len().div_ceil(4).max(1)) {
                    thread::sleep(Duration::from_millis(40));
                    last_write = Instant::now();
                    let _ = stream.write_all(chunk);
                    let _ = stream.flush();
                }
            }
            _ => {
                write_ok_header(&mut stream, body.len());
                last_write = Instant::now();
                let _ = stream.write_all(&body);
            }
        }
        log.spans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((path, started, last_write));
        let _ = stream.flush();
    }

    fn write_ok_header(stream: &mut TcpStream, length: usize) {
        let header =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
        let _ = stream.write_all(header.as_bytes());
    }

    fn asset(tp_file: &str, label: &str, url: String) -> Step2UpdateAsset {
        Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: tp_file.to_string(),
            label: label.to_string(),
            source_id: "github".to_string(),
            tag: "v1".to_string(),
            asset_name: format!("{label}.zip"),
            asset_url: url,
            installed_source_ref: None,
        }
    }

    fn state_for(root: &EngineTestRoot, assets: Vec<Step2UpdateAsset>) -> WizardState {
        let mut state = WizardState::default();
        state.step1.download_archive = true;
        state.step1.mods_archive_folder = root.archive_dir().to_string_lossy().into_owned();
        state.step2.update_selected_update_assets = assets;
        state
    }

    fn destination(root: &EngineTestRoot, asset: &Step2UpdateAsset) -> PathBuf {
        root.archive_dir().join(archive_file_name(asset))
    }

    fn collect_events(
        rx: Option<&Receiver<Step2UpdateDownloadEvent>>,
    ) -> (Vec<Step2UpdateDownloadEvent>, Step2UpdateDownloadResult) {
        let rx = rx.expect("engine spawned");
        let mut events = Vec::new();
        loop {
            match rx
                .recv_timeout(Duration::from_secs(30))
                .expect("engine finishes")
            {
                Step2UpdateDownloadEvent::Finished(result) => return (events, result),
                event => events.push(event),
            }
        }
    }

    fn start_and_collect(
        state: &mut WizardState,
        skipped: &HashSet<usize>,
        origin: DownloadOrigin,
    ) -> (Vec<Step2UpdateDownloadEvent>, Step2UpdateDownloadResult) {
        let mut rx = None;
        start_step2_update_download_scoped(state, &mut rx, None, skipped, origin)
            .expect("engine starts");
        collect_events(rx.as_ref())
    }

    fn poll_until_finished(
        state: &mut WizardState,
        rx: &mut Option<Receiver<Step2UpdateDownloadEvent>>,
    ) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while poll_step2_update_download(state, rx) != DownloadPoll::Finished {
            assert!(rx.is_some(), "engine disconnected before Finished");
            assert!(Instant::now() < deadline, "engine did not finish in time");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn done_events(events: &[Step2UpdateDownloadEvent]) -> Vec<(usize, bool, Option<String>)> {
        events
            .iter()
            .filter_map(|event| match event {
                Step2UpdateDownloadEvent::AssetDone {
                    index, ok, error, ..
                } => Some((*index, *ok, error.clone())),
                _ => None,
            })
            .collect()
    }

    fn event_indices(events: &[Step2UpdateDownloadEvent]) -> Vec<usize> {
        events
            .iter()
            .filter_map(|event| match event {
                Step2UpdateDownloadEvent::AssetProgress { index, .. }
                | Step2UpdateDownloadEvent::AssetDone { index, .. } => Some(*index),
                Step2UpdateDownloadEvent::Finished(_) => None,
            })
            .collect()
    }

    fn queued(
        events: Vec<Step2UpdateDownloadEvent>,
    ) -> (
        Sender<Step2UpdateDownloadEvent>,
        Option<Receiver<Step2UpdateDownloadEvent>>,
    ) {
        let (tx, rx) = mpsc::channel();
        for event in events {
            tx.send(event).unwrap();
        }
        (tx, Some(rx))
    }

    fn done(index: usize, ok: bool, error: Option<&str>) -> Step2UpdateDownloadEvent {
        Step2UpdateDownloadEvent::AssetDone {
            index,
            ok,
            final_bytes: 10,
            total: Some(10),
            error: error.map(str::to_string),
            archive: None,
        }
    }

    #[test]
    fn install_stream_preserves_each_hash_named_archive_for_a_shared_logical_name() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![
            ("one", b"first ZIP".to_vec()),
            ("two", b"second ZIP".to_vec()),
        ]);
        let first = asset("alpha.tp2", "Alpha", format!("{}/one", fixture.base));
        let mut second = first.clone();
        second.asset_url = format!("{}/two", fixture.base);
        let mut state = state_for(&root, vec![first.clone(), second.clone()]);
        let mut rx = None;
        start_install_archive_download(&mut state, &mut rx, &HashSet::new(), &[]).unwrap();
        state.step2.update_selected_update_assets.swap(0, 1);
        poll_until_finished(&mut state, &mut rx);

        assert_eq!(fixture.log.hits(), ["/one", "/two"]);
        let first_path = &state.step2.resolved_archive(&first).unwrap().path;
        let second_path = &state.step2.resolved_archive(&second).unwrap().path;
        assert_eq!(fs::read(first_path).unwrap(), b"first ZIP");
        assert_eq!(fs::read(second_path).unwrap(), b"second ZIP");
        assert_ne!(first_path, second_path);
        assert!(!destination(&root, &first).exists());
        assert_eq!(fs::read_dir(root.archive_dir()).unwrap().count(), 3);
        assert_no_owned_parts(&root.archive_dir());
    }

    #[test]
    fn every_download_entry_uses_the_same_hash_named_archive() {
        use crate::install_runtime::archive_store::{INSTALL_LOCK_FILENAME, stored_filename};

        let root = EngineTestRoot::new();
        let fixture = serve(vec![("shared", b"shared archive".to_vec())]);
        let asset = asset("alpha.tp2", "Alpha", format!("{}/shared", fixture.base));
        let mut state = state_for(&root, vec![asset.clone()]);
        let mut workspace_rx = None;
        start_step2_update_download(&mut state, &mut workspace_rx).unwrap();
        poll_until_finished(&mut state, &mut workspace_rx);
        let workspace = state.step2.resolved_archive(&asset).unwrap().clone();

        let mut install_rx = None;
        start_install_archive_download(&mut state, &mut install_rx, &HashSet::new(), &[]).unwrap();
        let (install, _) = collect_events(install_rx.as_ref());
        assert_eq!(downloaded_archive(&install, 0), &workspace);

        let global_rx = spawn_global_download(
            root.archive_dir(),
            vec![asset.clone()],
            Arc::new(AtomicBool::new(false)),
        );
        let (global, _) = collect_events(Some(&global_rx));
        assert_eq!(downloaded_archive(&global, 0), &workspace);
        assert_eq!(fixture.log.hit_count("/shared"), 3);

        let name = archive_file_name(&asset);
        let directory = root.archive_dir();
        assert_eq!(
            workspace.path,
            directory.join(stored_filename(&name, &workspace.hash))
        );
        assert_eq!(
            ArchiveIndex::load(&directory).installed_archive(&directory, &name, &workspace.hash),
            Some(workspace)
        );
        assert!(!directory.join(name).exists());
        assert!(!directory.join(INSTALL_LOCK_FILENAME).exists());
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        assert_no_owned_parts(&directory);
    }

    #[test]
    fn verified_older_archive_is_reused_in_place() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("old", b"existing bytes".to_vec())]);
        let asset = asset("alpha.tp2", "Alpha", format!("{}/old", fixture.base));
        let older = destination(&root, &asset);
        fs::create_dir(root.archive_dir()).unwrap();
        fs::write(&older, b"existing bytes").unwrap();
        let mut state = state_for(&root, vec![asset]);
        let (events, result) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::Workspace);

        assert_eq!(result.failed, [] as [String; 0]);
        assert_eq!(downloaded_archive(&events, 0).path, older);
        assert_eq!(fs::read(older).unwrap(), b"existing bytes");
        assert_eq!(fs::read_dir(root.archive_dir()).unwrap().count(), 2);
        assert_no_owned_parts(&root.archive_dir());
    }

    #[test]
    fn scoped_workspace_refetch_invalidates_only_the_attempted_archive() {
        let root = EngineTestRoot::new();
        let fixture = serve(Vec::new());
        let retry = asset("alpha.tp2", "Alpha", format!("{}/404/alpha", fixture.base));
        let kept = asset("beta.tp2", "Beta", format!("{}/beta", fixture.base));
        let mut state = state_for(&root, vec![retry.clone(), kept.clone()]);
        let old_archive = |asset| ResolvedArchive {
            path: destination(&root, asset),
            hash: "1".repeat(32),
        };
        state
            .step2
            .record_resolved_archive(&retry, old_archive(&retry));
        state
            .step2
            .record_resolved_archive(&kept, old_archive(&kept));
        let mut rx = None;
        start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            Some("alpha".to_string()),
            &HashSet::new(),
            DownloadOrigin::Workspace,
        )
        .unwrap();
        poll_until_finished(&mut state, &mut rx);

        assert_eq!(fixture.log.hits(), ["/404/alpha"]);
        assert!(state.step2.download_asset_failed(&retry));
        assert!(state.step2.resolved_archive(&retry).is_none());
        assert_eq!(
            state.step2.resolved_archive(&kept),
            Some(&old_archive(&kept))
        );
    }

    #[test]
    fn missing_only_workspace_retry_preserves_skipped_failure() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("alpha", b"recovered archive".to_vec())]);
        let retry = asset("alpha.tp2", "Alpha", format!("{}/alpha", fixture.base));
        let skipped = asset("beta.tp2", "Beta", format!("{}/beta", fixture.base));
        let mut state = state_for(&root, vec![retry.clone(), skipped.clone()]);
        state.step2.record_download_asset_outcome(&retry, false);
        state.step2.record_download_asset_outcome(&skipped, false);

        let mut rx = None;
        start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            None,
            &HashSet::from([1]),
            DownloadOrigin::Workspace,
        )
        .unwrap();
        assert!(!state.step2.download_asset_failed(&retry));
        assert!(state.step2.download_asset_failed(&skipped));

        poll_until_finished(&mut state, &mut rx);
        assert_eq!(fixture.log.hits(), ["/alpha"]);
        assert!(state.step2.resolved_archive(&retry).is_some());
        assert!(state.step2.download_asset_failed(&skipped));
    }

    #[test]
    fn install_stream_hash_mismatch_preserves_old_archive_without_leaving_a_part() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("asset", b"replacement".to_vec())]);
        let selected = asset("alpha.tp2", "Alpha", format!("{}/asset", fixture.base));
        let destination = destination(&root, &selected);
        fs::create_dir(root.archive_dir()).unwrap();
        fs::write(&destination, b"old archive").unwrap();
        let mut state = state_for(&root, vec![selected.clone()]);
        let mut rx = None;
        let expected = [ArchiveMeta {
            name: archive_file_name(&selected),
            size: 11,
            hash: "0".repeat(32),
        }];
        start_install_archive_download(&mut state, &mut rx, &HashSet::new(), &expected).unwrap();
        poll_until_finished(&mut state, &mut rx);

        assert_eq!(fixture.log.hit_count("/asset"), 1);
        assert!(state.step2.resolved_archive(&selected).is_none());
        assert!(state.step2.download_asset_failed(&selected));
        assert!(state.step2.update_selected_download_failed_sources[0].contains("hash mismatch"));
        assert_eq!(fs::read(destination).unwrap(), b"old archive");
        assert_eq!(fs::read_dir(root.archive_dir()).unwrap().count(), 1);
    }

    #[test]
    fn sentrizeal_actual_download_rejects_empty_or_nonarchive_and_cleans_part() {
        use crate::app::app_step2_update_sentrizeal::test_support::{
            DISPOSITION, DOWNLOAD_URL, Fixture, HTML,
        };

        for body in [b"".as_slice(), b"<html>not an archive</html>".as_slice()] {
            let root = EngineTestRoot::new();
            let fixture = Fixture::new(HTML, Some(DISPOSITION), body);
            let asset = asset(
                "Sentrizeal_AA_Pack.tp2",
                "Sentrizeal",
                DOWNLOAD_URL.to_string(),
            );
            let outcomes =
                test_download_assets(&fixture.agent, std::slice::from_ref(&asset), &root.path);
            assert_eq!(outcomes.len(), 1);
            assert!(outcomes[0].is_err());
            let destination = root.path.join(archive_file_name(&asset));
            assert!(!destination.exists());
            assert_no_owned_parts(&root.path);
        }
    }

    #[test]
    fn download_pool_size_is_ten() {
        assert_eq!(DOWNLOAD_POOL_SIZE, 10);
    }

    #[test]
    fn writes_exact_path_and_bio_shaped_vectors_with_content_length() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![
            ("A", b"AAA-bytes-payload".to_vec()),
            ("B", vec![7_u8; 4096]),
        ]);
        let a = asset("AMOD/AMOD.TP2", "AMOD", format!("{}/cl/A", fixture.base));
        let b = asset("BMOD/BMOD.TP2", "BMOD", format!("{}/cl/B", fixture.base));
        let mut state = state_for(&root, vec![a.clone(), b.clone()]);

        let (events, result) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        let dest_a = &downloaded_archive(&events, 0).path;
        let dest_b = &downloaded_archive(&events, 1).path;
        assert_eq!(fs::read(dest_a).unwrap(), b"AAA-bytes-payload");
        assert_eq!(fs::read(dest_b).unwrap(), vec![7_u8; 4096]);
        assert!(!destination(&root, &a).exists() && !destination(&root, &b).exists());
        assert_no_owned_parts(&root.archive_dir());
        assert_eq!(result.failed.len(), 0);
        assert_eq!(
            result.downloaded,
            vec![
                format!("AMOD -> {}", dest_a.display()),
                format!("BMOD -> {}", dest_b.display()),
            ]
        );
    }

    #[test]
    fn no_content_length_is_graceful_indeterminate_total() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("N", b"no-content-length-body".to_vec())]);
        let a = asset("NMOD/NMOD.TP2", "NMOD", format!("{}/nocl/N", fixture.base));
        let mut state = state_for(&root, vec![a]);

        let (events, result) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        assert!(events.iter().all(|event| match event {
            Step2UpdateDownloadEvent::AssetProgress { total, .. }
            | Step2UpdateDownloadEvent::AssetDone { total, .. } => total.is_none(),
            Step2UpdateDownloadEvent::Finished(_) => true,
        }));
        assert_eq!(result.failed.len(), 0);
        assert_eq!(
            fs::read(&downloaded_archive(&events, 0).path).unwrap(),
            b"no-content-length-body"
        );
    }

    #[test]
    fn failure_records_bio_shaped_failed_and_does_not_abort_pool() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("C", b"C-good-bytes".to_vec())]);
        let good = asset("CMOD/CMOD.TP2", "CMOD", format!("{}/cl/C", fixture.base));
        let bad = asset("XMOD/XMOD.TP2", "XMOD", format!("{}/404/X", fixture.base));
        let mut state = state_for(&root, vec![good.clone(), bad]);

        let (events, result) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        let dest_good = &downloaded_archive(&events, 0).path;
        assert!(!destination(&root, &good).exists());
        assert!(dest_good.exists());
        assert_eq!(
            result.downloaded,
            vec![format!("CMOD -> {}", dest_good.display())]
        );
        assert_eq!(result.failed.len(), 1);
        assert!(result.failed[0].starts_with("XMOD: "));
    }

    #[test]
    fn empty_asset_set_finishes_cleanly() {
        let root = EngineTestRoot::new();
        let mut state = state_for(&root, Vec::new());
        let mut rx = None;

        let started = start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            None,
            &HashSet::new(),
            DownloadOrigin::InstallPipeline,
        );

        assert_eq!(started, Err(DownloadRefusal::NothingToDownload));
        assert!(rx.is_none());
        assert!(!state.step2.update_selected_download_running);
    }

    #[test]
    fn re_entry_guard_refuses_when_already_running() {
        let root = EngineTestRoot::new();
        let mut state = state_for(&root, Vec::new());
        state.step2.update_selected_download_running = true;
        state.step2.update_selected_download_scope = Some("alpha".to_string());
        state.step2.scan_status = "busy".to_string();
        let mut rx = None;

        assert_eq!(
            start_step2_update_download(&mut state, &mut rx),
            Err(DownloadRefusal::AlreadyRunning)
        );
        assert!(rx.is_none());
        assert_eq!(
            state.step2.update_selected_download_scope.as_deref(),
            Some("alpha")
        );
        assert_eq!(state.step2.scan_status, "busy");
    }

    #[test]
    fn finished_flips_flag_and_sets_status_without_bulk_assigning_vectors() {
        let mut state = WizardState::default();
        state.step2.update_selected_downloaded_sources =
            vec!["MyMod -> C:\\arch\\MyMod.zip".to_string()];
        state.step2.update_selected_download_failed_sources = vec!["BadMod: HTTP 404".to_string()];
        state.step2.update_selected_download_running = true;
        let (_tx, mut rx) = queued(vec![Step2UpdateDownloadEvent::Finished(
            Step2UpdateDownloadResult {
                downloaded: vec!["Other -> C:\\x.zip".to_string()],
                failed: vec!["Other: boom".to_string()],
            },
        )]);

        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Finished
        );

        assert!(!state.step2.update_selected_download_running);
        assert!(rx.is_none());
        assert_eq!(
            state.step2.update_selected_downloaded_sources,
            vec!["MyMod -> C:\\arch\\MyMod.zip".to_string()]
        );
        assert_eq!(
            state.step2.update_selected_download_failed_sources,
            vec!["BadMod: HTTP 404".to_string()]
        );
        assert_eq!(
            state.step2.scan_status,
            "Download updates finished: 1 downloaded, 1 failed"
        );
    }

    #[test]
    fn failed_asset_identity_survives_finished_idle_reorder_and_label_changes() {
        let failed = asset(
            "dir/setup-alpha.tp2",
            "Shared",
            "https://example.invalid/alpha.zip".to_string(),
        );
        let other = asset(
            "beta.tp2",
            "Shared",
            "https://example.invalid/beta.zip".to_string(),
        );
        let mut state = WizardState::default();
        state.step2.update_selected_update_assets = vec![failed.clone(), other];
        let (_tx, mut rx) = queued(vec![
            done(0, false, None),
            done(1, true, None),
            Step2UpdateDownloadEvent::Finished(Step2UpdateDownloadResult::default()),
        ]);
        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Finished
        );
        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Idle
        );
        state.step2.update_selected_update_assets.swap(0, 1);
        let retained = &mut state.step2.update_selected_update_assets[1];
        retained.label = "Renamed: label".to_string();
        retained.tp_file = "ALPHA.TP2".to_string();
        retained.source_id = " GITHUB ".to_string();
        assert!(
            state
                .step2
                .download_asset_failed(&state.step2.update_selected_update_assets[1])
        );
        assert!(
            !state
                .step2
                .download_asset_failed(&state.step2.update_selected_update_assets[0])
        );
        assert_eq!(
            state.step2.update_selected_download_failed_sources,
            ["Shared: unknown error"]
        );
        let (_tx, mut rx) = queued(vec![done(1, true, None)]);
        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Idle
        );
        assert!(!state.step2.download_asset_failed(&failed));
    }

    #[test]
    fn failed_asset_identity_does_not_follow_replaced_transfer_context() {
        let mut failed = asset(
            "alpha.tp2",
            "Shared",
            "https://example.invalid/alpha.zip".to_string(),
        );
        failed.installed_source_ref = Some("Main/Case".to_string());
        failed.resolved_repository = Some("https://gitlab.com/Group/Mod".to_string());
        let mut state = WizardState::default();
        state
            .step2
            .update_selected_update_assets
            .push(failed.clone());
        let (_tx, mut rx) = queued(vec![done(0, false, Some("failed")), done(99, false, None)]);
        poll_step2_update_download(&mut state, &mut rx);
        let replacements = [
            Step2UpdateAsset {
                game_tab: "BG2EE".to_string(),
                ..failed.clone()
            },
            Step2UpdateAsset {
                tp_file: "beta.tp2".to_string(),
                ..failed.clone()
            },
            Step2UpdateAsset {
                source_id: "different-source".to_string(),
                ..failed.clone()
            },
            Step2UpdateAsset {
                tag: "V1".to_string(),
                ..failed.clone()
            },
            Step2UpdateAsset {
                asset_name: "other.zip".to_string(),
                ..failed.clone()
            },
            Step2UpdateAsset {
                asset_url: "https://example.invalid/other.zip".to_string(),
                ..failed.clone()
            },
            Step2UpdateAsset {
                installed_source_ref: Some("main/Case".to_string()),
                ..failed.clone()
            },
            Step2UpdateAsset {
                installed_source_ref: None,
                ..failed.clone()
            },
            Step2UpdateAsset {
                resolved_repository: Some("https://gitlab.com/group/Mod".to_string()),
                ..failed.clone()
            },
            Step2UpdateAsset {
                resolved_repository: None,
                ..failed.clone()
            },
        ];
        for replacement in replacements {
            state.step2.update_selected_update_assets[0] = replacement;
            assert!(
                !state
                    .step2
                    .download_asset_failed(&state.step2.update_selected_update_assets[0])
            );
            assert!(state.step2.download_asset_failed(&failed));
        }
    }

    #[test]
    fn scoped_retry_clears_only_target_failed_asset_identities() {
        let alpha = asset("dir/setup-alpha.tp2", "Shared", String::new());
        let beta = asset("beta.tp2", "Shared", String::new());
        let mut state = WizardState::default();
        state.step2.update_selected_update_assets = vec![alpha.clone(), beta.clone()];
        let (_tx, mut rx) = queued(vec![done(0, false, None), done(1, false, None)]);
        poll_step2_update_download(&mut state, &mut rx);
        let mut retried = alpha.clone();
        retried.source_id = "new-source".to_string();
        retried.installed_source_ref = Some("new-ref".to_string());
        let assets = vec![beta.clone(), retried.clone()];
        state.step2.update_selected_update_assets = assets.clone();
        reset_run_state(
            &mut state,
            &assets,
            Some("alpha".to_string()),
            DownloadOrigin::Workspace,
            1,
        );
        assert!(!state.step2.download_asset_failed(&alpha));
        assert!(!state.step2.download_asset_failed(&retried));
        assert!(state.step2.download_asset_failed(&beta));
        let (_tx, mut rx) = queued(vec![
            done(1, true, None),
            Step2UpdateDownloadEvent::Finished(Step2UpdateDownloadResult::default()),
        ]);
        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Finished
        );
        assert!(!state.step2.download_asset_failed(&retried));
        assert!(state.step2.download_asset_failed(&beta));
    }

    #[test]
    fn full_and_pipeline_resets_clear_all_failed_asset_identities() {
        for origin in [DownloadOrigin::Workspace, DownloadOrigin::InstallPipeline] {
            let alpha = asset("alpha.tp2", "Shared", String::new());
            let beta = asset("beta.tp2", "Shared", String::new());
            let assets = vec![alpha.clone(), beta.clone()];
            let mut state = WizardState::default();
            state.step2.update_selected_update_assets = assets.clone();
            let (_tx, mut rx) = queued(vec![done(0, false, None), done(1, false, None)]);
            poll_step2_update_download(&mut state, &mut rx);
            let scope = (origin == DownloadOrigin::InstallPipeline).then(|| "alpha".to_string());
            reset_run_state(&mut state, &assets, scope, origin, 2);
            assert!(!state.step2.download_asset_failed(&alpha));
            assert!(!state.step2.download_asset_failed(&beta));
        }
    }

    #[test]
    fn asset_done_carries_error_string_for_per_asset_failed_push() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("D", b"D-good".to_vec())]);
        let good = asset("DMOD/DMOD.TP2", "DMOD", format!("{}/cl/D", fixture.base));
        let bad = asset("EMOD/EMOD.TP2", "EMOD", format!("{}/404/E", fixture.base));
        let mut state = state_for(&root, vec![good, bad]);

        let (events, _) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        let mut dones = done_events(&events);
        dones.sort_by_key(|(index, _, _)| *index);
        assert_eq!(dones.len(), 2);
        assert_eq!(dones[0], (0, true, None));
        assert!(!dones[1].1);
        assert!(dones[1].2.as_deref().is_some_and(|err| !err.is_empty()));
    }

    #[test]
    fn scoped_download_keeps_other_mods_results() {
        let mut state = WizardState::default();
        state.step2.update_selected_downloaded_sources =
            vec!["Alpha -> C:\\a".to_string(), "Beta -> C:\\b".to_string()];
        state.step2.update_selected_download_failed_sources = vec!["Alpha: err".to_string()];
        state.step2.update_selected_extracted_sources = vec!["Alpha -> C:\\a2".to_string()];
        state.step2.update_selected_extract_failed_sources = vec!["Alpha: err2".to_string()];

        clear_download_result_buckets(&mut state, Some(&["Alpha".to_string()]));

        assert_eq!(
            state.step2.update_selected_downloaded_sources,
            vec!["Beta -> C:\\b".to_string()]
        );
        assert_eq!(state.step2.update_selected_download_failed_sources.len(), 0);
        assert_eq!(state.step2.update_selected_extracted_sources.len(), 0);
        assert_eq!(state.step2.update_selected_extract_failed_sources.len(), 0);
    }

    #[test]
    fn full_download_still_clears_every_result_bucket() {
        let mut state = WizardState::default();
        state.step2.update_selected_downloaded_sources = vec!["Alpha -> C:\\a".to_string()];
        state.step2.update_selected_download_failed_sources = vec!["Beta: err".to_string()];
        state.step2.update_selected_extracted_sources = vec!["Gamma -> C:\\g".to_string()];
        state.step2.update_selected_extract_failed_sources = vec!["Delta: err".to_string()];

        clear_download_result_buckets(&mut state, None);

        assert_eq!(state.step2.update_selected_downloaded_sources.len(), 0);
        assert_eq!(state.step2.update_selected_download_failed_sources.len(), 0);
        assert_eq!(state.step2.update_selected_extracted_sources.len(), 0);
        assert_eq!(state.step2.update_selected_extract_failed_sources.len(), 0);
    }

    #[test]
    fn failed_asset_is_not_recorded_as_finished() {
        let mut state = WizardState::default();
        state.step2.update_selected_update_assets = vec![
            asset("a.tp2", "A", String::new()),
            asset("b.tp2", "B", String::new()),
        ];
        state.step2.update_selected_download_running = true;
        let (_tx, mut rx) = queued(vec![done(0, false, Some("HTTP 404")), done(1, true, None)]);

        poll_step2_update_download(&mut state, &mut rx);

        assert_eq!(
            state.step2.update_selected_download_finished,
            vec!["b".to_string()]
        );
    }

    #[test]
    fn scoped_download_completion_appends_results() {
        let mut state = WizardState::default();
        state.step1.mods_archive_folder = "C:\\arch".to_string();
        state.step2.update_selected_update_assets =
            vec![asset("alpha.tp2", "Alpha", String::new())];
        state.step2.update_selected_download_scope = Some("alpha".to_string());
        state.step2.update_selected_downloaded_sources = vec!["Beta -> C:\\b".to_string()];
        let dest = PathBuf::from("C:\\arch").join(archive_file_name(
            &state.step2.update_selected_update_assets[0],
        ));
        let (_tx, mut rx) = queued(vec![
            done(0, true, None),
            Step2UpdateDownloadEvent::Finished(Step2UpdateDownloadResult::default()),
        ]);

        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Finished
        );

        assert_eq!(
            state.step2.update_selected_downloaded_sources,
            vec![
                "Beta -> C:\\b".to_string(),
                format!("Alpha -> {}", dest.display())
            ]
        );
    }

    #[test]
    fn same_destination_same_url_downloads_once_and_reports_every_index() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("S", b"shared-archive".to_vec())]);
        let url = format!("{}/slow/S", fixture.base);
        let first = asset("SMOD/SMOD.TP2", "SMOD", url.clone());
        let second = Step2UpdateAsset {
            game_tab: "BG2EE".to_string(),
            ..asset("SMOD/SMOD.TP2", "SMOD", url)
        };
        let logical = destination(&root, &first);
        let mut state = state_for(&root, vec![first.clone(), second.clone()]);
        let mut rx = None;

        start_step2_update_download(&mut state, &mut rx).expect("engine starts");
        poll_until_finished(&mut state, &mut rx);

        let dest = &state.step2.resolved_archive(&first).unwrap().path;
        assert_eq!(fixture.log.hit_count("/slow/S"), 1);
        assert_eq!(fs::read(dest).unwrap(), b"shared-archive");
        assert_eq!(state.step2.resolved_archive(&second).unwrap().path, *dest);
        assert!(!logical.exists());
        assert_eq!(
            state.step2.update_selected_download_done,
            [0, 1].into_iter().collect()
        );
        let line = format!("SMOD -> {}", dest.display());
        assert_eq!(
            state.step2.update_selected_downloaded_sources,
            vec![line.clone(), line]
        );
    }

    #[test]
    fn same_destination_different_urls_stream_in_order_never_concurrently() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("P", vec![1_u8; 2048]), ("Q", vec![2_u8; 2048])]);
        let first = asset("TMOD/TMOD.TP2", "TMOD", format!("{}/slow/P", fixture.base));
        let second = Step2UpdateAsset {
            game_tab: "BG2EE".to_string(),
            ..asset("TMOD/TMOD.TP2", "TMOD", format!("{}/slow/Q", fixture.base))
        };
        let dest = destination(&root, &first);
        let mut state = state_for(&root, vec![first, second]);

        let (events, result) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::Workspace);

        assert_eq!(
            fixture.log.hits(),
            vec!["/slow/P".to_string(), "/slow/Q".to_string()]
        );
        let (_, first_last_write) = fixture.log.span("/slow/P");
        let (second_started, _) = fixture.log.span("/slow/Q");
        assert!(
            second_started >= first_last_write,
            "the second URL of a group is requested only after the first stream completes"
        );
        assert!(!dest.exists());
        assert_eq!(
            fs::read(&downloaded_archive(&events, 0).path).unwrap(),
            vec![1_u8; 2048]
        );
        assert_eq!(
            fs::read(&downloaded_archive(&events, 1).path).unwrap(),
            vec![2_u8; 2048]
        );
        assert_eq!(done_events(&events), vec![(0, true, None), (1, true, None)]);
        assert_eq!(result.downloaded.len(), 2);
    }

    #[test]
    fn failed_stream_removes_its_part_file_and_leaves_the_archive_path_alone() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("X", vec![9_u8; 64])]);
        let a = asset("XMOD/XMOD.TP2", "XMOD", format!("{}/cut/X", fixture.base));
        let dest = destination(&root, &a);
        fs::create_dir_all(root.archive_dir()).unwrap();
        fs::write(&dest, b"old-archive").unwrap();
        let mut state = state_for(&root, vec![a]);

        let (events, result) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        assert!(matches!(
            done_events(&events).as_slice(),
            [(0, false, Some(_))]
        ));
        assert_no_owned_parts(&root.archive_dir());
        assert_eq!(fs::read(&dest).unwrap(), b"old-archive");
        assert_eq!(result.downloaded.len(), 0);
        assert_eq!(result.failed.len(), 1);
    }

    #[test]
    fn failed_request_keeps_an_existing_archive() {
        let root = EngineTestRoot::new();
        let fixture = serve(Vec::new());
        let a = asset(
            "DEAD/DEAD.TP2",
            "DEAD",
            format!("{}/404/DEAD", fixture.base),
        );
        let dest = destination(&root, &a);
        fs::create_dir_all(root.archive_dir()).unwrap();
        fs::write(&dest, b"kept").unwrap();
        let mut state = state_for(&root, vec![a]);

        let (events, _) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        assert!(matches!(
            done_events(&events).as_slice(),
            [(0, false, Some(_))]
        ));
        assert_eq!(fs::read(&dest).unwrap(), b"kept");
        assert_no_owned_parts(&root.archive_dir());
    }

    #[test]
    fn later_url_failure_in_a_group_keeps_the_earlier_archive() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("G", b"good-first".to_vec())]);
        let first = asset("GMOD/GMOD.TP2", "GMOD", format!("{}/cl/G", fixture.base));
        let second = Step2UpdateAsset {
            game_tab: "BG2EE".to_string(),
            ..asset("GMOD/GMOD.TP2", "GMOD", format!("{}/404/G", fixture.base))
        };
        let dest = destination(&root, &first);
        let mut state = state_for(&root, vec![first, second]);

        let (events, _) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        let dones = done_events(&events);
        assert_eq!(dones.len(), 2);
        assert_eq!(dones[0], (0, true, None));
        assert!(!dones[1].1 && dones[1].0 == 1);
        assert_eq!(
            fs::read(&downloaded_archive(&events, 0).path).unwrap(),
            b"good-first"
        );
        assert!(!dest.exists());
        assert_no_owned_parts(&root.archive_dir());
    }

    #[cfg(windows)]
    #[test]
    fn occupied_hash_target_reports_the_asset_as_failed_and_keeps_existing_archives() {
        use crate::install_runtime::archive_store::{hash_file, stored_filename};

        let mut root = EngineTestRoot::new();
        let fixture = serve(vec![("R", b"new-archive-bytes".to_vec())]);
        let a = asset("RMOD/RMOD.TP2", "RMOD", format!("{}/cl/R", fixture.base));
        let dest = destination(&root, &a);
        fs::create_dir_all(root.archive_dir()).unwrap();
        fs::write(&dest, b"old-archive").unwrap();
        let downloaded_bytes = root.path.join("incoming-bytes");
        fs::write(&downloaded_bytes, b"new-archive-bytes").unwrap();
        let hash = hash_file(&downloaded_bytes).unwrap();
        let occupied = dest.with_file_name(stored_filename(&archive_file_name(&a), &hash));
        fs::write(&occupied, b"other archive").unwrap();
        root.make_readonly(&occupied);
        let mut state = state_for(&root, vec![a]);

        let (events, result) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        assert_eq!(fixture.log.hit_count("/cl/R"), 1);
        assert!(matches!(
            done_events(&events).as_slice(),
            [(0, false, Some(_))]
        ));
        assert_no_owned_parts(&root.archive_dir());
        assert_eq!(fs::read(&dest).unwrap(), b"old-archive");
        assert_eq!(fs::read(&occupied).unwrap(), b"other archive");
        assert_eq!(result.downloaded.len(), 0);
        assert_eq!(result.failed.len(), 1);
    }

    #[test]
    fn failed_run_leaves_other_partial_files_alone() {
        let root = EngineTestRoot::new();
        let fixture = serve(Vec::new());
        let skipped_asset = asset("KMOD/KMOD.TP2", "KMOD", format!("{}/404/K", fixture.base));
        let fetched = asset("LMOD/LMOD.TP2", "LMOD", format!("{}/404/L", fixture.base));
        fs::create_dir_all(root.archive_dir()).unwrap();
        let stale_skipped = part_path(&destination(&root, &skipped_asset));
        let stale_fetched = part_path(&destination(&root, &fetched));
        let unrelated = root.archive_dir().join("someone_else.zip.part");
        for stale in [&stale_skipped, &stale_fetched, &unrelated] {
            fs::write(stale, b"stale").unwrap();
        }
        let mut state = state_for(&root, vec![skipped_asset, fetched]);

        start_and_collect(
            &mut state,
            &HashSet::from([0]),
            DownloadOrigin::InstallPipeline,
        );

        for stale in [stale_skipped, stale_fetched, unrelated] {
            assert_eq!(fs::read(stale).unwrap(), b"stale");
        }
        assert_no_owned_parts(&root.archive_dir());
    }

    #[test]
    fn pipeline_nothing_to_download_refusal_leaves_origin_scope_and_cleared_buckets_in_place() {
        let root = EngineTestRoot::new();
        let mut state = state_for(&root, vec![asset("a.tp2", "A", "http://x/a".to_string())]);
        state.step2.update_selected_download_scope = Some("leftover".to_string());
        state.step2.update_selected_downloaded_sources = vec!["A -> C:\\a.zip".to_string()];
        state.step2.update_selected_download_failed_sources = vec!["B: err".to_string()];
        state.step2.update_selected_extracted_sources = vec!["C -> C:\\c".to_string()];
        state.step2.update_selected_extract_failed_sources = vec!["D: err".to_string()];
        state
            .step2
            .update_selected_download_bytes
            .insert(4, (1, None));
        state.step2.update_selected_download_done.insert(4);
        let mut rx = None;

        let started = start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            None,
            &HashSet::from([0]),
            DownloadOrigin::InstallPipeline,
        );

        assert_eq!(started, Err(DownloadRefusal::NothingToDownload));
        assert!(rx.is_none());
        let step2 = &state.step2;
        assert_eq!(
            step2.update_selected_download_origin,
            DownloadOrigin::InstallPipeline
        );
        assert_eq!(step2.update_selected_download_scope, None);
        assert_eq!(
            step2.update_selected_downloaded_sources,
            vec!["A -> C:\\a.zip".to_string()]
        );
        assert_eq!(step2.update_selected_download_failed_sources.len(), 0);
        assert_eq!(step2.update_selected_extracted_sources.len(), 0);
        assert_eq!(step2.update_selected_extract_failed_sources.len(), 0);
        assert_eq!(step2.update_selected_download_bytes.len(), 0);
        assert_eq!(step2.update_selected_download_done.len(), 0);
        assert!(!step2.update_selected_download_running);
        assert!(!root.archive_dir().exists());
    }

    #[test]
    fn workspace_nothing_to_download_refusal_leaves_every_bucket_untouched() {
        let root = EngineTestRoot::new();
        let mut state = state_for(&root, vec![asset("a.tp2", "A", "http://x/a".to_string())]);
        state.step2.update_selected_downloaded_sources = vec!["A -> C:\\a.zip".to_string()];
        state.step2.update_selected_download_failed_sources = vec!["B: err".to_string()];
        state.step2.update_selected_extracted_sources = vec!["A -> C:\\mods\\a".to_string()];
        state.step2.update_selected_extract_failed_sources = vec!["D: err".to_string()];
        state
            .step2
            .update_selected_download_bytes
            .insert(0, (5, Some(5)));
        state.step2.update_selected_download_done.insert(0);
        state
            .step2
            .update_selected_download_finished
            .push("a".to_string());
        state.step2.update_selected_download_origin = DownloadOrigin::InstallPipeline;
        state.step2.update_selected_extract_progress = Some((11, 11));
        state
            .step2
            .update_selected_extract_jobs
            .entry("a".to_string())
            .or_default()
            .done = 1;
        let before = state.step2.clone();
        let mut rx = None;

        let started = start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            Some("zzz".to_string()),
            &HashSet::new(),
            DownloadOrigin::Workspace,
        );

        assert_eq!(started, Err(DownloadRefusal::NothingToDownload));
        assert!(rx.is_none());
        let step2 = &state.step2;
        assert_eq!(step2.update_selected_download_scope, None);
        assert_eq!(step2.scan_status, "No update archives to download");
        assert_eq!(
            step2.update_selected_downloaded_sources,
            before.update_selected_downloaded_sources
        );
        assert_eq!(
            step2.update_selected_download_failed_sources,
            before.update_selected_download_failed_sources
        );
        assert_eq!(
            step2.update_selected_extracted_sources,
            before.update_selected_extracted_sources
        );
        assert_eq!(
            step2.update_selected_extract_failed_sources,
            before.update_selected_extract_failed_sources
        );
        assert_eq!(
            step2.update_selected_download_bytes,
            before.update_selected_download_bytes
        );
        assert_eq!(
            step2.update_selected_download_done,
            before.update_selected_download_done
        );
        assert_eq!(
            step2.update_selected_download_finished,
            before.update_selected_download_finished
        );
        assert_eq!(
            step2.update_selected_download_origin,
            DownloadOrigin::InstallPipeline
        );
        assert_eq!(step2.update_selected_extract_progress, Some((11, 11)));
        assert_eq!(
            step2.update_selected_extract_jobs,
            before.update_selected_extract_jobs
        );
    }

    #[test]
    fn stream_start_emits_a_zero_byte_progress_event() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("Z", vec![3_u8; 1024])]);
        let a = asset("ZMOD/ZMOD.TP2", "ZMOD", format!("{}/slow/Z", fixture.base));
        let mut state = state_for(&root, vec![a]);

        let (events, _) =
            start_and_collect(&mut state, &HashSet::new(), DownloadOrigin::InstallPipeline);

        assert!(matches!(
            events.first(),
            Some(Step2UpdateDownloadEvent::AssetProgress {
                index: 0,
                bytes: 0,
                total: Some(1024),
            })
        ));
        assert!(matches!(
            events.iter().rev().nth(1),
            Some(Step2UpdateDownloadEvent::AssetProgress {
                index: 0,
                bytes: 1024,
                ..
            })
        ));
    }

    #[test]
    fn skipped_indices_emit_no_events() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("A", b"a".to_vec()), ("B", b"b".to_vec())]);
        let a = asset("AMOD/AMOD.TP2", "AMOD", format!("{}/cl/A", fixture.base));
        let b = asset("BMOD/BMOD.TP2", "BMOD", format!("{}/cl/B", fixture.base));
        let mut state = state_for(&root, vec![a, b]);

        let (events, result) = start_and_collect(
            &mut state,
            &HashSet::from([0]),
            DownloadOrigin::InstallPipeline,
        );

        assert_ne!(events.len(), 0);
        assert!(event_indices(&events).iter().all(|index| *index == 1));
        assert_eq!(fixture.log.hits(), vec!["/cl/B".to_string()]);
        assert_eq!(result.downloaded.len(), 1);
        assert!(result.downloaded[0].starts_with("BMOD -> "));
    }

    #[test]
    fn scoped_start_reports_absolute_indices() {
        let root = EngineTestRoot::new();
        let fixture = serve(vec![("M7", b"seven".to_vec())]);
        let assets = (0..11)
            .map(|n| {
                asset(
                    &format!("mod{n}/setup-mod{n}.tp2"),
                    &format!("Mod{n}"),
                    format!("{}/cl/M{n}", fixture.base),
                )
            })
            .collect::<Vec<_>>();
        let logical = destination(&root, &assets[7]);
        let mut state = state_for(&root, assets);
        state.step2.update_selected_extract_progress = Some((11, 11));
        state
            .step2
            .update_selected_extract_jobs
            .entry("mod7".to_string())
            .or_default()
            .done = 1;
        let mut rx = None;

        start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            Some("mod7".to_string()),
            &HashSet::new(),
            DownloadOrigin::Workspace,
        )
        .expect("engine starts");
        assert_eq!(state.step2.scan_status, "Downloading updates: 0/1");
        assert_eq!(state.step2.update_selected_extract_progress, None);
        assert_eq!(state.step2.update_selected_extract_jobs.len(), 0);
        let (events, result) = collect_events(rx.as_ref());

        assert_ne!(events.len(), 0);
        assert!(event_indices(&events).iter().all(|index| *index == 7));
        let dest = downloaded_archive(&events, 7).path.clone();
        assert!(!logical.exists());
        assert_eq!(
            result.downloaded,
            vec![format!("Mod7 -> {}", dest.display())]
        );
        let (_tx, mut rx) = queued(events);
        poll_step2_update_download(&mut state, &mut rx);
        assert_eq!(
            state.step2.update_selected_downloaded_sources,
            vec![format!("Mod7 -> {}", dest.display())]
        );
        assert_eq!(
            state.step2.update_selected_download_finished,
            vec!["mod7".to_string()]
        );
        assert_eq!(
            state
                .step2
                .resolved_archive(&state.step2.update_selected_update_assets[7])
                .unwrap()
                .path,
            dest
        );
    }

    #[test]
    fn pipeline_start_keeps_skip_hit_downloaded_entries() {
        use crate::install_runtime::archive_store::stored_filename;

        let root = EngineTestRoot::new();
        let fixture = serve(vec![("B", b"b-bytes".to_vec())]);
        let a = asset("AMOD/AMOD.TP2", "AMOD", format!("{}/cl/A", fixture.base));
        let b = asset("BMOD/BMOD.TP2", "BMOD", format!("{}/cl/B", fixture.base));
        let seeded = format!("AMOD -> {}", destination(&root, &a).display());
        let mut state = state_for(&root, vec![a, b]);
        state.step2.update_selected_downloaded_sources = vec![seeded.clone()];
        let mut rx = None;

        start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            None,
            &HashSet::from([0]),
            DownloadOrigin::InstallPipeline,
        )
        .expect("engine starts");
        assert_eq!(
            state.step2.update_selected_downloaded_sources,
            vec![seeded.clone()]
        );
        poll_until_finished(&mut state, &mut rx);

        let b = &state.step2.update_selected_update_assets[1];
        let archive = state.step2.resolved_archive(b).unwrap();
        assert_eq!(
            archive.path,
            root.archive_dir()
                .join(stored_filename(&archive_file_name(b), &archive.hash))
        );
        assert_eq!(fs::read(&archive.path).unwrap(), b"b-bytes");
        assert_eq!(
            state.step2.update_selected_downloaded_sources,
            vec![seeded, format!("BMOD -> {}", archive.path.display())]
        );
    }

    #[test]
    fn pipeline_start_clears_a_leftover_scope() {
        let root = EngineTestRoot::new();
        let fixture = serve(Vec::new());
        let a = asset("AMOD/AMOD.TP2", "AMOD", format!("{}/404/A", fixture.base));
        let mut state = state_for(&root, vec![a]);
        state.step2.update_selected_download_scope = Some("amod".to_string());
        state.step2.update_selected_extract_progress = Some((11, 11));
        state
            .step2
            .update_selected_extract_jobs
            .entry("amod".to_string())
            .or_default()
            .done = 1;
        let mut rx = None;

        start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            None,
            &HashSet::new(),
            DownloadOrigin::InstallPipeline,
        )
        .expect("engine starts");
        assert_eq!(state.step2.update_selected_download_scope, None);
        assert_eq!(state.step2.update_selected_extract_progress, None);
        assert_eq!(state.step2.update_selected_extract_jobs.len(), 0);
        assert_eq!(
            state.step2.update_selected_download_origin,
            DownloadOrigin::InstallPipeline
        );
        poll_until_finished(&mut state, &mut rx);
        assert_eq!(state.step2.update_selected_download_scope, None);
    }

    #[test]
    fn reset_run_state_clears_the_extract_tally() {
        let root = EngineTestRoot::new();
        let fixture = serve(Vec::new());
        let a = asset("AMOD/AMOD.TP2", "AMOD", format!("{}/404/A", fixture.base));
        let mut state = state_for(&root, vec![a]);
        state
            .step2
            .update_selected_extract_jobs
            .entry("amod".to_string())
            .or_default()
            .total = 2;
        let mut rx = None;

        start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            Some("amod".to_string()),
            &HashSet::new(),
            DownloadOrigin::Workspace,
        )
        .expect("engine starts");

        assert_eq!(state.step2.update_selected_extract_jobs.len(), 0);
        poll_until_finished(&mut state, &mut rx);
        assert_eq!(state.step2.update_selected_extract_jobs.len(), 0);
    }

    #[test]
    fn poll_returns_finished_once_and_starts_no_extract() {
        let mut state = WizardState::default();
        state.step2.update_selected_download_running = true;
        state
            .step2
            .update_selected_download_bytes
            .insert(0, (4, Some(4)));
        state.step2.update_selected_download_done.insert(0);
        let (_tx, mut rx) = queued(vec![Step2UpdateDownloadEvent::Finished(
            Step2UpdateDownloadResult::default(),
        )]);

        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Finished
        );
        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Idle
        );
        assert!(!state.step2.update_selected_extract_running);
        assert_eq!(
            state.step2.scan_status,
            "Download updates finished: 0 downloaded, 0 failed"
        );
        assert_eq!(
            state.step2.update_selected_download_bytes.get(&0),
            Some(&(4, Some(4)))
        );
        assert!(state.step2.update_selected_download_done.contains(&0));
    }

    #[test]
    fn failed_asset_enters_the_done_set() {
        let mut state = WizardState::default();
        state.step2.update_selected_update_assets = vec![asset("a.tp2", "A", String::new())];
        state.step2.update_selected_download_running = true;
        state.step2.update_selected_download_total = 1;
        let (_tx, mut rx) = queued(vec![done(0, false, None)]);

        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Idle
        );

        assert!(state.step2.update_selected_download_done.contains(&0));
        assert_eq!(
            state.step2.update_selected_download_bytes.get(&0),
            Some(&(10, Some(10)))
        );
        assert_eq!(state.step2.update_selected_download_finished.len(), 0);
        assert_eq!(
            state.step2.update_selected_download_failed_sources,
            vec!["A: unknown error".to_string()]
        );
        assert_eq!(state.step2.scan_status, "Downloading updates: 1/1");
    }

    #[test]
    fn archive_folder_failure_marks_every_pending_asset_failed() {
        let root = EngineTestRoot::new();
        fs::write(root.archive_dir(), b"not-a-folder").unwrap();
        let skipped_asset = asset("KMOD/KMOD.TP2", "KMOD", "http://127.0.0.1:9/K".to_string());
        let pending = asset("LMOD/LMOD.TP2", "LMOD", "http://127.0.0.1:9/L".to_string());
        let mut state = state_for(&root, vec![skipped_asset, pending]);
        let mut rx = None;

        start_step2_update_download_scoped(
            &mut state,
            &mut rx,
            None,
            &HashSet::from([0]),
            DownloadOrigin::InstallPipeline,
        )
        .expect("engine starts");
        let (events, result) = collect_events(rx.as_ref());

        let dones = done_events(&events);
        assert_eq!(dones.len(), 1);
        assert_eq!((dones[0].0, dones[0].1), (1, false));
        let error = dones[0].2.clone().expect("error carried");
        assert!(error.starts_with("Mods Archive: "));
        assert_eq!(result.failed, vec![format!("LMOD: {error}")]);

        let (_tx, mut queued_rx) = queued(events);
        assert_eq!(
            poll_step2_update_download(&mut state, &mut queued_rx),
            DownloadPoll::Idle
        );
        assert_eq!(state.step2.scan_status, "Downloading updates: 1/1");
        assert_eq!(
            state.step2.update_selected_download_done,
            std::collections::BTreeSet::from([1])
        );
        assert_eq!(
            state.step2.update_selected_download_failed_sources,
            vec![format!("LMOD: {error}")]
        );

        let (_tx, mut finished_rx) = queued(vec![Step2UpdateDownloadEvent::Finished(result)]);
        assert_eq!(
            poll_step2_update_download(&mut state, &mut finished_rx),
            DownloadPoll::Finished
        );
        assert_eq!(
            state.step2.scan_status,
            "Download updates finished: 0 downloaded, 1 failed"
        );
        assert_eq!(state.step2.update_selected_downloaded_sources.len(), 0);
    }

    #[test]
    fn disconnected_worker_keeps_the_byte_map_and_clears_the_scope() {
        let mut state = WizardState::default();
        state.step2.update_selected_download_running = true;
        state.step2.pending_log_ticks = std::collections::BTreeSet::from(["a".to_string()]);
        state.step2.update_selected_download_scope = Some("a".to_string());
        let (tx, rx) = mpsc::channel();
        tx.send(Step2UpdateDownloadEvent::AssetProgress {
            index: 0,
            bytes: 3,
            total: Some(9),
        })
        .unwrap();
        drop(tx);
        let mut rx = Some(rx);

        assert_eq!(
            poll_step2_update_download(&mut state, &mut rx),
            DownloadPoll::Idle
        );

        assert!(rx.is_none());
        assert!(!state.step2.update_selected_download_running);
        assert!(state.step2.pending_log_ticks.is_empty());
        assert_eq!(state.step2.update_selected_download_scope, None);
        assert_eq!(
            state.step2.update_selected_download_bytes.get(&0),
            Some(&(3, Some(9)))
        );
        assert_eq!(
            state.step2.scan_status,
            "Download updates failed: worker disconnected"
        );
    }

    #[test]
    fn working_folders_download_refuses_global_and_effective_overlaps_before_workers_or_writes() {
        let root = EngineTestRoot::new();
        for effective in [false, true] {
            let mut state = state_for(&root, Vec::new());
            state.step1.global_mods_folder =
                root.path.join("global").to_string_lossy().into_owned();
            state.step1.mods_folder = root.path.join("mods").to_string_lossy().into_owned();
            state.step1.mods_backup_folder =
                root.path.join("backup").to_string_lossy().into_owned();
            if effective {
                state
                    .step1
                    .mods_folder
                    .clone_from(&state.step1.mods_archive_folder);
            } else {
                state.step1.global_mods_folder = root
                    .archive_dir()
                    .join("inside")
                    .to_string_lossy()
                    .into_owned();
            }
            state.step2.update_selected_download_scope = Some("sentinel".to_string());
            let mut rx = None;
            assert!(matches!(
                start_step2_update_download_scoped(
                    &mut state,
                    &mut rx,
                    None,
                    &HashSet::new(),
                    DownloadOrigin::Workspace
                ),
                Err(DownloadRefusal::InvalidWorkingFolders)
            ));
            assert!(rx.is_none());
            assert!(!state.step2.update_selected_download_running);
            assert_eq!(
                state.step2.update_selected_download_scope.as_deref(),
                Some("sentinel")
            );
            assert!(state.step2.scan_status.contains("must be separate"));
            assert!(!root.archive_dir().exists());
            assert_eq!(fs::read_dir(&root.path).unwrap().count(), 0);
        }
    }
}

#[cfg(test)]
pub(super) mod gitlab_gl5_tests {
    use super::*;
    use crate::app::app_step1_gitlab_oauth::gitlab_auth_tests::{
        ACCESS, CLIENT, Clock, REFRESH, Script, record, token,
    };
    use crate::app::{GitLabAuthTestStore as Store, gitlab_auth_test_session as session};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    pub(in crate::app) struct Root(pub(in crate::app) PathBuf);

    impl Root {
        pub(in crate::app) fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "bio_gitlab_gl5_{}_{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct Transport {
        replies: RefCell<VecDeque<Result<GitLabDownloadResponse, String>>>,
        calls: RefCell<Vec<(String, Option<String>)>>,
    }

    impl Transport {
        fn reply(&self, status: u16, headers: &[(&str, &str)], bytes: &[u8]) {
            self.replies
                .borrow_mut()
                .push_back(Ok(GitLabDownloadResponse {
                    status,
                    headers: headers
                        .iter()
                        .map(|(key, value)| (key.to_string(), value.to_string()))
                        .collect(),
                    body: Box::new(io::Cursor::new(bytes.to_vec())),
                }));
        }

        fn finish(&self) {
            assert!(self.replies.borrow().is_empty());
        }
    }

    impl GitLabDownloadTransport for Transport {
        fn get(&self, request: &GitLabHttpRequest<'_>) -> Result<GitLabDownloadResponse, String> {
            let outgoing = UreqGitLabDownloadTransport::default()
                .request(request)
                .unwrap();
            let headers = outgoing.headers_ref().unwrap();
            assert_eq!(crate::app::http_header(headers, "Cookie"), None);
            let authorization =
                crate::app::http_header(headers, "Authorization").map(str::to_string);
            assert_eq!(
                authorization,
                request.bearer.map(|value| format!("Bearer {value}"))
            );
            self.calls
                .borrow_mut()
                .push((request.url.to_string(), authorization));
            self.replies
                .borrow_mut()
                .pop_front()
                .expect("Unexpected transfer")
        }
    }

    fn archive() -> String {
        format!(
            "https://gitlab.com/api/v4/projects/Group%2FMod/repository/archive.zip?sha={}",
            "a".repeat(40)
        )
    }

    fn release() -> &'static str {
        "https://gitlab.com/api/v4/projects/Group%2FMod/releases/v1/downloads/mod.zip"
    }

    fn stream(
        transport: &impl GitLabDownloadTransport,
        clock: &impl GitLabClock,
        url: &str,
        destination: &Path,
    ) -> Result<AssetTransfer, StreamFailure> {
        let (tx, _) = mpsc::channel();
        stream_gitlab_to_destination(
            transport,
            clock,
            Some(ACCESS),
            url,
            ArchiveTarget {
                logical: destination,
                expected_hash: None,
                index: &ArchiveIndex::default(),
            },
            &[0],
            &tx,
        )
    }

    #[test]
    fn gitlab_install_publishes_only_the_hash_named_archive() {
        let root = Root::new();
        let logical = root.0.join("result.zip");
        let transport = Transport::default();
        transport.reply(200, &[("Content-Length", "7")], b"archive");
        let (tx, _) = mpsc::channel();
        let result = stream_gitlab_to_destination(
            &transport,
            &Clock::default(),
            Some(ACCESS),
            &archive(),
            ArchiveTarget {
                logical: &logical,
                expected_hash: None,
                index: &ArchiveIndex::default(),
            },
            &[0],
            &tx,
        )
        .unwrap();
        let published = result.archive;
        assert_eq!(result.bytes, (7, Some(7)));
        assert_eq!(fs::read(&published.path).unwrap(), b"archive");
        assert_eq!(
            published.path.file_name().unwrap(),
            crate::install_runtime::archive_store::stored_filename("result.zip", &published.hash)
                .as_str()
        );
        assert!(!logical.exists());
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
        assert_eq!(transport.calls.borrow().len(), 1);
        transport.finish();
    }

    #[test]
    fn gitlab_actual_redirects_rebuild_headers_and_permanently_drop_bearer() {
        for target in [
            "https://files.example.invalid/mod.zip",
            "https://gitlab.com/api/v4/user",
            "https://gitlab.com/api/v4/projects/1/packages/generic/mod/v1/mod.zip",
            "https://gitlab.com/Group/Mod/-/releases/v1/downloads/mod.zip",
        ] {
            let root = Root::new();
            let transport = Transport::default();
            transport.reply(302, &[("Location", target)], b"");
            transport.reply(302, &[("Location", release())], b"");
            transport.reply(200, &[], b"archive");
            let destination = root.0.join("result.zip");
            let result = stream(&transport, &Clock::default(), &archive(), &destination).unwrap();
            assert_eq!(result.bytes, (7, None));
            assert_eq!(fs::read(result.archive.path).unwrap(), b"archive");
            assert!(!destination.exists());
            let calls = transport.calls.borrow();
            assert_eq!(calls.len(), 3);
            assert_eq!(
                calls[0].1.as_deref(),
                Some(format!("Bearer {ACCESS}").as_str())
            );
            assert_eq!(calls[1].1, None);
            assert_eq!(calls[2].1, None);
            transport.finish();
        }
        let transport = Transport::default();
        transport.reply(302, &[("Location", "other.zip")], b"");
        transport.reply(200, &[], b"zip");
        let root = Root::new();
        stream(
            &transport,
            &Clock::default(),
            release(),
            &root.0.join("relative.zip"),
        )
        .unwrap();
        let calls = transport.calls.borrow();
        assert!(calls[1].0.ends_with("/downloads/other.zip"));
        assert!(calls.iter().all(|(_, header)| header.is_some()));
        transport.finish();
    }

    #[test]
    fn gitlab_actual_redirect_refusals_do_not_issue_unsafe_hops() {
        for target in [
            "http://files.example.invalid/mod.zip",
            "https://user:pass@gitlab.com/mod.zip",
            "https://files.example.invalid/mod.zip?access_token=hidden",
            "ftp://files.example.invalid/mod.zip",
            "https://[",
            "https://gitlab.com\\evil/mod.zip",
            "\nhttps://gitlab.com/mod.zip",
            "",
        ] {
            let root = Root::new();
            let transport = Transport::default();
            transport.reply(302, &[("Location", target)], b"");
            let failure = stream(
                &transport,
                &Clock::default(),
                &archive(),
                &root.0.join("bad.zip"),
            )
            .unwrap_err();
            assert!(!failure.error.contains("hidden"));
            assert_eq!(transport.calls.borrow().len(), 1, "{target:?}");
            assert!(!root.0.join("bad.zip").exists());
            assert_no_owned_parts(&root.0);
            transport.finish();
        }
        for cycle in [false, true] {
            let transport = Transport::default();
            let redirects = if cycle {
                1
            } else {
                GITLAB_DOWNLOAD_MAX_REDIRECTS + 1
            };
            for hop in 0..redirects {
                let target = if cycle {
                    archive()
                } else {
                    format!("https://files.example.invalid/{hop}.zip")
                };
                transport.reply(302, &[("Location", &target)], b"");
            }
            let root = Root::new();
            let failure = stream(
                &transport,
                &Clock::default(),
                &archive(),
                &root.0.join("bad.zip"),
            )
            .unwrap_err();
            assert!(
                failure
                    .error
                    .contains(if cycle { "cyclic" } else { "limit" })
            );
            assert_eq!(transport.calls.borrow().len(), redirects);
            transport.finish();
        }
        assert_eq!(GITLAB_DOWNLOAD_MAX_REDIRECTS, 5);
    }

    #[test]
    fn gitlab_actual_status_transport_and_external_auth_errors_are_sanitized() {
        for (status, expected) in [
            (401, "reconnect"),
            (403, "permissions"),
            (404, "not found"),
            (500, "status 500"),
        ] {
            let root = Root::new();
            let transport = Transport::default();
            transport.reply(status, &[], ACCESS.as_bytes());
            let failure = stream(
                &transport,
                &Clock::default(),
                &archive(),
                &root.0.join("bad.zip"),
            )
            .unwrap_err();
            assert!(failure.error.contains(expected));
            assert!(!failure.error.contains(ACCESS));
            assert!(!failure.error.contains("https://"));
            assert_eq!(transport.calls.borrow().len(), 1);
            transport.finish();
        }
        for status in [401, 403] {
            let transport = Transport::default();
            transport.reply(
                302,
                &[("Location", "https://files.example.invalid/mod.zip")],
                b"",
            );
            transport.reply(status, &[], ACCESS.as_bytes());
            let root = Root::new();
            let failure = stream(
                &transport,
                &Clock::default(),
                &archive(),
                &root.0.join("bad.zip"),
            )
            .unwrap_err();
            assert!(failure.error.contains("authentication unsupported"));
            assert_eq!(transport.calls.borrow().len(), 2);
            transport.finish();
        }
        let transport = Transport::default();
        transport
            .replies
            .borrow_mut()
            .push_back(Err(format!("https://private.invalid/?token={ACCESS}")));
        let root = Root::new();
        let failure = stream(
            &transport,
            &Clock::default(),
            &archive(),
            &root.0.join("bad.zip"),
        )
        .unwrap_err();
        assert_eq!(failure.error, "GitLab download transport failed");
        transport.finish();
    }

    #[test]
    fn gitlab_archive_reports_rate_limit_without_waiting_or_retrying() {
        for (headers, timing_available) in [
            (&[("RateLimit-Reset", "1061")][..], true),
            (&[("Retry-After", "malformed")][..], false),
            (&[][..], false),
        ] {
            let transport = Transport::default();
            transport.reply(429, headers, b"");
            let clock = Clock::default();
            let root = Root::new();
            let destination = root.0.join("archive.zip");
            let failure = stream(&transport, &clock, &archive(), &destination).unwrap_err();
            assert!(failure.error.contains("rate limit exceeded (HTTP 429)"));
            assert_eq!(failure.error.contains("Resets at"), timing_available);
            assert_eq!(
                failure.error.ends_with("Try again later."),
                !timing_available
            );
            assert!(!destination.exists());
            assert_no_owned_parts(&root.0);
            assert!(clock.waits.lock().unwrap().is_empty());
            assert_eq!(transport.calls.borrow().len(), 1);
            transport.finish();
        }
    }

    struct BrokenBody {
        data: bool,
        cancel: Option<Arc<crate::app::GitLabSession>>,
    }

    impl Read for BrokenBody {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            if self.data {
                self.data = false;
                bytes[..3].copy_from_slice(b"zip");
                if let Some(session) = &self.cancel {
                    let ticket = session.begin(false).unwrap();
                    session.finish_empty(&ticket).unwrap();
                }
                Ok(3)
            } else {
                Err(io::Error::other(ACCESS))
            }
        }
    }

    #[test]
    fn gitlab_actual_stream_failures_preserve_archive_and_siblings_and_remove_parts() {
        use crate::install_runtime::archive_store::{hash_file, stored_filename};

        for mode in ["read", "length", "create", "occupied", "canceled"] {
            let root = Root::new();
            let older = root.0.join("old.zip");
            fs::write(&older, b"old").unwrap();
            fs::write(root.0.join("sibling.zip"), b"sibling").unwrap();
            let destination = if mode == "create" {
                let blocked = root.0.join("blocked");
                fs::write(&blocked, b"not a directory").unwrap();
                blocked.join("old.zip")
            } else {
                older.clone()
            };
            let occupied = if mode == "occupied" {
                let incoming = root.0.join("incoming");
                fs::write(&incoming, b"zip").unwrap();
                let hash = hash_file(&incoming).unwrap();
                let occupied = root.0.join(stored_filename("old.zip", &hash));
                fs::create_dir(&occupied).unwrap();
                Some(occupied)
            } else {
                None
            };
            let transport = Transport::default();
            if mode == "read" {
                transport
                    .replies
                    .borrow_mut()
                    .push_back(Ok(GitLabDownloadResponse {
                        status: 200,
                        headers: vec![],
                        body: Box::new(BrokenBody {
                            data: true,
                            cancel: None,
                        }),
                    }));
            } else if mode != "canceled" {
                transport.reply(
                    200,
                    &[("Content-Length", if mode == "length" { "10" } else { "3" })],
                    b"zip",
                );
            }
            let clock = Clock::default();
            clock.cancel.store(mode == "canceled", Ordering::Release);
            let failure = stream(&transport, &clock, &archive(), &destination).unwrap_err();
            assert!(!failure.error.contains(ACCESS));
            assert_eq!(fs::read(older).unwrap(), b"old");
            if let Some(occupied) = occupied {
                assert!(occupied.is_dir());
                assert!(failure.error.contains("already occupied"));
            }
            assert_no_owned_parts(&root.0);
            assert_eq!(fs::read(root.0.join("sibling.zip")).unwrap(), b"sibling");
            if mode == "read" {
                assert_eq!(failure.bytes, 3);
            }
            transport.finish();
        }
    }

    #[test]
    fn gitlab_actual_session_transfer_goes_signed_out_only_without_a_saved_account() {
        for mode in [
            "public", "current", "refresh", "load", "pending", "failure", "expired", "revoked",
            "store", "restore",
        ] {
            let root = Root::new();
            let store = Arc::new(Store::default());
            let session = session(&store);
            let script = Script::default();
            if mode == "load" {
                *store.fail.lock().unwrap() = Some("load");
            }
            if !matches!(mode, "public" | "load") {
                let ticket = session.begin(mode == "restore").unwrap();
                if mode == "failure" {
                    session.fail(&ticket, "fixture denied");
                } else if !matches!(mode, "pending" | "restore") {
                    let expired = matches!(mode, "refresh" | "expired" | "revoked" | "store");
                    session
                        .commit(
                            &ticket,
                            record(
                                if expired { 900 } else { 2000 },
                                (expired && mode != "expired").then_some(REFRESH),
                            ),
                            "fixture-user".to_string(),
                            false,
                        )
                        .unwrap();
                }
            }
            if matches!(mode, "refresh" | "store") {
                script.reply(200, &token("rotated-access", Some("rotated-refresh")));
                script.user(200, &serde_json::json!({"username":"fixture-user"}));
                if mode == "store" {
                    *store.fail.lock().unwrap() = Some("write");
                }
            } else if mode == "revoked" {
                script.reply(400, &serde_json::json!({"error":"invalid_grant"}));
            }
            let context = RepositorySession::new(Arc::clone(&session)).unwrap();
            let transport = Transport::default();
            let signed_out = matches!(mode, "public" | "load" | "pending" | "failure");
            let success = signed_out || matches!(mode, "current" | "refresh");
            if success {
                transport.reply(200, &[], b"zip");
            }
            let clock = Clock::default();
            let (tx, rx) = mpsc::channel();
            let destination = root.0.join("mod.zip");
            let result = GitLabDownloadContext {
                session: &context,
                client_id: Some(CLIENT),
                oauth: &script,
                api: &script,
                clock: &clock,
                transport: &transport,
            }
            .stream(
                &archive(),
                ArchiveTarget {
                    logical: &destination,
                    expected_hash: None,
                    index: &ArchiveIndex::default(),
                },
                &[0, 1],
                &tx,
            );
            assert_eq!(result.is_ok(), success, "{mode}: {result:?}");
            assert_eq!(
                transport.calls.borrow().len(),
                usize::from(success),
                "{mode}"
            );
            if success {
                let expected = if signed_out {
                    None
                } else if mode == "refresh" {
                    Some("Bearer rotated-access".to_string())
                } else {
                    Some(format!("Bearer {ACCESS}"))
                };
                assert_eq!(transport.calls.borrow()[0].1, expected);
                let events: Vec<_> = rx.try_iter().collect();
                for member in [0, 1] {
                    assert!(events.iter().any(|event| matches!(event, Step2UpdateDownloadEvent::AssetProgress { index, bytes: 3, total: None } if *index == member)));
                }
            } else {
                assert!(!destination.exists());
                let message = result.unwrap_err().error;
                assert!(!message.contains(ACCESS));
                assert!(!message.contains(REFRESH));
                if mode == "restore" {
                    assert_eq!(message, "GitLab authorization is pending");
                }
            }
            script.finish();
            transport.finish();
        }
    }

    #[test]
    fn gitlab_actual_session_change_during_body_cannot_publish_or_report_success() {
        let root = Root::new();
        let store = Arc::new(Store::default());
        let session = session(&store);
        let ticket = session.begin(false).unwrap();
        session
            .commit(
                &ticket,
                record(2000, None),
                "fixture-user".to_string(),
                false,
            )
            .unwrap();
        let context = RepositorySession::new(Arc::clone(&session)).unwrap();
        let transport = Transport::default();
        transport
            .replies
            .borrow_mut()
            .push_back(Ok(GitLabDownloadResponse {
                status: 200,
                headers: vec![],
                body: Box::new(BrokenBody {
                    data: true,
                    cancel: Some(session),
                }),
            }));
        let destination = root.0.join("old.zip");
        fs::write(&destination, b"old").unwrap();
        let script = Script::default();
        let clock = Clock::default();
        let (tx, rx) = mpsc::channel();
        let failure = GitLabDownloadContext {
            session: &context,
            client_id: Some(CLIENT),
            oauth: &script,
            api: &script,
            clock: &clock,
            transport: &transport,
        }
        .stream(
            &archive(),
            ArchiveTarget {
                logical: &destination,
                expected_hash: None,
                index: &ArchiveIndex::default(),
            },
            &[0],
            &tx,
        )
        .unwrap_err();
        assert!(failure.error.contains("changed"));
        assert_eq!(fs::read(&destination).unwrap(), b"old");
        assert_no_owned_parts(&root.0);
        assert!(
            !rx.try_iter()
                .any(|event| matches!(event, Step2UpdateDownloadEvent::AssetDone { ok: true, .. }))
        );
        transport.finish();
        script.finish();
    }

    #[test]
    fn gitlab_owned_fixture_removes_partial_output_on_success_error_and_unwind() {
        for mode in ["success", "error", "unwind"] {
            let path = RefCell::new(None);
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> io::Result<()> {
                    let root = Root::new();
                    *path.borrow_mut() = Some(root.0.clone());
                    fs::write(root.0.join("partial"), b"owned")?;
                    assert!(mode != "unwind", "controlled fixture unwind");
                    if mode == "error" {
                        return Err(io::Error::other("controlled setup error"));
                    }
                    Ok(())
                }));
            assert_eq!(result.is_err(), mode == "unwind");
            if let Ok(value) = result {
                assert_eq!(value.is_err(), mode == "error");
            }
            assert!(!path.into_inner().unwrap().exists());
        }
    }

    struct LocalHop {
        listener: Option<std::net::TcpListener>,
        worker: Option<std::thread::JoinHandle<io::Result<()>>>,
        stop: Arc<AtomicBool>,
        joined: Arc<AtomicBool>,
        capture: mpsc::Receiver<String>,
        ready: mpsc::Receiver<()>,
    }

    impl LocalHop {
        fn new() -> Self {
            Self::with_response(b"HTTP/1.1 302 Found\r\nLocation: /must-not-follow\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        }

        fn with_response(response: &[u8]) -> Self {
            let response = response.to_vec();
            let (tx, capture) = mpsc::channel();
            let (ready_tx, ready) = mpsc::channel();
            let mut guard = Self {
                listener: Some(std::net::TcpListener::bind("127.0.0.1:0").unwrap()),
                worker: None,
                stop: Arc::new(AtomicBool::new(false)),
                joined: Arc::new(AtomicBool::new(false)),
                capture,
                ready,
            };
            let listener = guard.listener.as_ref().unwrap();
            listener.set_nonblocking(true).unwrap();
            let worker_listener = listener.try_clone().unwrap();
            worker_listener.set_nonblocking(true).unwrap();
            let stop = Arc::clone(&guard.stop);
            guard.worker = Some(std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(5);
                ready_tx.send(()).map_err(io::Error::other)?;
                while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
                    match worker_listener.accept() {
                        Ok((mut stream, _)) => {
                            if stop.load(Ordering::Acquire) {
                                return Ok(());
                            }
                            stream.set_nonblocking(false)?;
                            stream.set_read_timeout(Some(Duration::from_millis(100)))?;
                            stream.set_write_timeout(Some(Duration::from_millis(100)))?;
                            let mut bytes = [0; 4096];
                            let count = stream.read(&mut bytes)?;
                            if count == 0 {
                                return Err(io::Error::new(
                                    io::ErrorKind::UnexpectedEof,
                                    "local-hop request was empty",
                                ));
                            }
                            tx.send(String::from_utf8_lossy(&bytes[..count]).into_owned())
                                .map_err(io::Error::other)?;
                            stream.write_all(&response)?;
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::park_timeout(Duration::from_millis(5));
                        }
                        Err(error) => return Err(error),
                    }
                }
                Ok(())
            }));
            guard
        }

        fn stage(message: &str) {
            let _ = writeln!(io::stderr(), "GL5 local-hop {message}");
        }

        fn shutdown(&mut self) -> io::Result<()> {
            Self::stage("shutdown beginning");
            self.stop.store(true, Ordering::Release);
            let deadline = Instant::now() + Duration::from_secs(1);
            let Some(worker) = self.worker.take() else {
                self.listener.take();
                Self::stage("shutdown already completed");
                return Ok(());
            };
            worker.thread().unpark();
            if !worker.is_finished()
                && let Some(address) = self
                    .listener
                    .as_ref()
                    .and_then(|listener| listener.local_addr().ok())
            {
                let _ = std::net::TcpStream::connect_timeout(&address, Duration::from_millis(100));
            }
            self.listener.take();
            Self::stage("waiting for worker completion");
            while !worker.is_finished() {
                if Instant::now() >= deadline {
                    Self::stage("worker completion timed out; detaching");
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "local-hop worker did not finish within one second; detached",
                    ));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Self::stage("worker join beginning after completion");
            let result = worker
                .join()
                .map_err(|_| io::Error::other("local-hop worker panicked"))?;
            if result.is_ok() {
                self.joined.store(true, Ordering::Release);
            }
            Self::stage("worker join returned");
            result
        }
    }

    impl Drop for LocalHop {
        fn drop(&mut self) {
            Self::stage(if std::thread::panicking() {
                "Drop beginning during unwind"
            } else {
                "Drop beginning"
            });
            if let Err(error) = self.shutdown() {
                let _ = writeln!(
                    io::stderr(),
                    "GL5 local-hop fallback teardown failed: {error}"
                );
            }
            Self::stage("Drop returned");
        }
    }

    #[test]
    fn gitlab_actual_ureq_adapter_is_one_hop_and_local_worker_cleans_on_unwind() {
        let mut fixture = LocalHop::new();
        fixture.ready.recv_timeout(Duration::from_secs(1)).unwrap();
        eprintln!("GL5 default-request fixture ready");
        let address = fixture.listener.as_ref().unwrap().local_addr().unwrap();
        let url = format!("http://{address}/one");
        let transport = UreqGitLabDownloadTransport::default();
        eprintln!("GL5 production default Agent constructed");
        let request = transport
            .request(&GitLabHttpRequest {
                url: &url,
                bearer: None,
            })
            .unwrap();
        eprintln!("GL5 production request built; bounded call beginning");
        let response = request
            .config()
            .timeout_global(Some(Duration::from_secs(2)))
            .build()
            .call()
            .unwrap();
        eprintln!("GL5 bounded default request returned");
        LocalHop::stage("status and header assertions beginning");
        assert_eq!(response.status().as_u16(), 302);
        assert_eq!(
            crate::app::http_header(response.headers(), "Location"),
            Some("/must-not-follow")
        );
        LocalHop::stage("status and header assertions passed; capture receive beginning");
        let captured = fixture
            .capture
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        LocalHop::stage("capture receive returned; capture assertions beginning");
        assert!(captured.starts_with("GET /one HTTP/1.1"));
        assert!(!captured.to_ascii_lowercase().contains("authorization:"));
        assert!(!captured.to_ascii_lowercase().contains("cookie:"));
        assert!(fixture.capture.try_recv().is_err());
        LocalHop::stage("capture assertions passed; response drop beginning");
        drop(response);
        LocalHop::stage("response drop returned; checked fixture shutdown beginning");
        fixture.shutdown().unwrap();
        assert!(fixture.joined.load(Ordering::Acquire));
        LocalHop::stage("checked fixture shutdown returned; fixture drop beginning");
        drop(fixture);
        LocalHop::stage("fixture drop returned; controlled unwind beginning");
        let stop = RefCell::new(None);
        let joined = RefCell::new(None);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let fixture = LocalHop::new();
            *stop.borrow_mut() = Some(Arc::clone(&fixture.stop));
            *joined.borrow_mut() = Some(Arc::clone(&fixture.joined));
            LocalHop::stage("controlled unwind triggering fixture Drop");
            panic!("controlled local-worker unwind");
        }));
        LocalHop::stage("controlled unwind caught; cleanup assertions beginning");
        assert!(result.is_err());
        assert!(stop.into_inner().unwrap().load(Ordering::Acquire));
        assert!(joined.into_inner().unwrap().load(Ordering::Acquire));
        LocalHop::stage("controlled unwind cleanup assertions passed");
    }

    #[test]
    fn gitlab_shared_engine_groups_duplicate_streams_and_serializes_destination_urls() {
        for duplicate in [false, true] {
            let fixture =
                LocalHop::with_response(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nzip");
            let address = fixture.listener.as_ref().unwrap().local_addr().unwrap();
            let root = Root::new();
            let asset = Step2UpdateAsset {
                game_tab: "BGEE".to_string(),
                tp_file: "gl5mod".to_string(),
                label: "Chosen".to_string(),
                source_id: "kept-id".to_string(),
                tag: "v1".to_string(),
                asset_name: "mod.zip".to_string(),
                asset_url: format!("http://{address}/one"),
                installed_source_ref: None,
                resolved_repository: None,
            };
            let mut second = asset.clone();
            second.game_tab = "BG2EE".to_string();
            if !duplicate {
                second.asset_url = format!("http://{address}/two");
            }
            let assets = [asset, second];
            let (tx, rx) = mpsc::channel();
            let result =
                run_download_with_session(&root.0, &assets, &HashSet::new(), &tx, None, None);
            assert_eq!(result.failed, Vec::<String>::new());
            let captures: Vec<_> = fixture.capture.try_iter().collect();
            assert_eq!(captures.len(), if duplicate { 1 } else { 2 });
            assert!(captures[0].starts_with("GET /one "));
            if !duplicate {
                assert!(captures[1].starts_with("GET /two "));
            }
            let events: Vec<_> = rx.try_iter().collect();
            for member in [0, 1] {
                assert!(events.iter().any(|event| matches!(event, Step2UpdateDownloadEvent::AssetDone { index, ok: true, total: None, .. } if *index == member)));
            }
            assert_eq!(
                fs::read(&downloaded_archive(&events, 0).path).unwrap(),
                b"zip"
            );
            assert_eq!(
                downloaded_archive(&events, 0),
                downloaded_archive(&events, 1)
            );
            assert!(!root.0.join(archive_file_name(&assets[0])).exists());
        }
    }

    #[test]
    fn direct_archive_userinfo_is_used_once_and_stripped_on_redirect() {
        let downstream = LocalHop::with_response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nzip",
        );
        let port = downstream
            .listener
            .as_ref()
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/archive.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let upstream = LocalHop::with_response(redirect.as_bytes());
        let address = upstream.listener.as_ref().unwrap().local_addr().unwrap();
        let url = format!("http://alice:p%20w@{address}/archive.zip");
        let agent = crate::app::http_agent_config()
            .timeout_global(Some(Duration::from_secs(2)))
            .build()
            .new_agent();

        let response = crate::app::app_step2_update_sentrizeal::download_request(&agent, &url)
            .unwrap()
            .call()
            .unwrap();
        assert_eq!(response.into_body().read_to_vec().unwrap(), b"zip");

        let initial_request = upstream
            .capture
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        let redirected_request = downstream
            .capture
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        assert!(initial_request.starts_with("GET /archive.zip HTTP/1.1\r\n"));
        assert!(initial_request.lines().any(|line| {
            line.split_once(':').is_some_and(|(name, value)| {
                name.eq_ignore_ascii_case("authorization")
                    && value.trim() == "Basic YWxpY2U6cCUyMHc="
            })
        }));
        assert!(!initial_request.contains("alice:"));
        assert!(
            !redirected_request
                .to_ascii_lowercase()
                .contains("authorization:")
        );
    }

    #[derive(Debug)]
    struct SentrizealFixtureResolver(std::net::SocketAddr);

    impl ureq::unversioned::resolver::Resolver for SentrizealFixtureResolver {
        fn resolve(
            &self,
            uri: &ureq::http::Uri,
            _: &ureq::config::Config,
            _: ureq::unversioned::transport::NextTimeout,
        ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
            if uri.host() != Some("www.sentrizeal.com") || uri.port_u16().unwrap_or(80) != 80 {
                return Err(io::Error::other("unexpected fixture destination").into());
            }
            let mut addresses = self.empty();
            addresses.push(self.0);
            Ok(addresses)
        }
    }

    #[test]
    fn gitlab_shared_sentrizeal_stream_retains_referer_prefix_and_old_archive_on_rejection() {
        for valid in [false, true] {
            let fixture = LocalHop::with_response(if valid {
                b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nPK\x03\x04data"
            } else {
                b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n<html>denied</html>"
            });
            let address = fixture.listener.as_ref().unwrap().local_addr().unwrap();
            let agent = ureq::Agent::with_parts(
                crate::app::http_agent_config()
                    .timeout_global(Some(Duration::from_secs(2)))
                    .build(),
                ureq::unversioned::transport::DefaultConnector::default(),
                SentrizealFixtureResolver(address),
            );
            let root = Root::new();
            let destination = root.0.join("old.zip");
            fs::write(&destination, b"old").unwrap();
            let (tx, _) = mpsc::channel();
            let result = stream_to_destination(
                &agent,
                "http://www.sentrizeal.com/downloaditm5",
                ArchiveTarget {
                    logical: &destination,
                    expected_hash: None,
                    index: &ArchiveIndex::default(),
                },
                &[0],
                &tx,
                None,
            );
            assert_eq!(result.is_ok(), valid, "{result:?}");
            if let Ok(transfer) = result {
                assert_eq!(fs::read(transfer.archive.path).unwrap(), b"PK\x03\x04data");
            }
            assert_eq!(fs::read(&destination).unwrap(), b"old");
            assert_no_owned_parts(&root.0);
            let captured = fixture
                .capture
                .recv_timeout(Duration::from_secs(1))
                .unwrap()
                .to_ascii_lowercase();
            assert!(captured.contains("referer: https://www.sentrizeal.com/pst_7.htm"));
            assert!(!captured.contains("authorization:"));
        }
    }

    #[test]
    fn gitlab_actual_ureq_get_converts_status_headers_and_body_without_following() {
        struct ResponseCase {
            status: u16,
            wire: &'static [u8],
            location: Option<&'static str>,
            retry_after: Option<&'static str>,
            body: &'static [u8],
        }

        for case in [
            ResponseCase {
                status: 200,
                wire: b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Discarded: fixture\r\nConnection: close\r\n\r\nhello",
                location: None,
                retry_after: None,
                body: b"hello",
            },
            ResponseCase {
                status: 302,
                wire: b"HTTP/1.1 302 Found\r\nLocation: /must-not-follow\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                location: Some("/must-not-follow"),
                retry_after: None,
                body: b"",
            },
            ResponseCase {
                status: 429,
                wire: b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nRateLimit-Reset: 1007\r\nRateLimit-ResetTime: Thu, 01 Jan 1970 00:16:47 GMT\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
                location: None,
                retry_after: Some("7"),
                body: b"busy",
            },
        ] {
            let mut fixture = LocalHop::with_response(case.wire);
            fixture.ready.recv_timeout(Duration::from_secs(1)).unwrap();
            let address = fixture.listener.as_ref().unwrap().local_addr().unwrap();
            let url = format!("http://{address}/conversion");
            let transport = UreqGitLabDownloadTransport::default();
            let mut response = transport
                .get(&GitLabHttpRequest {
                    url: &url,
                    bearer: None,
                })
                .unwrap();
            assert_eq!(response.status, case.status);
            assert_eq!(response.header("Location"), case.location);
            assert_eq!(response.header("Retry-After"), case.retry_after);
            assert_eq!(response.header("RateLimit-Reset"), (case.status == 429).then_some("1007"));
            assert_eq!(
                response.header("RateLimit-ResetTime"),
                (case.status == 429).then_some("Thu, 01 Jan 1970 00:16:47 GMT")
            );
            let length = case.body.len().to_string();
            assert_eq!(response.header("Content-Length"), Some(length.as_str()));
            assert_eq!(response.header("X-Discarded"), None);
            let mut body = Vec::new();
            response.body.read_to_end(&mut body).unwrap();
            assert_eq!(body, case.body);
            let captured = fixture
                .capture
                .recv_timeout(Duration::from_secs(1))
                .unwrap();
            assert!(captured.starts_with("GET /conversion HTTP/1.1"));
            assert!(!captured.to_ascii_lowercase().contains("authorization:"));
            assert!(!captured.to_ascii_lowercase().contains("cookie:"));
            assert!(fixture.capture.try_recv().is_err());
            drop(response);
            fixture.shutdown().unwrap();
            assert!(fixture.joined.load(Ordering::Acquire));
        }
    }

    #[test]
    fn gitlab_actual_eof_then_prepublication_cancel_preserves_archive_and_removes_part() {
        struct EofBody {
            data: io::Cursor<&'static [u8]>,
            eof: Arc<AtomicBool>,
        }

        impl Read for EofBody {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                let count = self.data.read(bytes)?;
                if count == 0 {
                    self.eof.store(true, Ordering::Release);
                }
                Ok(count)
            }
        }

        struct PublicationClock {
            eof: Arc<AtomicBool>,
            checks_after_eof: AtomicU64,
        }

        impl GitLabClock for PublicationClock {
            fn now_unix(&self) -> i64 {
                1000
            }

            fn wait(&self, _: Duration) -> bool {
                false
            }

            fn cancelled(&self) -> bool {
                self.eof.load(Ordering::Acquire)
                    && self.checks_after_eof.fetch_add(1, Ordering::AcqRel) > 0
            }
        }

        let root = Root::new();
        let destination = root.0.join("kept.zip");
        let sibling = root.0.join("sibling.zip");
        fs::write(&destination, b"old archive").unwrap();
        fs::write(&sibling, b"sibling").unwrap();
        let eof = Arc::new(AtomicBool::new(false));
        let clock = PublicationClock {
            eof: Arc::clone(&eof),
            checks_after_eof: AtomicU64::new(0),
        };
        let transport = Transport::default();
        transport
            .replies
            .borrow_mut()
            .push_back(Ok(GitLabDownloadResponse {
                status: 200,
                headers: vec![("Content-Length".to_string(), "3".to_string())],
                body: Box::new(EofBody {
                    data: io::Cursor::new(b"zip".as_slice()),
                    eof: Arc::clone(&eof),
                }),
            }));
        let failure = stream(&transport, &clock, &archive(), &destination).unwrap_err();
        assert!(failure.error.contains("canceled or account changed"));
        assert_eq!(failure.bytes, 3);
        assert_eq!(failure.total, Some(3));
        assert!(eof.load(Ordering::Acquire));
        assert_eq!(clock.checks_after_eof.load(Ordering::Acquire), 2);
        assert_eq!(fs::read(&destination).unwrap(), b"old archive");
        assert_eq!(fs::read(&sibling).unwrap(), b"sibling");
        assert_no_owned_parts(&root.0);
        assert_eq!(transport.calls.borrow().len(), 1);
        transport.finish();
    }
}
