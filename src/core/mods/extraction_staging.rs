// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::hash_map::RandomState;
use std::fmt;
use std::fs::{self, File, Metadata, OpenOptions, TryLockError};
use std::hash::BuildHasher;
use std::io::{self, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

const NAMESPACE: &str = ".bio-tmp";
const ROOT_MAGIC: &[u8] = b"BIO-STAGING-ROOT-1\n";
const LEASE_MAGIC: &[u8] = b"BIO-STAGING-LEASE-1\n";
const MAX_CANDIDATES: usize = 64;
const MAX_CONTROL_BYTES: usize = 65_536;

#[derive(Debug, Serialize, Deserialize)]
struct Owner {
    version: u32,
    id: String,
    identity: String,
    archive: PathBuf,
}

#[derive(Debug)]
pub(crate) struct CleanupDiagnostic {
    pub(crate) retained_path: PathBuf,
    pub(crate) error: String,
}

impl fmt::Display for CleanupDiagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "retained staging {}: {}",
            self.retained_path.display(),
            self.error
        )
    }
}

#[derive(Debug, Default)]
pub(crate) struct SweepReport {
    pub(crate) removed: Vec<PathBuf>,
    pub(crate) preserved: Vec<PathBuf>,
    pub(crate) warnings: Vec<String>,
}

fn coordination_path() -> Result<PathBuf, String> {
    let base = crate::platform_defaults::app_config_dir()
        .ok_or_else(|| "BIO application-data location unavailable".to_string())?;
    Ok(resolve_replacement_path(&base)?.join(".bio-tmp.lock"))
}

#[derive(Debug)]
struct RootGate {
    _file: File,
}

impl RootGate {
    fn acquire(root: &Path, coordination: &Path, create: bool) -> Result<Self, String> {
        require_dir(root)?;
        let parent = coordination
            .parent()
            .ok_or_else(|| "missing coordination parent".to_string())?;
        if create {
            fs::create_dir_all(parent)
                .map_err(|error| context("create application-data directory", parent, &error))?;
        }
        require_dir(parent)?;
        let path = coordination.to_path_buf();
        let opened = if create {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
        } else {
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        };
        let (mut file, created) = match opened {
            Ok(file) => (file, true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                require_file(&path)?;
                (
                    OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&path)
                        .map_err(|error| context("open root coordination", &path, &error))?,
                    false,
                )
            }
            Err(error) => return Err(context("create root coordination", &path, &error)),
        };
        lock_promptly(&file, &path)?;
        if created {
            file.write_all(ROOT_MAGIC)
                .and_then(|()| file.sync_all())
                .map_err(|error| context("initialize root coordination", &path, &error))?;
        } else if read_control_file(&mut file, &path)? != ROOT_MAGIC {
            return Err(format!(
                "unknown staging root coordination contents: {}",
                path.display()
            ));
        }
        require_file(&path)?;
        Ok(Self { _file: file })
    }
}

fn lock_promptly(file: &File, path: &Path) -> Result<(), String> {
    for _ in 0..50 {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
            Err(TryLockError::Error(error)) => {
                return Err(context("lock staging ownership", path, &error));
            }
        }
    }
    Err(format!("staging ownership lock busy: {}", path.display()))
}

#[derive(Debug)]
pub(crate) struct StagingJob {
    root: PathBuf,
    coordination: PathBuf,
    job_path: PathBuf,
    payload: PathBuf,
    lease: Option<File>,
    creation_gate: Option<RootGate>,
    owner_bytes: Option<Vec<u8>>,
    retained: bool,
    finished: bool,
}

impl StagingJob {
    pub(crate) fn create(root: &Path, identity: &str, archive: &Path) -> Result<Self, String> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let random = RandomState::new();
        let candidates = (0..MAX_CANDIDATES).map(|_| {
            let hash =
                random.hash_one((COUNTER.fetch_add(1, Ordering::Relaxed), std::process::id()));
            format!("j_{:012x}", hash & 0x0000_ffff_ffff_ffff)
        });
        Self::create_inner(root, identity, archive, candidates, |_| Ok(()))
    }

    fn create_inner(
        root: &Path,
        identity: &str,
        archive: &Path,
        candidates: impl IntoIterator<Item = String>,
        setup: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<Self, String> {
        fs::create_dir_all(root)
            .map_err(|error| context("create captured Mods Folder", root, &error))?;
        let root = fs::canonicalize(root)
            .map_err(|error| context("resolve captured Mods Folder", root, &error))?;
        require_dir(&root)?;
        let coordination = coordination_path()?;
        let gate = RootGate::acquire(&root, &coordination, true)?;
        let parent = root.join(NAMESPACE);
        match fs::create_dir(&parent) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => require_dir(&parent)?,
            Err(error) => return Err(context("create staging namespace", &parent, &error)),
        }
        let job_path = exclusive_job_path(&parent, candidates)?;
        let mut job = Self {
            root,
            coordination,
            payload: job_path.join("p"),
            job_path,
            lease: None,
            creation_gate: Some(gate),
            owner_bytes: None,
            retained: false,
            finished: false,
        };
        let initialized = job.initialize(identity, archive, setup);
        drop(job.creation_gate.take());
        if let Err(error) = initialized {
            return match job.finish() {
                Ok(()) => Err(error),
                Err(cleanup) => Err(format!("{error}; {cleanup}")),
            };
        }
        Ok(job)
    }

    fn initialize(
        &mut self,
        identity: &str,
        archive: &Path,
        setup: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        setup(&self.job_path)?;
        let lease_path = self.job_path.join("lease");
        let mut lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&lease_path)
            .map_err(|error| context("create job lease", &lease_path, &error))?;
        lock_promptly(&lease, &lease_path)?;
        lease
            .write_all(LEASE_MAGIC)
            .and_then(|()| lease.sync_all())
            .map_err(|error| context("initialize job lease", &lease_path, &error))?;
        self.lease = Some(lease);
        let owner = Owner {
            version: 1,
            id: self
                .job_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            identity: identity.to_string(),
            archive: archive.to_path_buf(),
        };
        let bytes = serde_json::to_vec(&owner)
            .map_err(|error| format!("serialize staging owner: {error}"))?;
        if bytes.len() > MAX_CONTROL_BYTES {
            return Err("staging owner metadata exceeds size limit".to_string());
        }
        write_new_control(&self.job_path.join("owner.json"), &bytes)?;
        self.owner_bytes = Some(bytes);
        fs::create_dir(&self.payload)
            .map_err(|error| context("create archive payload directory", &self.payload, &error))?;
        Ok(())
    }

    pub(crate) fn payload(&self) -> &Path {
        &self.payload
    }

    pub(crate) fn path(&self) -> &Path {
        &self.job_path
    }

    pub(crate) fn with_root_gate<T>(
        &self,
        action: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _gate = RootGate::acquire(&self.root, &self.coordination, false)?;
        require_dir(&self.root.join(NAMESPACE))?;
        require_dir(&self.job_path)?;
        action()
    }

    pub(crate) fn validate_replacement_candidate(&self, candidate: &Path) -> Result<(), String> {
        let namespace = self.root.join(NAMESPACE);
        let coordination = self.coordination.clone();
        let refusal = |reason: String| {
            format!(
                "refusing replacement candidate {}; protected staging namespace {} and coordination {}: {reason}",
                candidate.display(),
                namespace.display(),
                coordination.display()
            )
        };
        if candidate.components().any(|component| {
            let name = component.as_os_str();
            name.eq_ignore_ascii_case(NAMESPACE) || name.eq_ignore_ascii_case(".bio-tmp.lock")
        }) {
            return Err(refusal("reserved staging component".to_string()));
        }
        let resolved = resolve_replacement_path(candidate).map_err(refusal)?;
        if [&namespace, &coordination]
            .into_iter()
            .any(|protected| path_within(&resolved, protected) || path_within(protected, &resolved))
        {
            return Err(refusal(format!(
                "resolved candidate {} overlaps protected control paths",
                resolved.display()
            )));
        }
        Ok(())
    }

    pub(crate) fn validate_promotion_source(&self, source: &Path) -> Result<(), String> {
        let prepared = self.job_path.join("prepared");
        let resolved = require_dir(source).and_then(|()| {
            fs::canonicalize(source)
                .map_err(|error| context("resolve owned promotion source", source, &error))
        })?;
        if path_within(&resolved, &self.payload)
            || (path_within(&resolved, &prepared) && path_within(&prepared, &resolved))
        {
            Ok(())
        } else {
            Err(format!(
                "refusing promotion source {}; resolved {}; expected owned payload {} or prepared {}; protected staging namespace {} and coordination {}",
                source.display(),
                resolved.display(),
                self.payload.display(),
                prepared.display(),
                self.root.join(NAMESPACE).display(),
                self.coordination.display()
            ))
        }
    }

    pub(crate) fn retain(&mut self, record: &str) -> Result<(), String> {
        self.retained = true;
        require_dir(&self.root.join(NAMESPACE))?;
        require_dir(&self.job_path)?;
        write_new_control(&self.job_path.join("retain"), b"BIO-STAGING-RETAIN-1\n")?;
        self.record_recovery(record)
    }

    pub(crate) fn record_recovery(&self, record: &str) -> Result<(), String> {
        require_dir(&self.root.join(NAMESPACE))?;
        require_dir(&self.job_path)?;
        let path = self.job_path.join("recovery.txt");
        if entry_exists(&path)? {
            require_file(&path)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| context("open recovery record", &path, &error))?;
        writeln!(file, "{record}")
            .and_then(|()| file.sync_all())
            .map_err(|error| context("persist recovery record", &path, &error))
    }

    pub(crate) fn recovery_diagnostic(&self) -> String {
        if !self.retained {
            return String::new();
        }
        let path = self.job_path.join("recovery.txt");
        let record = match read_control(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) => error,
        };
        format!("; recovery record {}: {record}", path.display())
    }

    pub(crate) fn release_recovery(&mut self) -> Result<(), String> {
        self.record_recovery("placement and configuration complete")?;
        let marker = self.job_path.join("retain");
        require_file(&marker)?;
        fs::remove_file(&marker)
            .map_err(|error| context("complete recovery retention", &marker, &error))?;
        let record = self.job_path.join("recovery.txt");
        fs::remove_file(&record)
            .map_err(|error| context("remove completed recovery record", &record, &error))?;
        self.retained = false;
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<(), CleanupDiagnostic> {
        self.finish_with(remove_entry)
    }

    fn finish_with(
        mut self,
        mut remove: impl FnMut(&Path, bool) -> io::Result<()>,
    ) -> Result<(), CleanupDiagnostic> {
        let result = self.cleanup(&mut remove);
        self.finished = true;
        result.map_err(|error| CleanupDiagnostic {
            retained_path: self.job_path.clone(),
            error,
        })
    }

    fn cleanup(
        &mut self,
        remove: &mut impl FnMut(&Path, bool) -> io::Result<()>,
    ) -> Result<(), String> {
        drop(self.creation_gate.take());
        let _gate = RootGate::acquire(&self.root, &self.coordination, false)?;
        require_dir(&self.root.join(NAMESPACE))?;
        require_dir(&self.job_path)?;
        if self.retained
            || entry_exists(&self.job_path.join("retain"))?
            || entry_exists(&self.job_path.join("recovery.txt"))?
        {
            return Err("recovery retention is active; inspect recovery.txt and preserve surviving mod trees".to_string());
        }
        if let Some(expected) = &self.owner_bytes
            && read_control(&self.job_path.join("owner.json"))? != *expected
        {
            return Err("staging owner identity changed".to_string());
        }
        validate_tree(&self.job_path, 0)?;
        drop(self.lease.take());
        remove_tree(&self.job_path, remove, 0)?;
        remove_empty_parent(&self.root.join(NAMESPACE))
    }
}

impl Drop for StagingJob {
    fn drop(&mut self) {
        if !self.finished
            && let Err(error) = self.cleanup(&mut remove_entry)
        {
            tracing::warn!(
                target = "orchestrator",
                "retained staging {} during cleanup: {error}",
                self.job_path.display()
            );
        }
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 14
        && id.starts_with("j_")
        && id.as_bytes()[2..]
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
}

fn exclusive_job_path(
    parent: &Path,
    candidates: impl IntoIterator<Item = String>,
) -> Result<PathBuf, String> {
    for id in candidates.into_iter().take(MAX_CANDIDATES) {
        if !valid_id(&id) {
            return Err(format!("invalid compact staging candidate: {id}"));
        }
        let candidate = parent.join(id);
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(context(
                    "exclusively create staging job",
                    &candidate,
                    &error,
                ));
            }
        }
    }
    Err(format!(
        "compact staging ID collision retry exhausted under {}",
        parent.display()
    ))
}

fn path_within(path: &Path, parent: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut parts = path.components();
        parent.components().all(|expected| {
            parts.next().is_some_and(|actual| {
                actual
                    .as_os_str()
                    .eq_ignore_ascii_case(expected.as_os_str())
            })
        })
    }
    #[cfg(not(windows))]
    {
        path.starts_with(parent)
    }
}

fn resolve_replacement_path(path: &Path) -> Result<PathBuf, String> {
    let mut existing = std::path::absolute(path)
        .map_err(|error| context("resolve absolute replacement path", path, &error))?;
    let mut missing = Vec::new();
    loop {
        match fs::symlink_metadata(&existing) {
            Ok(_) => {
                let mut resolved = fs::canonicalize(&existing).map_err(|error| {
                    context("resolve existing replacement ancestor", &existing, &error)
                })?;
                if !fs::metadata(&resolved)
                    .map_err(|error| {
                        context("inspect resolved replacement ancestor", &resolved, &error)
                    })?
                    .is_dir()
                {
                    return Err(format!(
                        "replacement ancestor is not a directory: {}",
                        resolved.display()
                    ));
                }
                for component in missing.into_iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(Component::Normal(name)) = existing.components().next_back() else {
                    return Err(format!(
                        "uncertain missing replacement component: {}",
                        existing.display()
                    ));
                };
                missing.push(name.to_os_string());
                if !existing.pop() {
                    return Err(format!(
                        "replacement path has no existing ancestor: {}",
                        path.display()
                    ));
                }
            }
            Err(error) => return Err(context("inspect replacement candidate", &existing, &error)),
        }
    }
}

fn context(operation: &str, path: &Path, error: &io::Error) -> String {
    format!("{operation} {}: {error}", path.display())
}

fn is_reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn ordinary_metadata(path: &Path) -> Result<Metadata, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| context("inspect staging object", path, &error))?;
    if is_reparse(&metadata) || metadata.file_type().is_symlink() {
        return Err(format!(
            "refusing linked/reparse staging object: {}",
            path.display()
        ));
    }
    Ok(metadata)
}

fn require_dir(path: &Path) -> Result<(), String> {
    if ordinary_metadata(path)?.is_dir() {
        Ok(())
    } else {
        Err(format!(
            "expected ordinary staging directory: {}",
            path.display()
        ))
    }
}

fn require_file(path: &Path) -> Result<(), String> {
    if ordinary_metadata(path)?.is_file() {
        Ok(())
    } else {
        Err(format!(
            "expected ordinary staging file: {}",
            path.display()
        ))
    }
}

fn entry_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(context("inspect staging entry", path, &error)),
    }
}

fn read_control(path: &Path) -> Result<Vec<u8>, String> {
    require_file(path)?;
    let mut file =
        File::open(path).map_err(|error| context("open staging control", path, &error))?;
    read_control_file(&mut file, path)
}

fn read_control_file(file: &mut File, path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    file.rewind()
        .and_then(|()| file.take(65_537).read_to_end(&mut bytes))
        .map_err(|error| context("read staging control", path, &error))?;
    if bytes.len() > MAX_CONTROL_BYTES {
        return Err(format!("oversized staging control: {}", path.display()));
    }
    Ok(bytes)
}

fn write_new_control(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| context("create staging control", path, &error))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| context("persist staging control", path, &error))
}

fn validate_tree(path: &Path, depth: usize) -> Result<(), String> {
    if depth > 512 {
        return Err(format!("staging cleanup depth limit at {}", path.display()));
    }
    let metadata = ordinary_metadata(path)?;
    if metadata.is_file() {
        return Ok(());
    }
    if !metadata.is_dir() {
        return Err(format!("unknown staging object type: {}", path.display()));
    }
    for entry in
        fs::read_dir(path).map_err(|error| context("inspect staging descendants", path, &error))?
    {
        let entry = entry.map_err(|error| context("read staging descendant", path, &error))?;
        validate_tree(&entry.path(), depth + 1)?;
    }
    Ok(())
}

fn remove_entry(path: &Path, directory: bool) -> io::Result<()> {
    if directory {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

fn remove_tree(
    path: &Path,
    remove: &mut impl FnMut(&Path, bool) -> io::Result<()>,
    depth: usize,
) -> Result<(), String> {
    if depth > 512 {
        return Err(format!("staging cleanup depth limit at {}", path.display()));
    }
    let metadata = ordinary_metadata(path)?;
    if metadata.is_dir() {
        for entry in fs::read_dir(path)
            .map_err(|error| context("list owned staging cleanup", path, &error))?
        {
            let entry =
                entry.map_err(|error| context("read owned staging cleanup entry", path, &error))?;
            remove_tree(&entry.path(), remove, depth + 1)?;
        }
    } else if !metadata.is_file() {
        return Err(format!(
            "unknown staging cleanup object: {}",
            path.display()
        ));
    }
    remove(path, metadata.is_dir())
        .map_err(|error| context("remove owned staging entry", path, &error))
}

fn remove_empty_parent(path: &Path) -> Result<(), String> {
    require_dir(path)?;
    match fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(error)
            if error.kind() == io::ErrorKind::DirectoryNotEmpty
                || error.kind() == io::ErrorKind::NotFound =>
        {
            Ok(())
        }
        Err(error) => Err(context("remove empty staging namespace", path, &error)),
    }
}

pub(crate) fn sweep_abandoned(root: &Path) -> Result<SweepReport, String> {
    sweep_abandoned_at(root, &coordination_path()?)
}

fn sweep_abandoned_at(root: &Path, coordination: &Path) -> Result<SweepReport, String> {
    let mut report = SweepReport::default();
    if !root
        .try_exists()
        .map_err(|error| context("inspect known Mods Folder", root, &error))?
    {
        return Ok(report);
    }
    let root = fs::canonicalize(root)
        .map_err(|error| context("resolve known Mods Folder", root, &error))?;
    require_dir(&root)?;
    let parent = root.join(NAMESPACE);
    if !entry_exists(&parent)? {
        return Ok(report);
    }
    require_dir(&parent)?;
    if !entry_exists(coordination)? {
        report.preserved.push(parent);
        return Ok(report);
    }
    let _gate = RootGate::acquire(&root, coordination, false)?;
    require_dir(&parent)?;
    for entry in fs::read_dir(&parent)
        .map_err(|error| context("list known staging namespace", &parent, &error))?
    {
        let entry = entry.map_err(|error| context("read known staging job", &parent, &error))?;
        let path = entry.path();
        match sweep_candidate(&path) {
            Ok(true) => report.removed.push(path),
            Ok(false) => report.preserved.push(path),
            Err(error) => {
                report.preserved.push(path);
                report.warnings.push(error);
            }
        }
    }
    remove_empty_parent(&parent)?;
    Ok(report)
}

fn sweep_candidate(path: &Path) -> Result<bool, String> {
    let id = path.file_name().unwrap_or_default().to_string_lossy();
    if !valid_id(&id) {
        return Ok(false);
    }
    require_dir(path)?;
    if entry_exists(&path.join("retain"))? || entry_exists(&path.join("recovery.txt"))? {
        return Ok(false);
    }
    let bytes = read_control(&path.join("owner.json"))?;
    let owner: Owner = serde_json::from_slice(&bytes)
        .map_err(|error| format!("unknown staging owner {}: {error}", path.display()))?;
    if owner.version != 1 || owner.id != id {
        return Ok(false);
    }
    let lease_path = path.join("lease");
    require_file(&lease_path)?;
    let mut lease = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lease_path)
        .map_err(|error| context("open abandoned-job lease", &lease_path, &error))?;
    match lease.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(false),
        Err(TryLockError::Error(error)) => {
            return Err(context("verify abandoned-job lease", &lease_path, &error));
        }
    }
    if read_control_file(&mut lease, &lease_path)? != LEASE_MAGIC
        || read_control(&path.join("owner.json"))? != bytes
    {
        return Ok(false);
    }
    validate_tree(path, 0)?;
    drop(lease);
    remove_tree(path, &mut remove_entry, 0)?;
    Ok(true)
}

pub(crate) fn sweep_and_log(root: &Path) {
    log_sweep_report(root, sweep_abandoned(root));
}

fn log_sweep_report(root: &Path, result: Result<SweepReport, String>) {
    match result {
        Ok(report) => {
            for warning in report.warnings {
                tracing::warn!(
                    target = "orchestrator",
                    "staging sweep {}: {warning}",
                    root.display()
                );
            }
            tracing::debug!(
                target = "orchestrator",
                "staging sweep {} removed {} jobs and preserved {} entries",
                root.display(),
                report.removed.len(),
                report.preserved.len()
            );
        }
        Err(error) => tracing::warn!(
            target = "orchestrator",
            "staging sweep {}: {error}",
            root.display()
        ),
    }
}

pub(crate) fn sweep_roots_in_background(roots: Vec<PathBuf>) {
    if roots.is_empty() {
        return;
    }
    let coordination = coordination_path();
    if let Err(error) = std::thread::Builder::new()
        .name("bio-staging-sweep".to_string())
        .spawn(move || {
            for root in roots {
                let report = coordination
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|path| sweep_abandoned_at(&root, path));
                log_sweep_report(&root, report);
            }
        })
    {
        tracing::warn!(
            target = "orchestrator",
            "start staging sweep worker: {error}"
        );
    }
}

fn contains_namespace(path: &Path) -> bool {
    path.components()
        .any(|component| component.as_os_str().eq_ignore_ascii_case(NAMESPACE))
}

pub(crate) fn should_scan_path(path: &Path) -> bool {
    if contains_namespace(path) {
        return false;
    }
    fs::canonicalize(path).is_ok_and(|resolved| !contains_namespace(&resolved))
}

pub(crate) fn member_destination(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    let name = relative.to_string_lossy();
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
        || name
            .split(['/', '\\'])
            .any(|part| part == ".." || part.contains(':'))
        || name.starts_with(['/', '\\'])
    {
        return Err(format!(
            "archive member {} escapes payload root {}",
            relative.display(),
            root.display()
        ));
    }
    require_dir(root)?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component);
        if entry_exists(&current)? {
            ordinary_metadata(&current)?;
        }
    }
    Ok(root.join(relative))
}

#[cfg(test)]
#[path = "extraction_staging_tests.rs"]
pub(crate) mod staging_tests;
