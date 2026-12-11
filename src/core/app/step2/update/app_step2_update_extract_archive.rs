// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::path::{Path, PathBuf};
use std::{fs, io};

use chrono::Local;
use walkdir::WalkDir;

use crate::app::mod_downloads;
use crate::mods::{self, CleanupDiagnostic, StagingJob};

use super::super::app_step2_update_source_refs::{InstalledRecord, installed_archive_record};
use super::plan::Step2UpdateExtractJob;

#[path = "app_step2_update_extract_archive/rar_extract.rs"]
pub mod rar_extract;
#[path = "app_step2_update_extract_archive/seven_zip_extract.rs"]
pub mod seven_zip_extract;
#[path = "app_step2_update_extract_archive/tar_gz_extract.rs"]
pub mod tar_gz_extract;
#[path = "app_step2_update_extract_archive/zip_extract.rs"]
pub mod zip_extract;

pub(crate) fn extract_one_archive(
    job: &Step2UpdateExtractJob,
) -> Result<(PathBuf, InstalledRecord), String> {
    extract_one_archive_with_context(job, true)
}

pub(crate) fn extract_one_archive_global(
    job: &Step2UpdateExtractJob,
) -> Result<(PathBuf, InstalledRecord), String> {
    extract_one_archive_with_context(job, false)
}

fn extract_one_archive_with_context(
    job: &Step2UpdateExtractJob,
    restore_configs: bool,
) -> Result<(PathBuf, InstalledRecord), String> {
    extract_one_archive_with_ops(job, restore_configs, &mut FilesystemPlacement)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PlacementOperation {
    Backup,
    Rename,
    CopyDirectory,
    CopyFile,
    Config,
}

trait PlacementOps {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        source: &Path,
        destination: &Path,
    ) -> Result<(), String>;
}

struct FilesystemPlacement;

impl PlacementOps for FilesystemPlacement {
    fn checkpoint(
        &mut self,
        _operation: PlacementOperation,
        _source: &Path,
        _destination: &Path,
    ) -> Result<(), String> {
        Ok(())
    }
}

fn extract_one_archive_with_ops(
    job: &Step2UpdateExtractJob,
    restore_configs: bool,
    ops: &mut impl PlacementOps,
) -> Result<(PathBuf, InstalledRecord), String> {
    mods::sweep_and_log(&job.mods_root);
    let mut staging = StagingJob::create(&job.mods_root, &job.tp_file, &job.archive_path)?;
    let result = (|| {
        let format_path = job
            .logical_archive_name
            .as_deref()
            .map_or(job.archive_path.as_path(), Path::new);
        extract_archive(&job.archive_path, format_path, staging.payload())?;
        let extracted_root = find_extracted_mod_root(
            staging.payload(),
            &job.tp_file,
            &job.aliases,
            job.subdir_require.as_deref(),
        )?;
        apply_tp2_rename(&extracted_root, job.tp2_rename.as_ref())?;
        let target_root = resolve_target_root(job, &extracted_root)?;
        replace_mod_root_with_ops(
            job.target_root.as_deref(),
            &target_root,
            &extracted_root,
            &job.backup_root,
            &job.backup_version_tag,
            &mut staging,
            ops,
        )?;
        if restore_configs {
            ops.checkpoint(PlacementOperation::Config, &extracted_root, &target_root)?;
            crate::app::modlist_config_files::restore_pending_mod_configs_for_mod(
                &job.tp_file,
                job.installed_source_id.as_deref().unwrap_or_default(),
                &job.aliases,
                &target_root,
            )
            .map_err(|error| {
                format!(
                    "restore configuration in installed tree {}: {error}",
                    target_root.display()
                )
            })?;
        }
        if let Err(error) = staging.release_recovery() {
            tracing::warn!(
                target = "orchestrator",
                "installed {} at {}; recovery staging {} retained: {error}",
                job.tp_file,
                target_root.display(),
                staging.path().display()
            );
        }
        Ok((target_root, installed_record(job)))
    })()
    .map_err(|error: String| {
        let staging_segment = if staging.is_retained() {
            format!("; staging {}", staging.path().display())
        } else {
            String::new()
        };
        format!(
            "extract/install {} from {} under captured Mods Folder {}{staging_segment}: {error}{}",
            job.tp_file,
            job.archive_path.display(),
            job.mods_root.display(),
            staging.recovery_diagnostic()
        )
    });
    finish_extraction(result, staging.finish(), &job.tp_file)
}

fn finish_extraction<T>(
    result: Result<T, String>,
    cleanup: Result<(), CleanupDiagnostic>,
    identity: &str,
) -> Result<T, String> {
    match (result, cleanup) {
        (Err(primary), Err(cleanup)) => Err(format!("{primary}; cleanup: {cleanup}")),
        (Ok(value), Err(cleanup)) => {
            tracing::warn!(
                target = "orchestrator",
                "installed {identity}; cleanup: {cleanup}"
            );
            Ok(value)
        }
        (result, Ok(())) => result,
    }
}

fn installed_record(job: &Step2UpdateExtractJob) -> InstalledRecord {
    let mut archive = installed_archive_record(&job.archive_path)
        .inspect_err(|err| {
            tracing::warn!(
                target = "orchestrator",
                "record archive for {}: {err} (share codes carry no hash for it until the next fetch)",
                job.tp_file
            );
        })
        .ok();
    if let (Some(archive), Some(logical_name)) = (&mut archive, &job.logical_archive_name) {
        archive.name.clone_from(logical_name);
    }
    if let (Some(archive), Some(remote)) = (archive.as_mut(), job.remote_file.as_ref())
        && remote.size.is_none_or(|size| size == archive.size)
    {
        archive.last_modified.clone_from(&remote.last_modified);
        archive.etag.clone_from(&remote.etag);
    }
    InstalledRecord {
        tp2: job.tp_file.clone(),
        source_id: job.installed_source_id.clone(),
        source_ref: job.installed_source_ref.clone(),
        resolved_repository: job.resolved_repository.clone(),
        archive,
    }
}

fn resolve_target_root(
    job: &Step2UpdateExtractJob,
    extracted_root: &Path,
) -> Result<PathBuf, String> {
    let folder_name = extracted_root
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "extracted mod folder name is missing".to_string())?;
    Ok(job.mods_root.join(folder_name))
}

fn extract_archive(archive_path: &Path, format_path: &Path, out_dir: &Path) -> Result<(), String> {
    if zip_extract::is_zip_archive(format_path) {
        return zip_extract::extract_zip_archive(archive_path, out_dir);
    }
    if tar_gz_extract::is_tar_gz_archive(format_path) {
        return tar_gz_extract::extract_tar_gz_archive(archive_path, out_dir);
    }
    if seven_zip_extract::is_seven_zip_archive(format_path) {
        return seven_zip_extract::extract_seven_zip_archive(archive_path, out_dir);
    }
    if rar_extract::is_rar_archive(format_path) {
        return rar_extract::extract_rar_archive(archive_path, out_dir);
    }
    Err("unsupported archive format (only .zip, .tar.gz, .7z, and .rar supported)".to_string())
}

fn find_extracted_mod_root(
    root: &Path,
    tp_file: &str,
    aliases: &[String],
    subdir_require: Option<&str>,
) -> Result<PathBuf, String> {
    let accepted = accepted_tp2_names(tp_file, aliases);
    let subdir_require = subdir_require
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());
    let mut matched_tp2 = None::<PathBuf>;
    for entry in WalkDir::new(root).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".tp2") {
            continue;
        }
        if let Some(required) = subdir_require.as_deref()
            && !path
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains(required)
        {
            continue;
        }
        if accepted
            .iter()
            .any(|expected| mod_downloads::normalize_mod_download_tp2(name) == *expected)
        {
            if tp2_parent_matches(path, &accepted) {
                matched_tp2 = Some(path.to_path_buf());
                break;
            }
            if matched_tp2.is_none() {
                matched_tp2 = Some(path.to_path_buf());
            }
        }
    }
    let tp2_path = matched_tp2.ok_or_else(|| {
        subdir_require.as_deref().map_or_else(
            || "matching .tp2 not found in extracted archive".to_string(),
            |required| {
                format!(
                    "matching .tp2 not found in extracted archive under required path: {required}"
                )
            },
        )
    })?;
    let tp2_parent = tp2_path
        .parent()
        .ok_or_else(|| "matching .tp2 parent folder not found".to_string())?;
    if tp2_parent
        .file_name()
        .and_then(|value| value.to_str())
        .is_some_and(|value| {
            accepted
                .iter()
                .any(|expected| mod_downloads::normalize_mod_download_tp2(value) == *expected)
        })
    {
        return Ok(tp2_parent.to_path_buf());
    }
    let mod_dir = find_matching_child_mod_dir(tp2_parent, &accepted)
        .or_else(|| {
            backup_folder_from_tp2(&tp2_path)
                .and_then(|name| find_child_dir_named(tp2_parent, &name))
        })
        .ok_or_else(|| MOD_FOLDER_NOT_FOUND.to_string())?;
    let file_name = tp2_path
        .file_name()
        .ok_or_else(|| "matching .tp2 file name is missing".to_string())?;
    let destination = mod_dir.join(file_name);
    if !destination.exists() {
        fs::rename(&tp2_path, &destination).map_err(|err| err.to_string())?;
    }
    Ok(mod_dir)
}

fn tp2_parent_matches(path: &Path, accepted: &[String]) -> bool {
    path.parent()
        .and_then(|parent| parent.file_name())
        .and_then(|value| value.to_str())
        .is_some_and(|value| {
            accepted
                .iter()
                .any(|expected| mod_downloads::normalize_mod_download_tp2(value) == *expected)
        })
}

pub(crate) fn accepted_tp2_names(tp_file: &str, aliases: &[String]) -> Vec<String> {
    let mut accepted = vec![mod_downloads::normalize_mod_download_tp2(tp_file)];
    for alias in aliases {
        let alias = mod_downloads::normalize_mod_download_tp2(alias);
        if !alias.is_empty() && !accepted.iter().any(|existing| existing == &alias) {
            accepted.push(alias);
        }
    }
    accepted
}

fn find_matching_child_mod_dir(parent: &Path, accepted: &[String]) -> Option<PathBuf> {
    let mut matches = Vec::new();
    for entry in fs::read_dir(parent).ok()? {
        let entry = entry.ok()?;
        if !entry.file_type().ok()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if accepted.iter().any(|expected| {
            mod_downloads::normalize_mod_download_tp2(&name.to_string_lossy()) == *expected
        }) {
            matches.push(entry.path());
        }
    }
    if matches.len() == 1 {
        matches.pop()
    } else {
        None
    }
}

const BACKUP_KEYWORD: &str = "backup";
const MOD_FOLDER_NOT_FOUND: &str = "matching mod folder not found for root-level .tp2 (add the folder name under Other TP2 or folder names)";

fn backup_folder_from_tp2(tp2_path: &Path) -> Option<String> {
    let bytes = fs::read(tp2_path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let line = text
        .lines()
        .map(str::trim_start)
        .find(|line| line.to_ascii_lowercase().starts_with(BACKUP_KEYWORD))?;
    let rest = line.get(BACKUP_KEYWORD.len()..)?.trim();
    let open = rest.find(['~', '"', '%'])?;
    let quote = rest.get(open..)?.chars().next()?;
    let after_open = rest.get(open + quote.len_utf8()..)?;
    let value = after_open.get(..after_open.find(quote)?)?;
    let normalized = value.replace('\\', "/");
    let segment = normalized.split('/').find(|segment| !segment.is_empty())?;
    if segment == "." || segment == ".." {
        return None;
    }
    Some(segment.to_string())
}

fn find_child_dir_named(parent: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(parent)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(name)
        })
        .map(|entry| entry.path())
}

fn apply_tp2_rename(
    extracted_root: &Path,
    rename: Option<&mod_downloads::ModDownloadTp2Rename>,
) -> Result<(), String> {
    let Some(rename) = rename else {
        return Ok(());
    };
    let Some(source) = find_tp2_rename_source(extracted_root, &rename.from) else {
        return Err(format!("tp2 rename source not found: {}", rename.from));
    };
    let destination = source
        .parent()
        .ok_or_else(|| "tp2 rename source parent not found".to_string())?
        .join(&rename.to);
    if source == destination {
        return Ok(());
    }
    if destination.exists() {
        return Err(format!("tp2 rename target already exists: {}", rename.to));
    }
    fs::rename(&source, &destination).map_err(|err| err.to_string())
}

fn find_tp2_rename_source(extracted_root: &Path, from: &str) -> Option<PathBuf> {
    let direct = extracted_root.join(from);
    if direct.is_file() {
        return Some(direct);
    }
    let expected = mod_downloads::normalize_mod_download_tp2(from);
    if expected.is_empty() {
        return None;
    }
    for entry in WalkDir::new(extracted_root)
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if mod_downloads::normalize_mod_download_tp2(name) == expected {
            return Some(path.to_path_buf());
        }
    }
    None
}

fn replace_mod_root_with_ops(
    existing_root: Option<&Path>,
    target_root: &Path,
    extracted_root: &Path,
    backup_root: &Path,
    backup_version_tag: &str,
    staging: &mut StagingJob,
    ops: &mut impl PlacementOps,
) -> Result<(), String> {
    if let Some(existing_root) = existing_root {
        staging.validate_replacement_candidate(existing_root)?;
    }
    staging.validate_replacement_candidate(target_root)?;
    staging.validate_promotion_source(extracted_root)?;
    staging.retain(&format!(
        "original={existing_root:?}; target={}; extracted={}; backup_root={}",
        target_root.display(),
        extracted_root.display(),
        backup_root.display()
    ))?;
    let mut backups = Vec::new();
    let mut promotion_started = false;
    let result = (|| {
        if let Some(existing_root) = existing_root
            && existing_root != target_root
            && existing_root.try_exists().map_err(|error| {
                format!("inspect existing mod {}: {error}", existing_root.display())
            })?
        {
            backup_and_record(
                existing_root,
                backup_root,
                backup_version_tag,
                staging,
                ops,
                &mut backups,
            )?;
        }
        if fs::symlink_metadata(target_root).is_ok() {
            backup_and_record(
                target_root,
                backup_root,
                backup_version_tag,
                staging,
                ops,
                &mut backups,
            )?;
        }
        rename_or_copy(
            extracted_root,
            target_root,
            staging,
            ops,
            &mut promotion_started,
        )?;
        staging.record_recovery(&format!(
            "promoted installed tree={}",
            target_root.display()
        ))
    })();
    let disk_changed = promotion_started || !backups.is_empty();
    result.map_err(|error| {
        if !disk_changed {
            match staging.drop_retention() {
                Ok(()) => {
                    return format!(
                        "{error}; nothing changed on disk; final Mods destination={}",
                        target_root.display()
                    );
                }
                Err(drop_error) => tracing::warn!(
                    target = "orchestrator",
                    "placement changed nothing; staging {} still retained: {drop_error}",
                    staging.path().display()
                ),
            }
        }
        format!("{error}; recovery staging={}; extracted={}; final Mods destination={}; completed backups={backups:?}", staging.path().display(), extracted_root.display(), target_root.display())
    })
}

fn backup_and_record(
    root: &Path,
    backup_root: &Path,
    tag: &str,
    staging: &StagingJob,
    ops: &mut impl PlacementOps,
    backups: &mut Vec<PathBuf>,
) -> Result<(), String> {
    staging.validate_replacement_candidate(root)?;
    let backup = backup_existing_mod_root(root, backup_root, tag, staging, ops)?;
    let recorded = staging.record_recovery(&format!(
        "completed backup {} -> {}",
        root.display(),
        backup.display()
    ));
    backups.push(backup);
    recorded
}

fn backup_existing_mod_root(
    root: &Path,
    backup_root: &Path,
    backup_version_tag: &str,
    staging: &StagingJob,
    ops: &mut impl PlacementOps,
) -> Result<PathBuf, String> {
    let parent = root
        .parent()
        .ok_or_else(|| "current mod folder has no parent".to_string())?;
    if !same_windows_drive(parent, backup_root) {
        return Err("Backup must be on the same drive as Mods Folder".to_string());
    }
    let name = sanitize_backup_name_part(
        root.file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("mod"),
    );
    let version_or_ref = sanitize_backup_name_part(backup_version_tag);
    let ts = Local::now().format("%Y-%m-%d_%H-%M-%S");
    for suffix in 0..64 {
        let suffix = if suffix == 0 {
            String::new()
        } else {
            format!("__{suffix}")
        };
        let backup = backup_root.join(format!("{name}__{version_or_ref}__{ts}{suffix}"));
        if backup_candidate_occupied(&backup)? {
            continue;
        }
        staging.validate_replacement_candidate(root)?;
        staging.validate_replacement_candidate(&backup)?;
        ops.checkpoint(PlacementOperation::Backup, root, &backup)?;
        staging.validate_replacement_candidate(root)?;
        staging.validate_replacement_candidate(&backup)?;
        fs::create_dir_all(backup_root)
            .map_err(|error| format!("create backup root {}: {error}", backup_root.display()))?;
        staging.validate_replacement_candidate(root)?;
        staging.validate_replacement_candidate(&backup)?;
        if backup_candidate_occupied(&backup)? {
            continue;
        }
        match fs::rename(root, &backup) {
            Ok(()) => return Ok(backup),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
                ) && backup_candidate_occupied(&backup)? => {}
            Err(error) => {
                return Err(format!(
                    "backup mod {} -> {}: {error}",
                    root.display(),
                    backup.display()
                ));
            }
        }
    }
    Err(format!(
        "backup candidate collision retry exhausted for {} under {}",
        root.display(),
        backup_root.display()
    ))
}

fn backup_candidate_occupied(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!(
            "inspect backup candidate {}: {error}",
            path.display()
        )),
    }
}

fn sanitize_backup_name_part(value: &str) -> String {
    let cleaned = value
        .trim()
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            _ if ch.is_control() => '-',
            _ => ch,
        })
        .collect::<String>();
    let cleaned = cleaned.trim_matches([' ', '.']).trim();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned.to_string()
    }
}

fn same_windows_drive(left: &Path, right: &Path) -> bool {
    let left = left.to_string_lossy();
    let right = right.to_string_lossy();
    left.get(..2)
        .zip(right.get(..2))
        .is_none_or(|(left, right)| !left.ends_with(':') || left.eq_ignore_ascii_case(right))
}

fn rename_or_copy(
    src: &Path,
    dst: &Path,
    staging: &StagingJob,
    ops: &mut impl PlacementOps,
    disk_changed: &mut bool,
) -> Result<(), String> {
    staging.validate_replacement_candidate(dst)?;
    staging.validate_promotion_source(src)?;
    require_absent_target(dst)?;
    let checkpoint = ops.checkpoint(PlacementOperation::Rename, src, dst);
    staging.validate_replacement_candidate(dst)?;
    staging.validate_promotion_source(src)?;
    require_absent_target(dst)?;
    let renamed = checkpoint.and_then(|()| {
        fs::rename(src, dst).map_err(|error| {
            format!(
                "rename extracted tree {} -> {}: {error}",
                src.display(),
                dst.display()
            )
        })
    });
    let Err(rename_error) = renamed else {
        *disk_changed = true;
        return Ok(());
    };
    let copied = copy_dir_all(src, dst, staging, ops);
    *disk_changed = copied.is_ok() || !confirmed_absent(&fs::symlink_metadata(dst));
    copied.map_err(|error| format!("{error}; initial rename: {rename_error}"))
}

fn confirmed_absent(probe: &std::io::Result<fs::Metadata>) -> bool {
    matches!(probe, Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

fn require_absent_target(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "inspect promotion target {}: {error}",
            path.display()
        )),
        Ok(_) => Err(format!(
            "promotion target already exists; preserve both trees: {}",
            path.display()
        )),
    }
}

struct CopyDestination<'a> {
    root: &'a Path,
    resolved_root: PathBuf,
}

impl CopyDestination<'_> {
    fn validate_parent(&self, parent: &Path) -> Result<(), String> {
        let relative = parent.strip_prefix(self.root).map_err(|_| {
            format!(
                "copy parent {} is outside final destination {}",
                parent.display(),
                self.root.display()
            )
        })?;
        let mut path = self.root.to_path_buf();
        require_copy_parent(&path)?;
        for component in relative.components() {
            path.push(component);
            require_copy_parent(&path)?;
        }
        let resolved = resolve_copy_destination(parent)?;
        if resolved != self.resolved_root.join(relative) {
            return Err(format!("final copy parent changed: {}", parent.display()));
        }
        Ok(())
    }
}

fn require_copy_parent(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("inspect final copy parent {}: {error}", path.display()))?;
    if !metadata.is_dir() || placement_reparse(&metadata) {
        return Err(format!(
            "refusing linked or non-directory final copy parent {}",
            path.display()
        ));
    }
    Ok(())
}

fn resolve_copy_destination(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path)
        .map_err(|error| format!("resolve final copy destination {}: {error}", path.display()))
}

fn copy_dir_all(
    src: &Path,
    dst: &Path,
    staging: &StagingJob,
    ops: &mut impl PlacementOps,
) -> Result<(), String> {
    let parent = dst
        .parent()
        .ok_or_else(|| format!("final copy destination has no parent: {}", dst.display()))?;
    let expected_parent = resolve_copy_destination(parent)?;
    ops.checkpoint(PlacementOperation::CopyDirectory, src, dst)?;
    staging.validate_replacement_candidate(dst)?;
    staging.validate_promotion_source(src)?;
    if resolve_copy_destination(parent)? != expected_parent {
        return Err(format!("final copy parent changed: {}", parent.display()));
    }
    create_copy_directory(src, dst)?;
    require_copy_parent(dst)?;
    let resolved_root = resolve_copy_destination(dst)?;
    if resolved_root.parent() != Some(expected_parent.as_path()) {
        return Err(format!("final copy destination changed: {}", dst.display()));
    }
    let destination = CopyDestination {
        root: dst,
        resolved_root,
    };
    copy_directory_members(src, dst, src, &destination, staging, ops)
}

fn create_copy_directory(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir(dst).map_err(|error| {
        format!(
            "create final copy directory {} for {}: {error}",
            dst.display(),
            src.display()
        )
    })
}

fn copy_directory_members(
    src: &Path,
    dst: &Path,
    source_root: &Path,
    destination: &CopyDestination<'_>,
    staging: &StagingJob,
    ops: &mut impl PlacementOps,
) -> Result<(), String> {
    for entry in fs::read_dir(src)
        .map_err(|error| format!("list placement source {}: {error}", src.display()))?
    {
        let entry = entry
            .map_err(|error| format!("read placement member under {}: {error}", src.display()))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let relative = from.strip_prefix(source_root).unwrap_or(&from);
        let metadata = fs::symlink_metadata(&from).map_err(|error| {
            format!(
                "inspect placement member {} under {}: {error}",
                relative.display(),
                source_root.display()
            )
        })?;
        if placement_reparse(&metadata) {
            return Err(format!(
                "refusing linked placement member {} under {}",
                relative.display(),
                source_root.display()
            ));
        }
        if metadata.is_dir() {
            ops.checkpoint(PlacementOperation::CopyDirectory, &from, &to)?;
            staging.validate_promotion_source(&from)?;
            destination.validate_parent(dst)?;
            create_copy_directory(&from, &to)?;
            copy_directory_members(&from, &to, source_root, destination, staging, ops)?;
        } else if metadata.is_file() {
            ops.checkpoint(PlacementOperation::CopyFile, &from, &to)?;
            staging.validate_promotion_source(src)?;
            destination.validate_parent(dst)?;
            copy_placement_file(&from, &to).map_err(|error| {
                format!(
                    "copy placement member {} from {} to {}: {error}",
                    relative.display(),
                    source_root.display(),
                    dst.display()
                )
            })?;
        } else {
            return Err(format!(
                "unsupported placement member {} under {}",
                relative.display(),
                source_root.display()
            ));
        }
    }
    Ok(())
}

fn copy_placement_file(source: &Path, destination: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if !metadata.is_file() || placement_reparse(&metadata) {
        return Err(io::Error::other(
            "refusing linked or non-file placement source",
        ));
    }
    let mut source = fs::File::open(source)?;
    let mut destination = fs::File::create_new(destination)?;
    io::copy(&mut source, &mut destination)?;
    destination.set_permissions(metadata.permissions())
}

fn placement_reparse(metadata: &fs::Metadata) -> bool {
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

#[cfg(test)]
#[path = "app_step2_update_extract_archive/backend_tests.rs"]
mod backend_tests;
#[cfg(test)]
#[path = "app_step2_update_extract_archive/placement_tests.rs"]
mod placement_tests;
#[cfg(test)]
#[path = "app_step2_update_extract_archive/staging_tests.rs"]
mod staging_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct ArchiveTestRoot(PathBuf);

    impl ArchiveTestRoot {
        fn new() -> Self {
            let root = Self(std::env::temp_dir().join(format!(
                "bio_extract_root_test_{}_{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst)
            )));
            fs::create_dir_all(&root.0).unwrap();
            root
        }

        fn folder(&self, name: &str) {
            let dir = self.0.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("readme.txt"), "x").unwrap();
        }

        fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for ArchiveTestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const QUESTPACK_TP2: &str = "setup-d0questpack.tp2";

    fn questpack_job(
        root: &ArchiveTestRoot,
        archive_path: &Path,
        remote_size: Option<u64>,
    ) -> Step2UpdateExtractJob {
        Step2UpdateExtractJob {
            resolved_repository: None,
            label: "d0questpack".to_string(),
            tp_file: "d0questpack/setup-d0questpack.tp2".to_string(),
            aliases: Vec::new(),
            tp2_rename: None,
            subdir_require: None,
            archive_path: archive_path.to_path_buf(),
            logical_archive_name: None,
            mods_root: root.0.join("mods"),
            backup_root: root.0.join("backup"),
            target_root: None,
            backup_version_tag: "questpack-v35-win".to_string(),
            installed_source_ref: Some("questpack-v35-win".to_string()),
            installed_source_id: Some("pocket-plane-group".to_string()),
            remote_file: Some(crate::app::app_step2_update_source_refs::RemoteFileFacts {
                size: remote_size,
                last_modified: Some("Thu, 10 Sep 2020 17:25:37 GMT".to_string()),
                etag: Some("\"qp\"".to_string()),
            }),
        }
    }

    #[test]
    fn installed_record_copies_the_remote_headers() {
        let root = ArchiveTestRoot::new();
        let archive_path = root.file("questpack-v35-win.zip", "ARCHIVE-BYTES");
        let on_disk = fs::metadata(&archive_path).unwrap().len();
        let job = questpack_job(&root, &archive_path, Some(on_disk));

        let record = installed_record(&job).archive.unwrap();

        assert_eq!(
            record.last_modified.as_deref(),
            Some("Thu, 10 Sep 2020 17:25:37 GMT")
        );
        assert_eq!(record.etag.as_deref(), Some("\"qp\""));
        assert_eq!(record.size, on_disk);
        assert_eq!(
            record.hash,
            crate::install_runtime::archive_store::hash_file(&archive_path).unwrap()
        );
    }

    #[test]
    fn installed_record_keeps_the_headers_off_an_archive_of_another_size() {
        let root = ArchiveTestRoot::new();
        let archive_path = root.file("questpack-v35-win.zip", "ARCHIVE-BYTES");
        let job = questpack_job(&root, &archive_path, Some(999));

        let record = installed_record(&job).archive.unwrap();

        assert_eq!(record.last_modified, None);
        assert_eq!(record.etag, None);
        assert_eq!(record.size, fs::metadata(&archive_path).unwrap().len());
    }

    #[test]
    fn root_level_tp2_follows_its_backup_directive_to_the_mod_folder() {
        let root = ArchiveTestRoot::new();
        root.folder("questpack");
        root.file(QUESTPACK_TP2, "BACKUP ~questpack/backup~\nAUTHOR ~x~\n");

        let found = find_extracted_mod_root(&root.0, "d0questpack.tp2", &[], None);

        assert_eq!(found, Ok(root.0.join("questpack")));
        assert!(root.0.join("questpack").join(QUESTPACK_TP2).is_file());
    }

    #[test]
    fn backup_directive_lookup_is_case_insensitive() {
        let root = ArchiveTestRoot::new();
        root.folder("QuestPack");
        root.file(QUESTPACK_TP2, "BACKUP ~questpack/backup~\nAUTHOR ~x~\n");

        let found = find_extracted_mod_root(&root.0, "d0questpack.tp2", &[], None).unwrap();

        assert_eq!(
            found.file_name().and_then(|name| name.to_str()),
            Some("QuestPack")
        );
    }

    #[test]
    fn backup_directive_naming_a_missing_folder_keeps_the_old_error() {
        let root = ArchiveTestRoot::new();
        root.folder("questpack");
        root.file(QUESTPACK_TP2, "BACKUP ~elsewhere/backup~\nAUTHOR ~x~\n");

        let found = find_extracted_mod_root(&root.0, "d0questpack.tp2", &[], None);

        assert_eq!(found, Err(MOD_FOLDER_NOT_FOUND.to_string()));
        assert!(MOD_FOLDER_NOT_FOUND.contains("Other TP2 or folder names"));
    }

    #[test]
    fn backup_folder_from_tp2_reads_quotes_and_backslashes() {
        let root = ArchiveTestRoot::new();
        let double_quoted = root.file("double.tp2", "  BACKUP \"questpack\\backup\"\n");
        let parent_escape = root.file("escape.tp2", "BACKUP ~..\\x~\n");
        let no_backup = root.file("none.tp2", "AUTHOR ~x~\nBEGIN ~y~\n");

        assert_eq!(
            backup_folder_from_tp2(&double_quoted),
            Some("questpack".to_string())
        );
        assert_eq!(backup_folder_from_tp2(&parent_escape), None);
        assert_eq!(backup_folder_from_tp2(&no_backup), None);
    }

    #[test]
    fn child_named_like_the_tp2_still_wins_over_the_directive() {
        let root = ArchiveTestRoot::new();
        root.folder("d0questpack");
        root.folder("questpack");
        root.file(QUESTPACK_TP2, "BACKUP ~questpack/backup~\nAUTHOR ~x~\n");

        let found = find_extracted_mod_root(&root.0, "d0questpack.tp2", &[], None);

        assert_eq!(found, Ok(root.0.join("d0questpack")));
    }
}

#[cfg(test)]
mod gitlab_gl5_tests {
    use super::*;
    use crate::app::app_step2_update_download::gitlab_gl5_tests::Root;

    #[test]
    fn gitlab_installed_identity_survives_missing_archive_facts_and_failed_extract_preserves_old_mod()
     {
        let root = Root::new();
        let outcome = crate::app::app_step2_update_check::alternative_outcome();
        let asset = crate::app::app_step2_update_check::version_asset(&outcome);
        let source = crate::app::mod_source_history::source();
        let job = super::super::plan::build_global_extract_job(
            &asset,
            &source,
            &root.0,
            &root.0.join("mods"),
            &root.0.join("backups"),
            None,
        );
        let record = installed_record(&job);
        assert!(record.archive.is_none());
        assert_eq!(record.resolved_repository, asset.resolved_repository);
        assert_eq!(record.source_id.as_deref(), Some("kept-id"));
        assert_eq!(record.source_ref.as_deref(), Some("v1.2"));
        fs::create_dir_all(job.mods_root.join("gl5mod")).unwrap();
        fs::write(job.mods_root.join("gl5mod/gl5mod.tp2"), b"old-mod").unwrap();
        fs::write(&job.archive_path, b"invalid-zip").unwrap();
        assert!(extract_one_archive_global(&job).is_err());
        assert_eq!(
            fs::read(job.mods_root.join("gl5mod/gl5mod.tp2")).unwrap(),
            b"old-mod"
        );
    }
}
