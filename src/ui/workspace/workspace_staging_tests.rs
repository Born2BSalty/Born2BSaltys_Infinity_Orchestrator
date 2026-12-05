use super::*;
use crate::mods::{Fixture, StagingJob, abandon};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn wait_for_background_sweep(job: &Path, config: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while job.exists() {
        assert!(
            Instant::now() < deadline,
            "workspace hook did not sweep {}",
            job.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .open(config.join(".bio-tmp.lock"))
        .unwrap();
    loop {
        if lock.try_lock().is_ok() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "workspace sweep did not release root lock"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    lock.unlock().unwrap();
}

fn open_fixture(
    fixture: &Fixture,
    source: ModsSource,
    invalid: bool,
) -> (WizardState, Option<String>, PathBuf, PathBuf) {
    let global = fixture.dir("global");
    let scratch = fixture.dir("scratch");
    let mut settings = crate::settings::model::AppSettings::default();
    settings.step1.global_mods_folder = global.to_string_lossy().into_owned();
    settings.step1.mods_archive_folder = fixture.dir("archives").to_string_lossy().into_owned();
    settings.step1.mods_backup_folder = if invalid {
        settings.step1.mods_archive_folder.clone()
    } else {
        fixture.dir("backups").to_string_lossy().into_owned()
    };
    let store = SettingsStore::new_with_path(fixture.root.join("settings.json"));
    std::fs::write(store.path(), serde_json::to_vec(&settings).unwrap()).unwrap();
    let workspace = ModlistWorkspaceState {
        mods_source: source,
        scratch_mods_folder: Some(scratch.to_string_lossy().into_owned()),
        ..ModlistWorkspaceState::default()
    };
    let entry = ModlistEntry {
        id: "STAGINGROOT01".to_string(),
        game: Game::BGEE,
        destination_folder: fixture
            .root
            .join("destination")
            .to_string_lossy()
            .into_owned(),
        ..ModlistEntry::default()
    };
    let mut state = WizardState::default();
    let failure = populate_wizard_state_from_workspace(&workspace, &entry, &store, &mut state);
    (state, failure, global, scratch)
}

#[test]
fn workspace_cold_load_sweeps_final_global_or_scratch_root_only() {
    let _ambient = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for source in [ModsSource::GlobalModsFolder, ModsSource::InstallationFolder] {
        let fixture = Fixture::new("workspace-hook");
        let global = fixture.dir("global");
        let scratch = fixture.dir("scratch");
        let global_job =
            abandon(StagingJob::create(&global, "global", Path::new("inert.zip")).unwrap());
        let scratch_job =
            abandon(StagingJob::create(&scratch, "scratch", Path::new("inert.zip")).unwrap());
        let (state, failure, _, _) = open_fixture(&fixture, source, false);
        assert!(failure.is_none(), "{failure:?}");
        let (selected, removed, preserved) = if source == ModsSource::GlobalModsFolder {
            (&global, &global_job, &scratch_job)
        } else {
            (&scratch, &scratch_job, &global_job)
        };
        assert_eq!(Path::new(&state.step1.mods_folder), selected);
        wait_for_background_sweep(removed, &fixture.root);
        assert!(preserved.exists());
        assert!(!fixture.root.join("destination/mods/.bio-tmp.lock").exists());
        fixture.finish();
    }
}

#[test]
fn workspace_rejected_destination_does_not_sweep_proposed_or_selected_root() {
    let _ambient = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fixture = Fixture::new("workspace-invalid");
    let global = fixture.dir("global");
    let scratch = fixture.dir("scratch");
    let global_job =
        abandon(StagingJob::create(&global, "global", Path::new("inert.zip")).unwrap());
    let scratch_job =
        abandon(StagingJob::create(&scratch, "scratch", Path::new("inert.zip")).unwrap());
    let (state, failure, _, _) = open_fixture(&fixture, ModsSource::GlobalModsFolder, true);
    assert!(failure.is_some());
    assert!(validated_workspace_staging_root(&state.step1, false).is_none());
    assert!(global_job.exists());
    assert!(scratch_job.exists());
    fixture.finish();
}
