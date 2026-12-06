// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::app::app_step2_update_download::archive_file_name;
use crate::app::state::Step2UpdateAsset;
use crate::install_runtime::archive_skip::{HASH_CACHE_FILENAME, SkipSummary};
use crate::install_runtime::archive_store::{
    self, ArchiveIndex, InstallArchiveLock, ResolvedArchive,
};
use crate::registry::share_export::ArchiveMeta;

pub const HASH_POOL_SIZE: usize = 10;

pub enum ArchiveSkipEvent {
    CandidateEnumerated {
        total: usize,
    },
    AssetHashStarted {
        index: usize,
    },
    AssetHashed {
        index: usize,
        was_skipped: bool,
        label: String,
        dest_display: Option<String>,
    },
    Finished {
        summary: SkipSummary,
        skipped_indices: Vec<usize>,
        resolved: Vec<(usize, Step2UpdateAsset, ResolvedArchive)>,
    },
}

pub struct AsyncSkipInput {
    pub archive_dir: PathBuf,
    pub assets: Vec<Step2UpdateAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AsyncCacheEntry {
    size: u64,
    mtime_nanos: Option<u128>,
    hash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct AsyncCacheFile {
    entries: BTreeMap<String, AsyncCacheEntry>,
}

impl AsyncCacheFile {
    fn load(archive_dir: &Path) -> Self {
        let p = archive_dir.join(HASH_CACHE_FILENAME);
        let Ok(text) = std::fs::read_to_string(&p) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|err| {
            warn!(
                target = "orchestrator",
                "archive hash cache unreadable ({err}); continuing empty \
                 (worst case: a one-time re-hash)"
            );
            Self::default()
        })
    }

    fn save(&self, archive_dir: &Path) {
        let p = archive_dir.join(HASH_CACHE_FILENAME);
        if let Err(err) = archive_store::save_json(&p, self) {
            warn!(
                target = "orchestrator",
                "persist hash cache {}: {err} (non-fatal — re-hash accelerator only)",
                p.display()
            );
        }
    }

    fn key(path: &Path) -> String {
        path.to_string_lossy().to_lowercase()
    }

    fn fresh_hash(&self, path: &Path, size: u64, mtime: Option<u128>) -> Option<&str> {
        let e = self.entries.get(&Self::key(path))?;
        if e.size != size {
            return None;
        }
        if let (Some(a), Some(b)) = (e.mtime_nanos, mtime)
            && a != b
        {
            return None;
        }
        Some(&e.hash)
    }

    fn record(&mut self, path: &Path, size: u64, mtime: Option<u128>, hash: &str) -> bool {
        let key = Self::key(path);
        let new = AsyncCacheEntry {
            size,
            mtime_nanos: mtime,
            hash: hash.to_string(),
        };
        match self.entries.get(&key) {
            Some(existing) if *existing == new => false,
            _ => {
                self.entries.insert(key, new);
                true
            }
        }
    }
}

fn file_size_mtime(path: &Path) -> Option<(u64, Option<u128>)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos());
    Some((size, mtime))
}

fn is_sidecar(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|n| n.to_str()),
        Some(
            HASH_CACHE_FILENAME
                | archive_store::ARCHIVE_INDEX_FILENAME
                | archive_store::INSTALL_LOCK_FILENAME
        )
    ) || path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tmp") || e.eq_ignore_ascii_case("part"))
}

type CandidateMeta = (PathBuf, u64, Option<u128>);

type CacheWrite = (PathBuf, u64, Option<u128>, String);

type AssetRecord = (usize, Option<ResolvedArchive>);
type HashMatches = HashMap<String, Vec<PathBuf>>;

#[must_use]
pub fn start_async_archive_skip(
    state_snapshot: AsyncSkipInput,
    expected: Vec<ArchiveMeta>,
) -> Receiver<ArchiveSkipEvent> {
    start_archive_skip(state_snapshot, expected, None)
}

pub(crate) fn start_install_archive_skip(
    state_snapshot: AsyncSkipInput,
    expected: Vec<ArchiveMeta>,
    destination: String,
) -> Receiver<ArchiveSkipEvent> {
    start_archive_skip(state_snapshot, expected, Some(destination))
}

fn start_archive_skip(
    state_snapshot: AsyncSkipInput,
    expected: Vec<ArchiveMeta>,
    destination: Option<String>,
) -> Receiver<ArchiveSkipEvent> {
    let (tx, rx) = mpsc::channel::<ArchiveSkipEvent>();
    thread::spawn(move || {
        run_async_archive_skip(state_snapshot, &expected, destination.as_deref(), &tx);
    });
    rx
}

fn run_async_archive_skip(
    input: AsyncSkipInput,
    expected: &[ArchiveMeta],
    destination: Option<&str>,
    tx: &Sender<ArchiveSkipEvent>,
) {
    let AsyncSkipInput {
        archive_dir,
        assets,
    } = input;
    let total_assets = assets.len();

    let _ = tx.send(ArchiveSkipEvent::CandidateEnumerated {
        total: total_assets,
    });

    if archive_dir.as_os_str().is_empty() || total_assets == 0 {
        let summary = SkipSummary {
            no_expected_hash: if expected.is_empty() { total_assets } else { 0 },
            ..Default::default()
        };
        let _ = tx.send(ArchiveSkipEvent::Finished {
            summary,
            skipped_indices: Vec::new(),
            resolved: Vec::new(),
        });
        return;
    }

    let lock = destination.map_or_default(InstallArchiveLock::load);
    if expected.is_empty() && lock.resolved.is_empty() {
        emit_always_download(&assets, tx);
        return;
    }

    let by_name: HashMap<String, ArchiveMeta> = expected
        .iter()
        .map(|m| (m.name.clone(), m.clone()))
        .collect();
    let wanted_sizes: std::collections::HashSet<u64> = expected.iter().map(|m| m.size).collect();
    let wanted_hashes: std::collections::HashSet<String> = expected
        .iter()
        .map(|m| m.hash.to_ascii_lowercase())
        .collect();

    let candidate_paths = enumerate_candidates(&archive_dir, &wanted_sizes);
    let candidate_count = candidate_paths.len();
    let (present_by_hash, cache_writes, cache_hits) =
        hash_candidates_parallel(&archive_dir, candidate_paths, &wanted_hashes);
    let index = ArchiveIndex::load(&archive_dir);
    let reuse = ArchiveReuse {
        archive_dir: &archive_dir,
        expected: &by_name,
        present: &present_by_hash,
        lock: &lock,
        index: &index,
        ambiguous: archive_store::ambiguous_archive_names(&assets),
    };
    let recs = decide_per_asset_parallel(&assets, &reuse, tx);
    let (summary, skipped_indices) =
        build_summary(&recs, &assets, &reuse, candidate_count, cache_hits);

    drop(cache_writes);

    let _ = tx.send(ArchiveSkipEvent::Finished {
        summary,
        skipped_indices,
        resolved: recs
            .into_iter()
            .filter_map(|(i, result)| result.map(|archive| (i, assets[i].clone(), archive)))
            .collect(),
    });
}

fn emit_always_download(assets: &[Step2UpdateAsset], tx: &Sender<ArchiveSkipEvent>) {
    let summary = SkipSummary {
        no_expected_hash: assets.len(),
        ..Default::default()
    };
    for (i, a) in assets.iter().enumerate() {
        let _ = tx.send(ArchiveSkipEvent::AssetHashStarted { index: i });
        let _ = tx.send(ArchiveSkipEvent::AssetHashed {
            index: i,
            was_skipped: false,
            label: a.label.clone(),
            dest_display: None,
        });
    }
    let _ = tx.send(ArchiveSkipEvent::Finished {
        summary,
        skipped_indices: Vec::new(),
        resolved: Vec::new(),
    });
}

fn enumerate_candidates(
    archive_dir: &Path,
    wanted_sizes: &std::collections::HashSet<u64>,
) -> Vec<CandidateMeta> {
    let mut out: Vec<CandidateMeta> = Vec::new();
    let Ok(read_dir) = std::fs::read_dir(archive_dir) else {
        return out;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some((size, mtime)) = file_size_mtime(&path) else {
            continue;
        };
        if is_sidecar(&path) {
            continue;
        }
        if !wanted_sizes.contains(&size) {
            continue;
        }
        out.push((path, size, mtime));
    }
    out
}

fn hash_candidates_parallel(
    archive_dir: &Path,
    candidate_paths: Vec<CandidateMeta>,
    wanted_hashes: &std::collections::HashSet<String>,
) -> (HashMatches, Vec<CacheWrite>, usize) {
    let cache_at_entry = AsyncCacheFile::load(archive_dir);
    let candidate_paths = Arc::new(candidate_paths);
    let cache_at_entry = Arc::new(cache_at_entry);
    let wanted_hashes_arc = Arc::new(wanted_hashes.clone());
    let next_candidate = Arc::new(AtomicUsize::new(0));
    let present_by_hash: Arc<Mutex<HashMatches>> = Arc::new(Mutex::new(HashMap::new()));
    let cache_writes: Arc<Mutex<Vec<CacheWrite>>> = Arc::new(Mutex::new(Vec::new()));
    let cache_hits = Arc::new(AtomicUsize::new(0));

    let worker_count = HASH_POOL_SIZE.min(candidate_paths.len().max(1));
    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let candidate_paths = Arc::clone(&candidate_paths);
        let cache_at_entry = Arc::clone(&cache_at_entry);
        let wanted_hashes = Arc::clone(&wanted_hashes_arc);
        let next_candidate = Arc::clone(&next_candidate);
        let present_by_hash = Arc::clone(&present_by_hash);
        let cache_writes = Arc::clone(&cache_writes);
        let cache_hits = Arc::clone(&cache_hits);
        handles.push(thread::spawn(move || {
            hash_candidates_worker(
                &candidate_paths,
                &cache_at_entry,
                &wanted_hashes,
                &next_candidate,
                &present_by_hash,
                &cache_writes,
                &cache_hits,
            );
        }));
    }
    for h in handles {
        let _ = h.join();
    }

    let writes = cache_writes.lock().expect("cache_writes mutex").clone();
    let mut cache = (*cache_at_entry).clone();
    let mut cache_dirty = false;
    for (path, size, mtime, hash) in &writes {
        if cache.record(path, *size, *mtime, hash) {
            cache_dirty = true;
        }
    }
    if cache_dirty {
        cache.save(archive_dir);
    }

    let present = present_by_hash
        .lock()
        .expect("present_by_hash mutex")
        .clone();
    let hits = cache_hits.load(Ordering::Relaxed);
    (present, writes, hits)
}

fn hash_candidates_worker(
    candidate_paths: &[CandidateMeta],
    cache_at_entry: &AsyncCacheFile,
    wanted_hashes: &std::collections::HashSet<String>,
    next_candidate: &AtomicUsize,
    present_by_hash: &Mutex<HashMatches>,
    cache_writes: &Mutex<Vec<CacheWrite>>,
    cache_hits: &AtomicUsize,
) {
    loop {
        let i = next_candidate.fetch_add(1, Ordering::SeqCst);
        if i >= candidate_paths.len() {
            break;
        }
        let (path, size, mtime) = &candidate_paths[i];
        let hash = if let Some(h) = cache_at_entry.fresh_hash(path, *size, *mtime) {
            cache_hits.fetch_add(1, Ordering::Relaxed);
            h.to_string()
        } else {
            match archive_store::hash_file(path) {
                Ok(h) => {
                    cache_writes.lock().expect("cache_writes mutex").push((
                        path.clone(),
                        *size,
                        *mtime,
                        h.clone(),
                    ));
                    h
                }
                Err(err) => {
                    warn!(
                        target = "orchestrator",
                        "hash candidate {}: {err} (skipping it as a \
                         skip source — it will just be re-downloaded \
                         if wanted)",
                        path.display()
                    );
                    continue;
                }
            }
        };
        if wanted_hashes.contains(hash.as_str()) {
            present_by_hash
                .lock()
                .expect("present_by_hash mutex")
                .entry(hash)
                .or_default()
                .push(path.clone());
        }
    }
}

struct ArchiveReuse<'a> {
    archive_dir: &'a Path,
    expected: &'a HashMap<String, ArchiveMeta>,
    present: &'a HashMatches,
    lock: &'a InstallArchiveLock,
    index: &'a ArchiveIndex,
    ambiguous: BTreeSet<String>,
}

impl ArchiveReuse<'_> {
    fn resolve(&self, name: &str) -> Option<ResolvedArchive> {
        if self.ambiguous.contains(name) {
            return None;
        }
        if let Some(meta) = self.expected.get(name) {
            let hash = meta.hash.to_ascii_lowercase();
            let paths = self.present.get(&hash)?;
            let path = paths
                .iter()
                .filter(|path| std::fs::metadata(path).is_ok_and(|value| value.len() == meta.size))
                .min_by(|a, b| {
                    let ordinary =
                        |path: &Path| path.file_name().and_then(|n| n.to_str()) != Some(name);
                    ordinary(a).cmp(&ordinary(b)).then_with(|| a.cmp(b))
                })?
                .clone();
            return Some(ResolvedArchive { path, hash });
        }
        let hash = self.lock.hash_for(name)?;
        self.index.installed_archive(self.archive_dir, name, hash)
    }

    fn expects(&self, name: &str) -> bool {
        !self.ambiguous.contains(name)
            && (self.expected.contains_key(name) || self.lock.hash_for(name).is_some())
    }
}

fn decide_per_asset_parallel(
    assets: &[Step2UpdateAsset],
    reuse: &ArchiveReuse<'_>,
    tx: &Sender<ArchiveSkipEvent>,
) -> Vec<AssetRecord> {
    let next = AtomicUsize::new(0);
    let records = Mutex::new(Vec::with_capacity(assets.len()));
    thread::scope(|scope| {
        for _ in 0..HASH_POOL_SIZE.min(assets.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(asset) = assets.get(i) else {
                        break;
                    };
                    let _ = tx.send(ArchiveSkipEvent::AssetHashStarted { index: i });
                    let name = archive_file_name(asset);
                    let archive = reuse.resolve(&name);
                    let _ = tx.send(ArchiveSkipEvent::AssetHashed {
                        index: i,
                        was_skipped: archive.is_some(),
                        label: asset.label.clone(),
                        dest_display: archive
                            .as_ref()
                            .map(|archive| archive.path.display().to_string()),
                    });
                    records
                        .lock()
                        .expect("asset records mutex")
                        .push((i, archive));
                }
            });
        }
    });
    let mut records = records.into_inner().expect("asset records mutex");
    records.sort_by_key(|(i, _)| *i);
    records
}

fn build_summary(
    records: &[AssetRecord],
    assets: &[Step2UpdateAsset],
    reuse: &ArchiveReuse<'_>,
    candidate_count: usize,
    cache_hits: usize,
) -> (SkipSummary, Vec<usize>) {
    let mut summary = SkipSummary::default();
    let mut skipped_indices: Vec<usize> = Vec::new();
    for (i, archive) in records {
        let asset = &assets[*i];
        let name = archive_file_name(asset);
        if archive.is_some() {
            summary.skipped_present += 1;
            summary.skipped_assets.push(asset.clone());
            skipped_indices.push(*i);
        } else if reuse.expects(&name) {
            summary.missing_on_disk += 1;
        } else {
            summary.no_expected_hash += 1;
        }
    }
    summary.hashed_candidates = candidate_count;
    summary.cache_hits = cache_hits;
    (summary, skipped_indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn td() -> PathBuf {
        static C: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "bio_async_skip_test_{}_{}",
            std::process::id(),
            C.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn asset(tp: &str, src: &str, tag: &str, name: &str) -> Step2UpdateAsset {
        Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: tp.to_string(),
            label: tp.to_string(),
            source_id: src.to_string(),
            tag: tag.to_string(),
            asset_name: name.to_string(),
            asset_url: format!("https://example/{name}"),
            installed_source_ref: None,
        }
    }

    fn meta_for(archive_dir: &Path, asset: &Step2UpdateAsset) -> ArchiveMeta {
        let name = archive_file_name(asset);
        let path = archive_dir.join(&name);
        ArchiveMeta {
            name,
            size: std::fs::metadata(&path).unwrap().len(),
            hash: archive_store::hash_file(&path).unwrap(),
        }
    }

    fn collect_events(
        rx: &Receiver<ArchiveSkipEvent>,
    ) -> (Vec<ArchiveSkipEvent>, Option<(SkipSummary, Vec<usize>)>) {
        let mut events = Vec::new();
        let mut finished: Option<(SkipSummary, Vec<usize>)> = None;
        while let Ok(ev) = rx.recv() {
            match ev {
                ArchiveSkipEvent::Finished {
                    summary,
                    skipped_indices,
                    ..
                } => {
                    finished = Some((summary, skipped_indices));
                    break;
                }
                other => events.push(other),
            }
        }
        (events, finished)
    }

    #[test]
    fn empty_archive_dir_emits_candidate_enumerated_and_finished() {
        let input = AsyncSkipInput {
            archive_dir: PathBuf::new(),
            assets: vec![asset("A/A.TP2", "gh", "v1", "A.zip")],
        };
        let rx = start_async_archive_skip(input, vec![]);
        let (events, finished) = collect_events(&rx);
        let has_enum = events
            .iter()
            .any(|e| matches!(e, ArchiveSkipEvent::CandidateEnumerated { total: 1 }));
        assert!(has_enum, "must emit CandidateEnumerated with total=1");
        let (_summary, indices) = finished.expect("Finished arrives");
        assert_eq!(indices.len(), 0, "empty archive_dir ⇒ no skipped indices");
    }

    #[test]
    fn empty_expected_falls_back_to_always_download_with_per_asset_events() {
        let archive_dir = td();
        let input = AsyncSkipInput {
            archive_dir: archive_dir.clone(),
            assets: vec![
                asset("A/A.TP2", "gh", "v1", "A.zip"),
                asset("B/B.TP2", "wm", "v2", "B.zip"),
            ],
        };
        let rx = start_async_archive_skip(input, vec![]);
        let (events, finished) = collect_events(&rx);

        let started = events
            .iter()
            .filter(|e| matches!(e, ArchiveSkipEvent::AssetHashStarted { .. }))
            .count();
        let hashed = events
            .iter()
            .filter(|e| matches!(e, ArchiveSkipEvent::AssetHashed { .. }))
            .count();
        assert_eq!(started, 2, "one AssetHashStarted per asset");
        assert_eq!(hashed, 2, "one AssetHashed per asset");
        let (summary, indices) = finished.expect("Finished arrives");
        assert_eq!(summary.no_expected_hash, 2);
        assert_eq!(summary.skipped_present, 0);
        assert_eq!(indices.len(), 0);
        let _ = std::fs::remove_dir_all(&archive_dir);
    }

    #[test]
    fn present_archive_is_skipped_and_events_arrive_incrementally() {
        let archive_dir = td();
        let a = asset("AMOD/AMOD.TP2", "github", "v1", "A.zip");
        let name = archive_file_name(&a);
        std::fs::write(archive_dir.join(&name), b"DIRECT-AT-DEST").unwrap();
        let expected = meta_for(&archive_dir, &a);

        let input = AsyncSkipInput {
            archive_dir: archive_dir.clone(),
            assets: vec![a],
        };
        let rx = start_async_archive_skip(input, vec![expected]);
        let (events, finished) = collect_events(&rx);

        let has_enum = events
            .iter()
            .any(|e| matches!(e, ArchiveSkipEvent::CandidateEnumerated { total: 1 }));
        assert!(has_enum);
        let skip_event = events.iter().find(|e| {
            matches!(
                e,
                ArchiveSkipEvent::AssetHashed {
                    index: 0,
                    was_skipped: true,
                    dest_display: Some(_),
                    ..
                }
            )
        });
        assert!(
            skip_event.is_some(),
            "AssetHashed{{was_skipped:true,dest_display:Some}} for index 0 arrived"
        );
        let (summary, indices) = finished.expect("Finished arrives");
        assert_eq!(summary.skipped_present, 1);
        assert_eq!(indices, vec![0]);
        let _ = std::fs::remove_dir_all(&archive_dir);
    }

    #[test]
    fn async_summary_matches_sync_summary_for_same_input() {
        use crate::app::state::WizardState;
        use crate::install_runtime::archive_skip::skip_present_archives;

        let archive_dir = td();
        let a = asset("A/A.TP2", "gh", "v1", "A.zip");
        let b = asset("B/B.TP2", "wm", "v2", "B.zip");
        let name_a = archive_file_name(&a);
        std::fs::write(archive_dir.join(&name_a), b"A-BYTES").unwrap();
        let expected = vec![
            meta_for(&archive_dir, &a),
            ArchiveMeta {
                name: archive_file_name(&b),
                size: 7,
                hash: "ff00ff00ff00ff00ff00ff00ff00ff00".to_string(),
            },
        ];

        let mut state = WizardState::default();
        state.step1.mods_archive_folder = archive_dir.to_string_lossy().into_owned();
        state.step2.update_selected_update_assets = vec![a.clone(), b.clone()];
        let sync = skip_present_archives(&mut state, &expected);

        let input = AsyncSkipInput {
            archive_dir: archive_dir.clone(),
            assets: vec![a, b],
        };
        let rx = start_async_archive_skip(input, expected);
        let (_events, finished) = collect_events(&rx);
        let (async_summary, _indices) = finished.unwrap();

        assert_eq!(
            sync.skipped_present, async_summary.skipped_present,
            "skipped_present matches"
        );
        assert_eq!(
            sync.no_expected_hash, async_summary.no_expected_hash,
            "no_expected_hash matches"
        );
        assert_eq!(
            sync.missing_on_disk, async_summary.missing_on_disk,
            "missing_on_disk matches"
        );

        let _ = std::fs::remove_dir_all(&archive_dir);
    }

    #[test]
    fn install_cache_reuses_legacy_hash_named_tar_without_an_alias() {
        use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;

        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = CallerRoot::new("reused-legacy-tar");
        let archive_dir = root.root.join("archive");
        let destination = root.root.join("mods");
        std::fs::create_dir(&archive_dir).unwrap();
        std::fs::create_dir(&destination).unwrap();
        let selected = asset("Alpha/Alpha.TP2", "github", "v1", "Alpha.tar.gz");
        let name = archive_file_name(&selected);
        let logical = archive_dir.join(&name);
        std::fs::write(&logical, b"older archive bytes").unwrap();
        let hash = archive_store::hash_file(&logical).unwrap();
        let old = archive_dir.join(format!("{}.{hash}.gz", name.strip_suffix(".gz").unwrap()));
        std::fs::rename(&logical, &old).unwrap();
        let lock = InstallArchiveLock {
            resolved: BTreeMap::from([(name, hash.clone())]),
        };
        std::fs::write(
            destination.join(archive_store::INSTALL_LOCK_FILENAME),
            serde_json::to_vec(&lock).unwrap(),
        )
        .unwrap();
        let input = AsyncSkipInput {
            archive_dir: archive_dir.clone(),
            assets: vec![selected.clone()],
        };
        let rx = start_install_archive_skip(
            input,
            Vec::new(),
            destination.to_string_lossy().into_owned(),
        );
        let resolved = loop {
            if let ArchiveSkipEvent::Finished { resolved, .. } =
                rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap()
            {
                break resolved;
            }
        };
        assert_eq!(
            resolved,
            vec![(0, selected, ResolvedArchive { path: old, hash })]
        );
        assert!(!logical.exists());
        assert_eq!(std::fs::read_dir(archive_dir).unwrap().count(), 1);
    }

    #[test]
    fn hash_pool_size_is_ten() {
        assert_eq!(HASH_POOL_SIZE, 10);
    }
}
