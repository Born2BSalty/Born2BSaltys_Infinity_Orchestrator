use super::*;
use crate::mods::{CleanupDiagnostic, Fixture, StagingJob};
use std::io::Write;

struct SourceScope(Option<PathBuf>);

impl SourceScope {
    fn new() -> Self {
        let scope = Self(mod_downloads::active_modlist_dir());
        mod_downloads::set_active_modlist_dir(None);
        scope
    }
}

impl Drop for SourceScope {
    fn drop(&mut self) {
        mod_downloads::set_active_modlist_dir(self.0.take());
    }
}

pub(super) fn write_zip(path: &Path, members: &[(&str, &[u8])]) {
    let mut archive = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in members {
        archive
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(bytes).unwrap();
    }
    archive.finish().unwrap();
}

pub(super) fn job(root: &Fixture, mods: &Path, archive: &Path) -> Step2UpdateExtractJob {
    Step2UpdateExtractJob {
        label: "Inert fixture".to_string(),
        tp_file: "fixture.tp2".to_string(),
        aliases: Vec::new(),
        tp2_rename: None,
        subdir_require: None,
        archive_path: archive.to_path_buf(),
        logical_archive_name: None,
        mods_root: mods.to_path_buf(),
        backup_root: root.root.join("backups"),
        target_root: None,
        backup_version_tag: "old-version".to_string(),
        installed_source_ref: Some("fixture-version".to_string()),
        installed_source_id: Some("fixture-source".to_string()),
        resolved_repository: None,
        remote_file: None,
    }
}

#[test]
fn shared_wrappers_use_captured_global_scratch_install_and_override_roots() {
    let fixture = Fixture::new("captured-roots");
    let archive = fixture.root.join("inert.zip");
    write_zip(
        &archive,
        &[
            ("fixture/fixture.tp2", b"inert"),
            ("fixture/config.ini", b"setting=old"),
        ],
    );
    for (name, global) in [
        ("global", true),
        ("scratch", false),
        ("install", false),
        ("global-override", false),
    ] {
        let captured = fixture.dir(name);
        let job = job(&fixture, &captured, &archive);
        let mut ui = crate::app::state::WizardState::<bool>::default();
        ui.step1.mods_folder = fixture
            .root
            .join("changed-ui-root")
            .to_string_lossy()
            .into_owned();
        let result = if global {
            extract_one_archive_global(&job)
        } else {
            extract_one_archive(&job)
        };
        let (installed, record) = result.unwrap();
        assert_eq!(installed, captured.join("fixture"));
        assert_eq!(fs::read(installed.join("fixture.tp2")).unwrap(), b"inert");
        assert_eq!(record.source_ref.as_deref(), Some("fixture-version"));
        assert_eq!(record.source_id.as_deref(), Some("fixture-source"));
        assert!(!captured.join(".bio-tmp").exists());
        assert!(!captured.join(".bio-tmp.lock").exists());
        assert!(!fixture.root.join(".bio-tmp.lock").exists());
        assert!(!Path::new(&ui.step1.mods_folder).exists());
    }
    fixture.finish();
}

#[test]
fn selected_staging_failure_has_root_context_and_does_not_install() {
    let fixture = Fixture::new("no-fallback");
    let archive = fixture.root.join("inert.zip");
    write_zip(&archive, &[("fixture/fixture.tp2", b"inert")]);
    let mods = fixture.dir("mods");
    fixture.file("mods/.bio-tmp", b"foreign namespace file");
    let job = job(&fixture, &mods, &archive);
    let error = extract_one_archive_global(&job).unwrap_err();
    let expected_root = fs::canonicalize(&mods).unwrap();
    assert!(
        error.contains(&expected_root.display().to_string()),
        "{error}"
    );
    assert!(!mods.join("fixture").exists());
    assert_eq!(
        fs::read(mods.join(".bio-tmp")).unwrap(),
        b"foreign namespace file"
    );
    fixture.finish();
}

#[test]
fn ordinary_archive_error_cleans_staging_and_keeps_primary_context() {
    let fixture = Fixture::new("archive-error");
    let mods = fixture.dir("mods");
    let archive = fixture.file("corrupt.zip", b"invalid zip");
    let result = extract_one_archive_global(&job(&fixture, &mods, &archive));
    assert!(result.is_err());
    assert!(!mods.join(".bio-tmp").exists());
    assert!(!mods.join("fixture").exists());
    fixture.finish();
}

#[test]
fn cleanup_diagnostics_preserve_primary_failure_and_successful_result() {
    let fixture = Fixture::new("merged-cleanup");
    let retained = fixture.dir("retained");
    let diagnostic = || CleanupDiagnostic {
        retained_path: retained.clone(),
        error: "injected cleanup lock".to_string(),
    };
    let error = finish_extraction::<()>(
        Err("primary member failure".to_string()),
        Err(diagnostic()),
        "fixture",
    )
    .unwrap_err();
    assert!(error.contains("primary member failure"));
    assert!(error.contains("injected cleanup lock"));
    assert!(error.contains(&retained.display().to_string()));
    assert_eq!(
        finish_extraction(Ok(37), Err(diagnostic()), "fixture"),
        Ok(37)
    );
    fixture.finish();
}

#[test]
fn no_job_plan_creates_no_staging_namespace() {
    let _ambient = mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fixture = Fixture::new("no-job");
    let _sources = SourceScope::new();
    let mods = fixture.dir("mods");
    let mut state = crate::app::state::WizardState::default();
    state.step1.mods_folder = mods.to_string_lossy().into_owned();
    let plan = super::super::plan::build_extract_jobs(
        &mut state,
        &fixture.root,
        Some(&fixture.root.join("refs.toml")),
        None,
    );
    assert!(plan.jobs.is_empty());
    assert!(!mods.join(".bio-tmp").exists());
    assert!(!mods.join(".bio-tmp.lock").exists());
    fixture.finish();
}

#[test]
fn workspace_and_catalog_planners_capture_roots_before_ui_changes() {
    let _ambient = mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fixture = Fixture::new("planned-roots");
    let _sources = SourceScope::new();
    let source_path = mod_downloads::mod_downloads_user_path();
    assert!(source_path.starts_with(&fixture.root));
    let source_parent = source_path.parent().unwrap();
    assert!(source_parent.starts_with(&fixture.root));
    fs::create_dir_all(source_parent).unwrap();
    fs::write(source_path, "format = 2\n[[mods]]\nname = \"Fixture\"\ntp2 = \"fixture\"\n[[mods.sources]]\nid = \"primary\"\ntype = \"url\"\nurl = \"https://example.test/fixture.zip\"\n").unwrap();
    let asset = crate::app::state::Step2UpdateAsset {
        resolved_repository: None,
        game_tab: "BGEE".to_string(),
        tp_file: "fixture.tp2".to_string(),
        label: "Fixture".to_string(),
        source_id: "primary".to_string(),
        tag: "version".to_string(),
        asset_name: "fixture.zip".to_string(),
        asset_url: "https://example.test/fixture.zip".to_string(),
        installed_source_ref: None,
    };
    let archives = fixture.dir("archives");
    let archive_path = archives.join(crate::app::app_step2_update_download::archive_file_name(
        &asset,
    ));
    write_zip(&archive_path, &[("fixture/fixture.tp2", b"captured")]);
    let source = mod_downloads::load_mod_download_sources()
        .resolve_source("fixture", Some("primary"))
        .unwrap();
    for (name, catalog) in [
        ("global", true),
        ("scratch", false),
        ("per-install", false),
        ("install-global-override", false),
    ] {
        let mods = fixture.dir(name);
        let mut state = crate::app::state::WizardState::default();
        state.step1.mods_folder = mods.to_string_lossy().into_owned();
        state.step1.mods_backup_folder =
            fixture.root.join("backups").to_string_lossy().into_owned();
        state.step2.update_selected_update_assets = vec![asset.clone()];
        let job = if catalog {
            super::super::plan::build_global_extract_job(
                &asset,
                &source,
                &archives,
                &mods,
                &fixture.root.join("backups"),
                None,
            )
        } else {
            super::super::plan::build_extract_jobs(
                &mut state,
                &archives,
                Some(&fixture.root.join("refs.toml")),
                None,
            )
            .jobs
            .remove(0)
        };
        state.step1.mods_folder = fixture
            .root
            .join("later-ui-root")
            .to_string_lossy()
            .into_owned();
        assert_eq!(job.mods_root, mods);
        let (installed, _) = if catalog {
            extract_one_archive_global(&job)
        } else {
            extract_one_archive(&job)
        }
        .unwrap();
        assert_eq!(installed, mods.join("fixture"));
        assert!(!Path::new(&state.step1.mods_folder).exists());
    }
    fixture.finish();
}

#[test]
fn staging_payload_is_below_canonical_captured_root_and_has_compact_identity() {
    let fixture = Fixture::new("compact-identity");
    let mods = fixture.dir("mods");
    let job = StagingJob::create(
        &mods,
        &"very long identity ".repeat(100),
        Path::new("archive.zip"),
    )
    .unwrap();
    assert!(job.payload().starts_with(fs::canonicalize(mods).unwrap()));
    assert_eq!(job.payload().file_name().unwrap(), "p");
    let name = job.path().file_name().unwrap().to_string_lossy();
    assert_eq!(name.len(), 14);
    assert!(name.starts_with("j_"));
    assert!(
        name[2..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    job.finish().unwrap();
    fixture.finish();
}
