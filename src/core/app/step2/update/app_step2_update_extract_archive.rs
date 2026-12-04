// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::Local;
use walkdir::WalkDir;

use crate::app::mod_downloads;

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
    let temp_root = temp_extract_root(&job.tp_file);
    if temp_root.exists() {
        let _ = fs::remove_dir_all(&temp_root);
    }
    fs::create_dir_all(&temp_root).map_err(|err| err.to_string())?;

    let result = (|| {
        extract_archive(&job.archive_path, &temp_root)?;
        let extracted_root = find_extracted_mod_root(
            &temp_root,
            &job.tp_file,
            &job.aliases,
            job.subdir_require.as_deref(),
        )?;
        apply_tp2_rename(&extracted_root, job.tp2_rename.as_ref())?;
        let target_root = resolve_target_root(job, &extracted_root)?;
        replace_mod_root(
            job.target_root.as_deref(),
            &target_root,
            &extracted_root,
            &job.backup_root,
            &job.backup_version_tag,
        )?;
        if restore_configs {
            crate::app::modlist_config_files::restore_pending_mod_configs_for_mod(
                &job.tp_file,
                job.installed_source_id.as_deref().unwrap_or_default(),
                &job.aliases,
                &target_root,
            )?;
        }
        Ok((target_root, installed_record(job)))
    })();

    let _ = fs::remove_dir_all(&temp_root);
    result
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

fn extract_archive(archive_path: &Path, out_dir: &Path) -> Result<(), String> {
    if zip_extract::is_zip_archive(archive_path) {
        return zip_extract::extract_zip_archive(archive_path, out_dir);
    }
    if tar_gz_extract::is_tar_gz_archive(archive_path) {
        return tar_gz_extract::extract_tar_gz_archive(archive_path, out_dir);
    }
    if seven_zip_extract::is_seven_zip_archive(archive_path) {
        return seven_zip_extract::extract_seven_zip_archive(archive_path, out_dir);
    }
    if rar_extract::is_rar_archive(archive_path) {
        return rar_extract::extract_rar_archive(archive_path, out_dir);
    }
    Err("unsupported archive format (only .zip, .tar.gz, .7z, and .rar supported)".to_string())
}

fn temp_extract_root(tp_file: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "bio_step2_update_{}_{}_{}",
        std::process::id(),
        ts,
        mod_downloads::normalize_mod_download_tp2(tp_file)
    ))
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

fn replace_mod_root(
    existing_root: Option<&Path>,
    target_root: &Path,
    extracted_root: &Path,
    backup_root: &Path,
    backup_version_tag: &str,
) -> Result<(), String> {
    if let Some(existing_root) = existing_root
        && existing_root != target_root
    {
        backup_existing_mod_root(existing_root, backup_root, backup_version_tag)?;
    }
    if target_root.exists() {
        backup_existing_mod_root(target_root, backup_root, backup_version_tag)?;
    }
    move_dir_or_copy(extracted_root, target_root).map_err(|err| err.to_string())
}

fn backup_existing_mod_root(
    root: &Path,
    backup_root: &Path,
    backup_version_tag: &str,
) -> Result<(), String> {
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
    let backup = backup_root.join(format!("{name}__{version_or_ref}__{ts}"));
    fs::create_dir_all(backup_root).map_err(|err| err.to_string())?;
    fs::rename(root, &backup).map_err(|err| err.to_string())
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

fn move_dir_or_copy(src: &Path, dst: &Path) -> io::Result<()> {
    if matches!(fs::rename(src, dst), Ok(())) {
        Ok(())
    } else {
        copy_dir_all(src, dst)?;
        fs::remove_dir_all(src)
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&from, &to)?;
        } else if ty.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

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
