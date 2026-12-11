// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::fs;
use std::path::{Path, PathBuf};

use crate::app::app_step2_update_download;
use crate::app::app_step2_update_source_refs::{
    RefsTargets, RemoteFileFacts, installed_source_refs_path, mods_folder_refs_path,
};
use crate::app::game_authority::{self, GameSlot};
use crate::app::mod_downloads;
use crate::app::state::{DownloadOrigin, Step2UpdateAsset, WizardState};

#[derive(Debug, Clone)]
pub(crate) struct Step2UpdateExtractJob {
    pub(crate) label: String,
    pub(crate) tp_file: String,
    pub(crate) aliases: Vec<String>,
    pub(crate) tp2_rename: Option<mod_downloads::ModDownloadTp2Rename>,
    pub(crate) subdir_require: Option<String>,
    pub(crate) archive_path: PathBuf,
    pub(crate) logical_archive_name: Option<String>,
    pub(crate) mods_root: PathBuf,
    pub(crate) backup_root: PathBuf,
    pub(crate) target_root: Option<PathBuf>,
    pub(crate) backup_version_tag: String,
    pub(crate) installed_source_ref: Option<String>,
    pub(crate) installed_source_id: Option<String>,
    pub(crate) resolved_repository: Option<String>,
    pub(crate) remote_file: Option<RemoteFileFacts>,
}

#[derive(Debug, Clone)]
pub(crate) struct ExtractPlan {
    pub(crate) jobs: Vec<Step2UpdateExtractJob>,
    pub(crate) refs_targets: RefsTargets,
}

fn resolve_refs_targets(
    mods_folder: &str,
    install_ctx_installed_refs_path: Option<&Path>,
) -> RefsTargets {
    RefsTargets {
        list: install_ctx_installed_refs_path
            .map_or_else(installed_source_refs_path, Path::to_path_buf),
        folder: mods_folder_refs_path(mods_folder),
        folder_label: Some(mods_folder.to_string()),
    }
}

pub(crate) fn build_extract_jobs(
    state: &mut WizardState,
    archive_dir: &Path,
    install_ctx_installed_refs_path: Option<&Path>,
    scope: Option<&str>,
) -> ExtractPlan {
    let mods_folder = state.step1.mods_folder.trim().to_string();
    let mut plan = ExtractPlan {
        jobs: Vec::new(),
        refs_targets: resolve_refs_targets(&mods_folder, install_ctx_installed_refs_path),
    };
    let mods_root = PathBuf::from(&mods_folder);
    if mods_folder.is_empty() {
        state
            .step2
            .update_selected_extract_failed_sources
            .push("Mods Folder is empty".to_string());
        return plan;
    }
    let source_load = mod_downloads::load_mod_download_sources();
    if let Some(err) = source_load.error.as_ref() {
        state
            .step2
            .update_selected_extract_failed_sources
            .push(err.clone());
    }

    let tracked_workspace = state.step2.update_selected_download_origin
        == DownloadOrigin::Workspace
        && state.step2.tracks_archive_paths();
    for asset in &state.step2.update_selected_update_assets {
        if scope.is_some_and(|tp2| mod_downloads::normalize_mod_download_tp2(&asset.tp_file) != tp2)
        {
            continue;
        }
        let requires_resolved_archive = state.step2.requires_resolved_archive(asset);
        if state.step2.download_asset_failed(asset)
            || (tracked_workspace && !requires_resolved_archive)
        {
            continue;
        }
        let selected = state.step2.resolved_archive(asset);
        if selected.is_none() && requires_resolved_archive {
            continue;
        }
        let logical_archive_name = app_step2_update_download::archive_file_name(asset);
        let archive_path = selected.map_or_else(
            || archive_dir.join(&logical_archive_name),
            |archive| archive.path.clone(),
        );
        if archive_path.parent() != Some(archive_dir) || !archive_path.is_file() {
            continue;
        }
        let manual_verified = state.step2.manual_archive_verified(asset);
        let is_manual = manual_verified.is_some();
        let source = resolve_asset_source(&source_load, asset).or_else(|| {
            is_manual
                .then(|| resolve_selected_source(state, &source_load, &asset.tp_file))
                .flatten()
        });
        if source.is_none() && !is_manual {
            state
                .step2
                .update_selected_extract_failed_sources
                .push(format!(
                    "{}: downloaded source is no longer available",
                    asset.label
                ));
            continue;
        }
        let installed_source_id = if is_manual {
            source.as_ref().map(|source| source.source_id.clone())
        } else {
            Some(asset.source_id.clone())
        };
        let tp2_rename = source.as_ref().and_then(|source| source.tp2_rename.clone());
        let subdir_require = source
            .as_ref()
            .and_then(|source| source.subdir_require.clone());
        plan.jobs.push(Step2UpdateExtractJob {
            label: asset.label.clone(),
            tp_file: asset.tp_file.clone(),
            aliases: source.as_ref().map_or_else(
                Default::default,
                mod_downloads::ModDownloadSource::declared_tp2_names,
            ),
            tp2_rename,
            subdir_require,
            archive_path,
            logical_archive_name: selected.is_some().then_some(logical_archive_name),
            mods_root: mods_root.clone(),
            backup_root: PathBuf::from(state.step1.mods_backup_folder.trim()),
            target_root: current_mod_root(state, &asset.game_tab, &asset.tp_file),
            backup_version_tag: asset.tag.clone(),
            installed_source_ref: job_source_ref(asset, source.as_ref(), manual_verified),
            installed_source_id,
            resolved_repository: asset.resolved_repository.clone(),
            remote_file: state
                .step2
                .update_selected_remote_file_facts
                .get(&mod_downloads::normalize_mod_download_tp2(&asset.tp_file))
                .cloned(),
        });
    }
    plan
}

pub(crate) fn build_global_extract_job(
    asset: &Step2UpdateAsset,
    source: &mod_downloads::ModDownloadSource,
    archive_dir: &Path,
    mods_root: &Path,
    backup_root: &Path,
    remote_file: Option<RemoteFileFacts>,
) -> Step2UpdateExtractJob {
    Step2UpdateExtractJob {
        label: asset.label.clone(),
        tp_file: asset.tp_file.clone(),
        aliases: source.declared_tp2_names(),
        tp2_rename: source.tp2_rename.clone(),
        subdir_require: source.subdir_require.clone(),
        archive_path: archive_dir.join(app_step2_update_download::archive_file_name(asset)),
        logical_archive_name: None,
        mods_root: mods_root.to_path_buf(),
        backup_root: backup_root.to_path_buf(),
        target_root: None,
        backup_version_tag: asset.tag.clone(),
        installed_source_ref: extract_source_ref(asset, Some(source)),
        installed_source_id: Some(asset.source_id.clone()),
        resolved_repository: asset.resolved_repository.clone(),
        remote_file,
    }
}

fn resolve_asset_source(
    sources: &mod_downloads::ModDownloadsLoad,
    asset: &Step2UpdateAsset,
) -> Option<mod_downloads::ModDownloadSource> {
    let id = mod_downloads::normalize_source_id(&asset.source_id);
    sources
        .find_sources(&asset.tp_file)
        .into_iter()
        .find(|source| mod_downloads::normalize_source_id(&source.source_id) == id)
}

fn resolve_selected_source(
    state: &WizardState,
    sources: &mod_downloads::ModDownloadsLoad,
    tp_file: &str,
) -> Option<mod_downloads::ModDownloadSource> {
    let tp2_key = mod_downloads::normalize_mod_download_tp2(tp_file);
    sources.resolve_source(
        tp_file,
        state
            .step2
            .selected_source_ids
            .get(&tp2_key)
            .map(String::as_str),
    )
}

fn job_source_ref(
    asset: &Step2UpdateAsset,
    source: Option<&mod_downloads::ModDownloadSource>,
    manual_verified: Option<bool>,
) -> Option<String> {
    match manual_verified {
        Some(true) => Some(
            source
                .and_then(|source| shared_pin_for_asset(asset, source))
                .unwrap_or_default(),
        ),
        Some(false) => Some(String::new()),
        None => extract_source_ref(asset, source),
    }
}

fn shared_pin_for_asset(
    asset: &Step2UpdateAsset,
    source: &mod_downloads::ModDownloadSource,
) -> Option<String> {
    let segment = app_step2_update_download::safe_archive_segment;
    if !segment(&source.source_id).eq_ignore_ascii_case(&asset.source_id) {
        return None;
    }
    let named = [source.tag.as_deref(), source.release.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|pinned| !pinned.is_empty() && segment(pinned) == asset.tag)
        .map(str::to_string);
    named.or_else(|| {
        let commit = source.commit.as_deref()?.trim();
        let short = commit.chars().take(7).collect::<String>();
        let snapshot = segment(&format!("commit-{short}")) == asset.tag;
        let branch_head = commit.len() >= 40 && asset.tag.ends_with(&format!("-{commit}"));
        (!commit.is_empty() && (snapshot || branch_head)).then(|| format!("commit@{commit}"))
    })
}

fn extract_source_ref(
    asset: &Step2UpdateAsset,
    source: Option<&mod_downloads::ModDownloadSource>,
) -> Option<String> {
    asset.installed_source_ref.clone().or_else(|| {
        if source.is_some_and(|source| source.repository().is_some()) {
            return Some(asset.tag.clone());
        }
        if source.is_some_and(|source| {
            mod_downloads::is_direct_archive_url(&source.url)
                && !mod_downloads::source_is_page_archive_url(&source.url)
        }) {
            return Some(asset.tag.clone());
        }
        if source
            .and_then(|source| source.asset.as_ref())
            .is_some_and(|value| !value.trim().is_empty())
        {
            return Some(asset.tag.clone());
        }
        let asset_name = asset.asset_name.trim().to_ascii_lowercase();
        if asset_name.ends_with("-source.zip")
            || asset_name.ends_with("-source.tar.gz")
            || asset_name.ends_with("-source.tgz")
        {
            Some(asset.tag.clone())
        } else {
            None
        }
    })
}

fn current_mod_root(state: &WizardState, game_tab: &str, tp_file: &str) -> Option<PathBuf> {
    let mods = if game_authority::slot_for_tab(game_tab) == GameSlot::First {
        &state.step2.bgee_mods
    } else {
        &state.step2.bg2ee_mods
    };
    let mod_state = mods.iter().find(|mod_state| mod_state.tp_file == tp_file)?;
    let tp2_path = Path::new(mod_state.tp2_path.trim());
    let tp2_parent = tp2_path.parent()?;
    let mods_root = Path::new(state.step1.mods_folder.trim());
    Some(outer_wrapper_root(mods_root, tp2_parent))
}

fn outer_wrapper_root(mods_root: &Path, tp2_parent: &Path) -> PathBuf {
    let mut current = tp2_parent.to_path_buf();
    while let Some(parent) = current.parent() {
        if parent == mods_root || !is_single_child_wrapper(parent, &current) {
            break;
        }
        current = parent.to_path_buf();
    }
    current
}

fn is_single_child_wrapper(parent: &Path, child: &Path) -> bool {
    let Ok(entries) = fs::read_dir(parent) else {
        return false;
    };
    let mut dir_count = 0usize;
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let Ok(file_type) = entry.file_type() else {
            return false;
        };
        if file_type.is_dir() {
            dir_count += 1;
            if dir_count > 1 || entry.path() != child {
                return false;
            }
        }
    }
    dir_count == 1
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::app::mod_downloads::AMBIENT_TEST_LOCK;

    struct TestRoot(PathBuf);

    impl TestRoot {
        fn new(label: &str) -> Self {
            Self::try_new_with(label, |_| Ok(())).unwrap()
        }

        fn try_new_with(
            label: &str,
            setup: impl FnOnce(&Self) -> std::io::Result<()>,
        ) -> std::io::Result<Self> {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = Self(std::env::temp_dir().join(format!(
                "bio_extract_plan_{}_{}_{label}",
                std::process::id(),
                id
            )));
            fs::create_dir_all(&root.0)?;
            crate::platform_defaults::set_config_dir_override(Some(root.0.clone()));
            setup(&root)?;
            Ok(root)
        }

        fn write_sources(&self, tp2s: &[&str]) {
            let text = tp2s
                .iter()
                .map(|tp2| {
                    format!(
                        "[[mods]]\nname = \"{tp2}\"\ntp2 = \"{tp2}\"\n[[mods.sources]]\nid = \"primary\"\ntype = \"url\"\nurl = \"https://example.test/asset.zip\"\n"
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let path = mod_downloads::mod_downloads_user_path();
            assert!(path.starts_with(&self.0));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("format = 2\n{text}")).unwrap();
        }

        fn archive_dir(&self) -> PathBuf {
            let dir = self.0.join("archives");
            fs::create_dir_all(&dir).unwrap();
            dir
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            crate::platform_defaults::clear_config_dir_override_if(&self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn asset(tp_file: &str, label: &str, tag: &str) -> Step2UpdateAsset {
        Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: tp_file.to_string(),
            label: label.to_string(),
            source_id: "primary".to_string(),
            tag: tag.to_string(),
            asset_name: "asset.zip".to_string(),
            asset_url: "https://example.test/asset.zip".to_string(),
            installed_source_ref: None,
        }
    }

    #[test]
    fn extract_plan_fixture_cleans_owned_output_after_normal_error_and_unwind() {
        use std::cell::RefCell;

        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let normal = TestRoot::new("fixture_normal");
        let normal_path = normal.0.clone();
        fs::write(normal.0.join("partial"), b"normal").unwrap();
        drop(normal);
        assert!(!normal_path.exists());
        assert!(!mod_downloads::mod_downloads_user_path().starts_with(&normal_path));

        let error_path = RefCell::new(None);
        let result = TestRoot::try_new_with("fixture_error", |root| {
            *error_path.borrow_mut() = Some(root.0.clone());
            fs::write(root.0.join("partial"), b"error")?;
            Err(std::io::Error::other("controlled setup error"))
        });
        assert!(result.is_err());
        let error_path = error_path.into_inner().unwrap();
        assert!(!error_path.exists());
        assert!(!mod_downloads::mod_downloads_user_path().starts_with(&error_path));

        let unwind_path = RefCell::new(None);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _root = TestRoot::try_new_with("fixture_unwind", |root| {
                *unwind_path.borrow_mut() = Some(root.0.clone());
                fs::write(root.0.join("partial"), b"unwind")?;
                panic!("controlled setup unwind")
            });
        }));
        assert!(result.is_err());
        let unwind_path = unwind_path.into_inner().unwrap();
        assert!(!unwind_path.exists());
        assert!(!mod_downloads::mod_downloads_user_path().starts_with(&unwind_path));
    }

    #[test]
    fn extract_uses_the_resolved_archive_and_never_falls_back_to_old_bytes() {
        use crate::install_runtime::archive_skip_async::{
            ArchiveSkipEvent, AsyncSkipInput, start_async_archive_skip,
        };
        use crate::install_runtime::archive_store::hash_file;
        use crate::registry::share_export::ArchiveMeta;

        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = TestRoot::new("resolved_install_extract");
        root.write_sources(&["alpha"]);
        let archive_dir = root.archive_dir();
        let asset = asset("alpha.tp2", "Alpha", "1.0");
        let name = app_step2_update_download::archive_file_name(&asset);
        let logical = archive_dir.join(&name);
        let path = archive_dir.join("renamed-archive.bin");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        zip.start_file("alpha/alpha.tp2", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"BACKUP ~alpha/backup~\nVERSION ~1.0~\n")
            .unwrap();
        zip.finish().unwrap();
        let rx = start_async_archive_skip(
            AsyncSkipInput {
                archive_dir: archive_dir.clone(),
                assets: vec![asset.clone()],
            },
            vec![ArchiveMeta {
                name: name.clone(),
                size: fs::metadata(&path).unwrap().len(),
                hash: hash_file(&path).unwrap(),
            }],
        );
        let resolved = loop {
            if let ArchiveSkipEvent::Finished { resolved, .. } =
                rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap()
            {
                break resolved;
            }
        };
        assert_eq!(resolved.len(), 1);
        let (_, cached_asset, cached) = resolved.into_iter().next().unwrap();
        assert_eq!(cached.path, path);
        let refs_path = root.0.join("refs.json");
        let mut state = WizardState::default();
        state.step1.mods_folder = root.0.join("mods").to_string_lossy().into_owned();
        state.step2.update_selected_download_origin = DownloadOrigin::InstallPipeline;
        state.step2.update_selected_update_assets = vec![asset.clone()];
        state.step2.set_download_assets(
            std::slice::from_ref(&asset),
            &std::collections::HashSet::new(),
        );
        state
            .step2
            .record_resolved_archive(&cached_asset, cached.clone());

        let plan = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None);
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(plan.jobs[0].archive_path, path);
        state.step2.update_selected_download_origin = DownloadOrigin::Workspace;
        let plan = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None);
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(plan.jobs[0].archive_path, path);
        let (installed, record) =
            crate::app::app_step2_update_extract::archive::extract_one_archive_global(
                &plan.jobs[0],
            )
            .unwrap();
        assert!(installed.join("alpha.tp2").exists());
        let archive = record.archive.unwrap();
        assert_eq!(archive.name, name);
        assert_eq!(archive.hash, cached.hash);
        assert_eq!(archive.size, fs::metadata(&path).unwrap().len());
        assert!(!logical.exists());

        fs::write(&logical, b"old archive").unwrap();
        fs::remove_file(path).unwrap();
        let plan = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None);
        assert!(plan.jobs.is_empty());
        state.step2.record_download_asset_outcome(&asset, false);
        let plan = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None);
        assert!(plan.jobs.is_empty());
        assert_eq!(fs::read(&logical).unwrap(), b"old archive");

        let mut legacy = WizardState::default();
        legacy
            .step1
            .mods_folder
            .clone_from(&state.step1.mods_folder);
        legacy.step2.update_selected_update_assets = vec![asset];
        let plan = build_extract_jobs(&mut legacy, &archive_dir, Some(&refs_path), None);
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(plan.jobs[0].archive_path, logical);
    }

    #[test]
    fn scoped_extract_plan_only_holds_the_scoped_assets() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = TestRoot::new("scoped_extract_plan");
        root.write_sources(&["alpha", "beta"]);
        let archive_dir = root.archive_dir();

        let mut state = WizardState::default();
        state.step1.mods_folder = archive_dir.to_string_lossy().to_string();
        let asset_a = asset("alpha.tp2", "Alpha", "1.0");
        let asset_b = asset("beta.tp2", "Beta", "1.0");
        fs::write(
            archive_dir.join(app_step2_update_download::archive_file_name(&asset_a)),
            b"x",
        )
        .unwrap();
        fs::write(
            archive_dir.join(app_step2_update_download::archive_file_name(&asset_b)),
            b"x",
        )
        .unwrap();
        state.step2.update_selected_update_assets = vec![asset_a, asset_b];

        let refs_path = archive_dir.join("refs.json");
        let jobs =
            build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), Some("alpha")).jobs;

        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].tp_file, "alpha.tp2");
    }

    #[test]
    fn tracked_workspace_extract_skips_unattempted_archives() {
        use crate::install_runtime::archive_store::{ResolvedArchive, hash_file};
        use std::collections::HashSet;

        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = TestRoot::new("tracked_workspace_skip");
        root.write_sources(&["alpha", "beta", "gamma"]);
        let archive_dir = root.archive_dir();
        let assets = [
            asset("alpha.tp2", "Alpha", "1.0"),
            asset("beta.tp2", "Beta", "1.0"),
            asset("gamma.tp2", "Gamma", "1.0"),
        ];
        let mut state = WizardState::default();
        state.step1.mods_folder = root.0.join("mods").to_string_lossy().into_owned();
        state.step2.update_selected_download_origin = DownloadOrigin::Workspace;
        state.step2.update_selected_update_assets = assets.to_vec();

        let cached_path = archive_dir.join("cached-beta.zip");
        fs::write(&cached_path, b"cached beta").unwrap();
        state.step2.record_resolved_archive(
            &assets[1],
            ResolvedArchive {
                hash: hash_file(&cached_path).unwrap(),
                path: cached_path.clone(),
            },
        );
        let legacy = archive_dir.join(app_step2_update_download::archive_file_name(&assets[2]));
        fs::write(&legacy, b"old gamma").unwrap();
        state
            .step2
            .set_download_assets(&assets, &HashSet::from([1, 2]));

        let downloaded_path = archive_dir.join("downloaded-alpha.zip");
        fs::write(&downloaded_path, b"downloaded alpha").unwrap();
        state.step2.record_resolved_archive(
            &assets[0],
            ResolvedArchive {
                hash: hash_file(&downloaded_path).unwrap(),
                path: downloaded_path.clone(),
            },
        );

        let refs_path = root.0.join("refs.json");
        let plan = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None);
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(plan.jobs[0].archive_path, downloaded_path);
        assert_eq!(
            state.step2.resolved_archive(&assets[1]).unwrap().path,
            cached_path
        );
        assert_eq!(fs::read(&legacy).unwrap(), b"old gamma");
    }

    #[test]
    fn build_extract_jobs_resolves_both_refs_targets() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = TestRoot::new("folder_refs_path");
        root.write_sources(&["alpha"]);
        let archive_dir = root.archive_dir();

        let mut state = WizardState::default();
        state.step1.mods_folder = root.0.join("mods").to_string_lossy().into_owned();
        let alpha = asset("alpha.tp2", "Alpha", "1.0");
        fs::write(
            archive_dir.join(app_step2_update_download::archive_file_name(&alpha)),
            b"x",
        )
        .unwrap();
        state.step2.update_selected_update_assets = vec![alpha];
        let refs_path = root.0.join("refs.toml");

        let mods = state.step1.mods_folder.clone();
        let plan = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None);
        let expected = mods_folder_refs_path(&mods);
        assert!(
            expected
                .as_ref()
                .is_some_and(|path| path.starts_with(&root.0)),
            "{expected:?}"
        );
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(
            plan.refs_targets,
            RefsTargets {
                list: refs_path.clone(),
                folder: expected,
                folder_label: Some(mods.clone()),
            }
        );

        state.step1.mods_folder = format!("  {mods}  ");
        let padded = build_extract_jobs(&mut state, &archive_dir, None, None);
        assert_eq!(padded.refs_targets.list, installed_source_refs_path());
        assert_eq!(padded.refs_targets.folder, plan.refs_targets.folder);
        assert_eq!(padded.refs_targets.folder_label, Some(mods));

        state.step1.mods_folder = "   ".to_string();
        let blank = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None);
        assert_eq!(blank.jobs.len(), 0);
        assert_eq!(blank.refs_targets.list, refs_path);
        assert_eq!(blank.refs_targets.folder, None);
    }

    #[test]
    fn extract_job_carries_the_remembered_facts_for_its_asset() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = TestRoot::new("remembered_facts");
        root.write_sources(&["alpha", "d0questpack"]);
        let archive_dir = root.archive_dir();

        let mut state = WizardState::default();
        state.step1.mods_folder = root.0.join("mods").to_string_lossy().into_owned();
        let questpack = asset(
            "d0questpack/setup-d0questpack.tp2",
            "d0questpack",
            "questpack-v35-win",
        );
        let alpha = asset("alpha.tp2", "Alpha", "1.0");
        for on_disk in [&questpack, &alpha] {
            fs::write(
                archive_dir.join(app_step2_update_download::archive_file_name(on_disk)),
                b"x",
            )
            .unwrap();
        }
        let facts = RemoteFileFacts {
            size: Some(21_707_615),
            last_modified: Some("Thu, 10 Sep 2020 17:25:37 GMT".to_string()),
            etag: None,
        };
        state
            .step2
            .update_selected_remote_file_facts
            .insert("d0questpack".to_string(), facts.clone());
        state.step2.update_selected_update_assets = vec![questpack, alpha];
        let refs_path = root.0.join("refs.toml");

        let jobs = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None).jobs;

        assert_eq!(jobs.len(), 2);
        let remembered = jobs.iter().find(|job| job.label == "d0questpack").unwrap();
        assert_eq!(remembered.remote_file, Some(facts));
        let unremembered = jobs.iter().find(|job| job.label == "Alpha").unwrap();
        assert_eq!(unremembered.remote_file, None);
    }

    #[test]
    fn job_requested_under_an_alias_accepts_the_block_tp2_too() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = TestRoot::new("alias_job");
        let archive_dir = root.archive_dir();
        let user_dir = root.0.join(crate::platform_defaults::CONFIG_USER_FOLDER);
        fs::create_dir_all(&user_dir).unwrap();
        fs::write(
            user_dir.join("mod_downloads_user.toml"),
            "[[mods]]\nname = \"Folder Named\"\ntp2 = \"filename\"\naliases = [\"foldername\"]\n\n  [[mods.sources]]\n  id = \"primary\"\n  type = \"url\"\n  url = \"https://example.test/foldername.zip\"\n",
        )
        .unwrap();

        let mut state = WizardState::default();
        state.step1.mods_folder = root.0.join("mods").to_string_lossy().into_owned();
        let by_alias = asset("foldername/setup-foldername.tp2", "FOLDERNAME", "1.0");
        fs::write(
            archive_dir.join(app_step2_update_download::archive_file_name(&by_alias)),
            b"x",
        )
        .unwrap();
        state.step2.update_selected_update_assets = vec![by_alias];

        let jobs = build_extract_jobs(&mut state, &archive_dir, None, None).jobs;

        assert_eq!(jobs.len(), 1);
        assert_eq!(
            jobs[0].aliases,
            vec!["filename".to_string(), "foldername".to_string()]
        );
    }

    fn named_asset(asset_name: &str, tag: &str) -> Step2UpdateAsset {
        Step2UpdateAsset {
            asset_name: asset_name.to_string(),
            ..asset("mod.tp2", "Mod", tag)
        }
    }

    fn github_source() -> mod_downloads::ModDownloadSource {
        mod_downloads::ModDownloadSource {
            github: Some("owner/repo".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn github_release_asset_records_its_tag_as_the_installed_ref() {
        let asset = named_asset("mod-win.zip", "v19");
        assert_eq!(
            extract_source_ref(&asset, Some(&github_source())).as_deref(),
            Some("v19")
        );
    }

    #[test]
    fn page_archive_asset_keeps_the_old_recording_rule() {
        let page_source = mod_downloads::ModDownloadSource {
            url: "https://downloads.weaselmods.net/download/mod.zip".to_string(),
            ..Default::default()
        };
        assert_eq!(
            extract_source_ref(&named_asset("mod.zip", "1.2"), Some(&page_source)),
            None
        );
        assert_eq!(
            extract_source_ref(&named_asset("mod-source.zip", "1.2"), Some(&page_source))
                .as_deref(),
            Some("1.2")
        );
    }

    #[test]
    fn direct_archive_asset_records_its_stem_as_the_installed_ref() {
        let source = mod_downloads::ModDownloadSource {
            url: "https://pocketplane.net/mods/questpack-v35-win.zip".to_string(),
            ..Default::default()
        };
        let asset = named_asset("questpack-v35-win.zip", "questpack-v35-win");
        assert_eq!(
            extract_source_ref(&asset, Some(&source)).as_deref(),
            Some("questpack-v35-win")
        );
    }

    fn manual_asset(tp_file: &str, label: &str) -> Step2UpdateAsset {
        Step2UpdateAsset {
            source_id: "manual".to_string(),
            asset_name: format!("{tp_file}-manual.zip"),
            asset_url: String::new(),
            ..asset(tp_file, label, "manual")
        }
    }

    fn manual_plan_state(root: &TestRoot, asset: &Step2UpdateAsset) -> (WizardState, PathBuf) {
        let archive_dir = root.archive_dir();
        fs::write(
            archive_dir.join(app_step2_update_download::archive_file_name(asset)),
            b"x",
        )
        .unwrap();
        let mut state = WizardState::default();
        state.step1.mods_folder = root.0.join("mods").to_string_lossy().into_owned();
        state.step2.update_selected_update_assets = vec![asset.clone()];
        (state, archive_dir)
    }

    #[test]
    fn manual_archive_without_matching_source_still_extracts() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = TestRoot::new("manual_no_source");
        root.write_sources(&["other"]);
        let manual = manual_asset("alpha.tp2", "Alpha");
        let (mut state, archive_dir) = manual_plan_state(&root, &manual);
        state.step2.record_manual_archive(&manual, false);
        assert!(state.step2.is_manual_archive(&manual));

        let refs_path = root.0.join("refs.toml");
        let jobs = build_extract_jobs(&mut state, &archive_dir, Some(&refs_path), None).jobs;

        assert_eq!(jobs.len(), 1);
        assert_eq!(
            state.step2.update_selected_extract_failed_sources,
            [] as [String; 0]
        );
        assert_eq!(jobs[0].installed_source_id, None);
        assert_eq!(jobs[0].aliases, [] as [String; 0]);
        assert!(jobs[0].tp2_rename.is_none());

        state.step2.clear_manual_archives();
        assert!(!state.step2.is_manual_archive(&manual));
    }

    fn selected_source_manual_jobs(name: &str, verified: bool) -> Vec<Step2UpdateExtractJob> {
        let root = TestRoot::new(name);
        let user_dir = root.0.join(crate::platform_defaults::CONFIG_USER_FOLDER);
        fs::create_dir_all(&user_dir).unwrap();
        fs::write(
            user_dir.join("mod_downloads_user.toml"),
            "[[mods]]\nname = \"Folder Named\"\ntp2 = \"filename\"\naliases = [\"foldername\"]\n\n  [[mods.sources]]\n  id = \"primary\"\n  type = \"url\"\n  url = \"https://example.test/foldername.zip\"\n\n  [[mods.sources]]\n  id = \"chosen\"\n  type = \"url\"\n  url = \"https://example.test/chosen.zip\"\n",
        )
        .unwrap();
        let manual = manual_asset("foldername/setup-foldername.tp2", "FOLDERNAME");
        let (mut state, archive_dir) = manual_plan_state(&root, &manual);
        state
            .step2
            .selected_source_ids
            .insert("foldername".to_string(), "chosen".to_string());
        state.step2.record_manual_archive(&manual, verified);

        let jobs = build_extract_jobs(&mut state, &archive_dir, None, None).jobs;

        assert_eq!(
            state.step2.update_selected_extract_failed_sources,
            [] as [String; 0]
        );
        jobs
    }

    #[test]
    fn manual_archive_uses_selected_source_hints_when_present() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let jobs = selected_source_manual_jobs("manual_selected_source", false);

        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].installed_source_id.as_deref(), Some("chosen"));
        assert_eq!(
            jobs[0].aliases,
            vec!["filename".to_string(), "foldername".to_string()]
        );
    }

    #[test]
    fn unverified_manual_archive_clears_the_installed_ref() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let jobs = selected_source_manual_jobs("manual_unverified_ref", false);

        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].installed_source_ref.as_deref(), Some(""));
    }

    #[test]
    fn verified_manual_archive_without_a_shared_pin_clears_the_installed_ref() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let jobs = selected_source_manual_jobs("manual_verified_ref", true);

        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].installed_source_ref.as_deref(), Some(""));
    }

    #[test]
    fn verified_manual_archive_records_only_the_version_the_shared_list_pins() {
        let pinned = |tag: Option<&str>, release: Option<&str>, commit: Option<&str>| {
            mod_downloads::ModDownloadSource {
                source_id: "primary".to_string(),
                github: Some("owner/repo".to_string()),
                tag: tag.map(str::to_string),
                release: release.map(str::to_string),
                commit: commit.map(str::to_string),
                ..Default::default()
            }
        };
        let sha = "a".repeat(40);
        let branch_tag = format!("main-{sha}");
        let cases = [
            ("v1.2", pinned(Some("v1.2"), None, None), "v1.2".to_string()),
            (
                "v1-Case",
                pinned(None, Some("v1/Case"), None),
                "v1/Case".to_string(),
            ),
            (
                "commit-aaaaaaa",
                pinned(None, None, Some(&sha)),
                format!("commit@{sha}"),
            ),
            (
                branch_tag.as_str(),
                pinned(None, None, Some(&sha)),
                format!("commit@{sha}"),
            ),
            (
                "main-aaaaaaa",
                pinned(None, None, Some("aaaaaaa")),
                String::new(),
            ),
            ("v1.2", pinned(Some("v1.3"), None, None), String::new()),
            ("v1.2", pinned(None, None, None), String::new()),
            (
                "v1.2",
                mod_downloads::ModDownloadSource {
                    source_id: "other".to_string(),
                    ..pinned(Some("v1.2"), None, None)
                },
                String::new(),
            ),
            (
                "v1.2",
                mod_downloads::ModDownloadSource {
                    source_id: "Primary".to_string(),
                    ..pinned(Some("v1.2"), None, None)
                },
                "v1.2".to_string(),
            ),
        ];
        for (tag, source, expected) in cases {
            let asset = asset("mod.tp2", "Mod", tag);
            assert_eq!(
                job_source_ref(&asset, Some(&source), Some(true)),
                Some(expected),
                "{tag} against {source:?}"
            );
        }
        assert_eq!(
            job_source_ref(&asset("mod.tp2", "Mod", "v1.2"), None, Some(true)),
            Some(String::new())
        );
    }

    #[test]
    fn automatic_asset_without_source_still_fails() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = TestRoot::new("automatic_no_source");
        root.write_sources(&["other"]);
        let automatic = manual_asset("alpha.tp2", "Alpha");
        let (mut state, archive_dir) = manual_plan_state(&root, &automatic);

        let jobs = build_extract_jobs(&mut state, &archive_dir, None, None).jobs;

        assert!(jobs.is_empty());
        assert_eq!(
            state.step2.update_selected_extract_failed_sources,
            ["Alpha: downloaded source is no longer available".to_string()]
        );
    }

    #[test]
    fn preset_installed_ref_wins() {
        let preset = "commit@7649ced6cd25865874d787ec1a9abbc67b068729";
        let asset = Step2UpdateAsset {
            installed_source_ref: Some(preset.to_string()),
            ..named_asset("mod-win.zip", "v19")
        };
        assert_eq!(
            extract_source_ref(&asset, Some(&github_source())).as_deref(),
            Some(preset)
        );
    }
}

#[cfg(test)]
mod gitlab_gl5_tests {
    use super::*;
    use crate::app::app_step2_update_download::gitlab_gl5_tests::Root;
    use std::io::Write;

    struct ConfigRoot {
        root: Root,
        active: Option<PathBuf>,
    }

    impl ConfigRoot {
        fn new() -> Self {
            let guard = Self {
                root: Root::new(),
                active: mod_downloads::active_modlist_dir(),
            };
            crate::platform_defaults::set_config_dir_override(Some(guard.root.0.clone()));
            mod_downloads::set_active_modlist_dir(None);
            guard
        }
    }

    impl Drop for ConfigRoot {
        fn drop(&mut self) {
            crate::platform_defaults::clear_config_dir_override_if(&self.root.0);
            mod_downloads::set_active_modlist_dir(self.active.take());
        }
    }

    fn write_gitlab_test_source(root: &Path, source: &mod_downloads::ModDownloadSource) {
        let text = format!(
            "format = 2\n[[mods]]\nname = \"Chosen name\"\ntp2 = \"gl5mod\"\n{}\n[[mods.sources]]\nid = \"other-source\"\ntype = \"github\"\nrepo = \"Other/Source\"\n",
            mod_downloads::complete_source_block(source)
        );
        let user_path = mod_downloads::mod_downloads_user_path();
        let user_parent = user_path.parent().unwrap();
        assert!(user_parent.starts_with(root));
        fs::create_dir_all(user_parent).unwrap();
        assert!(
            user_parent
                .canonicalize()
                .unwrap()
                .starts_with(root.canonicalize().unwrap())
        );
        fs::write(user_path, text).unwrap();
    }

    fn apply_download_outcomes(state: &mut WizardState, outcomes: &[(usize, bool, Option<&str>)]) {
        use app_step2_update_download::{
            DownloadPoll, Step2UpdateDownloadEvent, Step2UpdateDownloadResult,
            poll_step2_update_download,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        for &(index, ok, error) in outcomes {
            tx.send(Step2UpdateDownloadEvent::AssetDone {
                index,
                ok,
                final_bytes: 10,
                total: Some(10),
                error: error.map(str::to_string),
                archive: None,
            })
            .unwrap();
        }
        tx.send(Step2UpdateDownloadEvent::Finished(
            Step2UpdateDownloadResult::default(),
        ))
        .unwrap();
        assert_eq!(
            poll_step2_update_download(state, &mut Some(rx)),
            DownloadPoll::Finished
        );
    }

    fn write_asset_archive(archives: &Path, asset: &Step2UpdateAsset) -> PathBuf {
        let path = archives.join(app_step2_update_download::archive_file_name(asset));
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        zip.start_file(
            format!("{0}/{0}.tp2", asset.tp_file),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"BACKUP ~backup~\nVERSION ~v1.2~\n").unwrap();
        zip.finish().unwrap();
        path
    }

    fn write_mixed_test_sources(root: &Path) {
        let source = crate::app::mod_source_history::source();
        write_gitlab_test_source(root, &source);
        let failed_source = mod_downloads::ModDownloadSource {
            tp2: "gl5failed".to_string(),
            source_id: "failed-id".to_string(),
            gitlab: Some("Failed/Mod".to_string()),
            url: "https://gitlab.com/Failed/Mod".to_string(),
            exact_gitlab: Vec::new(),
            ..source
        };
        let user_path = mod_downloads::mod_downloads_user_path();
        let text = fs::read_to_string(&user_path).unwrap();
        fs::write(
            user_path,
            format!(
                "{text}\n[[mods]]\ntp2 = \"gl5failed\"\n{}\n",
                mod_downloads::complete_source_block(&failed_source)
            ),
        )
        .unwrap();
    }

    fn failed_gitlab_asset(label: &str) -> Step2UpdateAsset {
        Step2UpdateAsset {
            game_tab: "BG2EE".to_string(),
            tp_file: "gl5failed".to_string(),
            label: label.to_string(),
            source_id: "failed-id".to_string(),
            tag: "v9".to_string(),
            asset_name: "failed.zip".to_string(),
            asset_url: "https://example.invalid/failed.zip".to_string(),
            installed_source_ref: Some("v9".to_string()),
            resolved_repository: Some("https://gitlab.com/Failed/Mod".to_string()),
        }
    }

    fn mixed_success_extracts_only_its_exact_asset(failed_label: &str, error: Option<&str>) {
        use crate::app::app_step2_update_extract::archive;
        use crate::app::app_step2_update_source_refs::{
            InstalledRefLookup, load_refs_file_at, save_installed_records,
        };
        let _lock = mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = ConfigRoot::new();
        write_mixed_test_sources(&root.root.0);
        let mut good = crate::app::app_step2_update_check::version_asset(
            &crate::app::app_step2_update_check::alternative_outcome(),
        );
        good.label = "Shared".to_string();
        let failed = failed_gitlab_asset(failed_label);
        let archives = root.root.0.join("archives");
        fs::create_dir(&archives).unwrap();
        write_asset_archive(&archives, &good);
        let failed_path = write_asset_archive(&archives, &failed);
        let old_archive = fs::read(&failed_path).unwrap();
        let mut state = WizardState::default();
        let mods = root.root.0.join("mods");
        state.step1.mods_folder = mods.to_string_lossy().into_owned();
        state.step1.mods_archive_folder = archives.to_string_lossy().into_owned();
        state.step1.mods_backup_folder = root.root.0.join("backups").to_string_lossy().into_owned();
        state.step2.update_selected_update_assets = vec![failed, good];
        apply_download_outcomes(&mut state, &[(0, false, error), (1, true, None)]);
        let list = root.root.0.join("installed.toml");
        let plan = build_extract_jobs(&mut state, &archives, Some(&list), None);
        assert_eq!(
            plan.jobs.len(),
            1,
            "{:?}",
            state.step2.update_selected_extract_failed_sources
        );
        let job = &plan.jobs[0];
        assert_eq!(job.tp_file, "gl5mod");
        assert_eq!(job.installed_source_id.as_deref(), Some("kept-id"));
        assert_eq!(job.installed_source_ref.as_deref(), Some("v1.2"));
        assert_eq!(
            job.resolved_repository.as_deref(),
            Some("https://gitlab.com/Other/Sub/Mod")
        );
        let (installed, record) = archive::extract_one_archive_global(job).unwrap();
        assert!(installed.join("gl5mod.tp2").exists());
        save_installed_records(&[record], &plan.refs_targets).unwrap();
        let lookup = InstalledRefLookup::from_files(None, load_refs_file_at(&list));
        assert_eq!(
            lookup.source_context("gl5mod"),
            Some((
                "kept-id".to_string(),
                "v1.2".to_string(),
                Some("https://gitlab.com/Other/Sub/Mod".to_string())
            ))
        );
        assert_eq!(lookup.source_context("gl5failed"), None);
        assert!(!mods.join("gl5failed").exists());
        assert_eq!(fs::read(failed_path).unwrap(), old_archive);
        assert_eq!(
            state.step2.update_selected_download_failed_sources,
            [format!(
                "{failed_label}: {}",
                error.unwrap_or("unknown error")
            )]
        );
    }

    #[test]
    fn gitlab_mixed_success_equal_labels_extract_only_successful_asset() {
        mixed_success_extracts_only_its_exact_asset("Shared", Some("transfer failed"));
    }

    #[test]
    fn gitlab_mixed_success_colon_prefix_labels_extract_only_successful_asset() {
        mixed_success_extracts_only_its_exact_asset("Shared: extra", None);
    }

    #[test]
    fn gitlab_actual_changed_selection_extracts_and_saves_exact_resolved_identity_in_both_jobs() {
        use crate::app::app_step2_update_extract::archive;
        use crate::app::app_step2_update_source_refs::{
            InstalledRefLookup, load_refs_file_at, save_installed_records,
        };
        let _lock = mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = ConfigRoot::new();
        let source = crate::app::mod_source_history::source();
        write_gitlab_test_source(&root.root.0, &source);
        let outcome = crate::app::app_step2_update_check::alternative_outcome();
        let asset = crate::app::app_step2_update_check::version_asset(&outcome);
        let archives = root.root.0.join("archives");
        fs::create_dir(&archives).unwrap();
        let archive_path = archives.join(app_step2_update_download::archive_file_name(&asset));
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive_path).unwrap());
        zip.start_file(
            "gl5mod/gl5mod.tp2",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"BACKUP ~backup~\nVERSION ~v1.2~\n").unwrap();
        zip.finish().unwrap();
        let mut state = WizardState::default();
        state.step1.mods_folder = root
            .root
            .0
            .join("versions-mods")
            .to_string_lossy()
            .to_string();
        state.step1.mods_backup_folder = root.root.0.join("backups").to_string_lossy().to_string();
        state
            .step2
            .selected_source_ids
            .insert("gl5mod".to_string(), "other-source".to_string());
        state
            .step2
            .update_selected_update_assets
            .push(asset.clone());
        let list = root.root.0.join("installed.toml");
        let plan = build_extract_jobs(&mut state, &archives, Some(&list), None);
        assert_eq!(
            plan.jobs.len(),
            1,
            "{:?}",
            state.step2.update_selected_extract_failed_sources
        );
        let global = build_global_extract_job(
            &asset,
            &source,
            &archives,
            &root.root.0.join("catalog-mods"),
            &root.root.0.join("backups"),
            None,
        );
        for job in [&plan.jobs[0], &global] {
            assert_eq!(job.installed_source_id.as_deref(), Some("kept-id"));
            assert_eq!(job.installed_source_ref.as_deref(), Some("v1.2"));
            assert_eq!(
                job.resolved_repository.as_deref(),
                Some("https://gitlab.com/Other/Sub/Mod")
            );
            let (installed, record) = archive::extract_one_archive_global(job).unwrap();
            assert!(installed.join("gl5mod.tp2").exists());
            save_installed_records(&[record], &plan.refs_targets).unwrap();
            let lookup = InstalledRefLookup::from_files(None, load_refs_file_at(&list));
            assert_eq!(
                lookup.source_context("gl5mod"),
                Some((
                    "kept-id".to_string(),
                    "v1.2".to_string(),
                    Some("https://gitlab.com/Other/Sub/Mod".to_string())
                ))
            );
        }
        apply_download_outcomes(&mut state, &[(0, false, Some("transfer failed"))]);
        assert!(
            build_extract_jobs(&mut state, &archives, Some(&list), None)
                .jobs
                .is_empty()
        );
        apply_download_outcomes(&mut state, &[(0, true, None)]);
        state.step2.update_selected_download_failed_sources.clear();
        fs::write(mod_downloads::mod_downloads_user_path(), "format = 2\n[[mods]]\ntp2 = \"gl5mod\"\n[[mods.sources]]\nid = \"other-source\"\ntype = \"github\"\nrepo = \"Other/Source\"\n").unwrap();
        assert!(
            build_extract_jobs(&mut state, &archives, Some(&list), None)
                .jobs
                .is_empty()
        );
        assert!(
            state
                .step2
                .update_selected_extract_failed_sources
                .iter()
                .any(|message| message.contains("downloaded source is no longer available"))
        );
    }

    #[test]
    fn gitlab_config_fixture_restores_override_and_owned_output_after_error_and_unwind() {
        let _lock = mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = crate::platform_defaults::app_config_dir();
        for unwind in [false, true] {
            let path = std::cell::RefCell::new(None);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                || -> std::io::Result<()> {
                    let root = ConfigRoot::new();
                    *path.borrow_mut() = Some(root.root.0.clone());
                    fs::write(root.root.0.join("partial"), b"owned")?;
                    assert!(!unwind, "controlled config fixture unwind");
                    Err(std::io::Error::other("controlled setup error"))
                },
            ));
            assert_eq!(result.is_err(), unwind);
            assert!(!path.into_inner().unwrap().exists());
            assert_eq!(crate::platform_defaults::app_config_dir(), previous);
        }
    }
}
