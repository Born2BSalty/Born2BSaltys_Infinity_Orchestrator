use super::staging_tests::{job, write_zip};
use super::*;
use crate::mods::{Fixture, StagingJob, sweep_abandoned};

struct Fault {
    fail: PlacementOperation,
    force_copy: bool,
    observed: Vec<PlacementOperation>,
}

impl PlacementOps for Fault {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        source: &Path,
        destination: &Path,
    ) -> Result<(), String> {
        self.observed.push(operation);
        let defer_copy_failure = operation == PlacementOperation::CopyFile
            && self
                .observed
                .iter()
                .filter(|observed| **observed == PlacementOperation::CopyFile)
                .count()
                < 2;
        if (operation == self.fail && !defer_copy_failure)
            || (self.force_copy && operation == PlacementOperation::Rename)
        {
            Err(format!(
                "injected {operation:?}: {} -> {}",
                source.display(),
                destination.display()
            ))
        } else {
            Ok(())
        }
    }
}

fn files_named(root: &Path, name: &str, bytes: &[u8]) -> Vec<PathBuf> {
    WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file() && entry.file_name() == name)
        .filter(|entry| fs::read(entry.path()).is_ok_and(|content| content == bytes))
        .map(walkdir::DirEntry::into_path)
        .collect()
}

#[test]
fn backup_copy_promotion_and_config_errors_preserve_complete_recoverable_trees() {
    for operation in [
        PlacementOperation::Backup,
        PlacementOperation::CopyDirectory,
        PlacementOperation::CopyFile,
        PlacementOperation::Promote,
        PlacementOperation::Config,
    ] {
        let fixture = Fixture::new("placement-fault");
        let mods = fixture.dir("mods");
        let old_tp2 = fixture.file("mods/fixture/fixture.tp2", b"old tp2");
        fixture.file("mods/fixture/data.bin", b"old data");
        fixture.file("mods/unrelated/keep", b"unrelated");
        fixture.file("backups/preexisting/keep", b"prior backup");
        let archive = fixture.root.join("inert.zip");
        write_zip(
            &archive,
            &[
                ("fixture/fixture.tp2", b"new tp2"),
                ("fixture/data.bin", b"new data"),
            ],
        );
        let mut extract_job = job(&fixture, &mods, &archive);
        extract_job.target_root = old_tp2.parent().map(Path::to_path_buf);
        let mut fault = Fault {
            fail: operation,
            force_copy: matches!(
                operation,
                PlacementOperation::CopyDirectory
                    | PlacementOperation::CopyFile
                    | PlacementOperation::Promote
            ),
            observed: Vec::new(),
        };
        let error = extract_one_archive_with_ops(&extract_job, true, &mut fault).unwrap_err();
        assert!(
            fault.observed.contains(&operation),
            "missing checkpoint {operation:?}: {error}"
        );
        assert!(
            error.contains(&format!("injected {operation:?}")),
            "{error}"
        );
        let old_roots = files_named(&fixture.root, "fixture.tp2", b"old tp2");
        let new_roots = files_named(&fixture.root, "fixture.tp2", b"new tp2");
        assert!(
            !old_roots.is_empty(),
            "old tree lost at {operation:?}: {error}"
        );
        assert!(
            !new_roots.is_empty(),
            "new tree lost at {operation:?}: {error}"
        );
        assert!(old_roots.iter().any(|path| {
            fs::read(path.parent().unwrap().join("data.bin"))
                .is_ok_and(|bytes| bytes == b"old data")
        }));
        assert!(new_roots.iter().any(|path| {
            fs::read(path.parent().unwrap().join("data.bin"))
                .is_ok_and(|bytes| bytes == b"new data")
        }));
        assert!(
            error.contains(&fixture.root.display().to_string()),
            "missing recovery root: {error}"
        );
        if matches!(
            operation,
            PlacementOperation::CopyDirectory
                | PlacementOperation::CopyFile
                | PlacementOperation::Promote
        ) {
            assert!(
                !mods.join("fixture").exists(),
                "partial final destination must not be visible"
            );
        }
        let before = new_roots;
        let _ = sweep_abandoned(&mods).unwrap();
        for path in before {
            assert!(path.exists(), "sweep deleted recoverable tree");
        }
        assert_eq!(fs::read(mods.join("unrelated/keep")).unwrap(), b"unrelated");
        assert_eq!(
            fs::read(fixture.root.join("backups/preexisting/keep")).unwrap(),
            b"prior backup"
        );
        fixture.finish();
    }
}

#[test]
fn failed_rename_uses_prepared_copy_then_promotes_complete_tree() {
    let fixture = Fixture::new("copy-success");
    let mods = fixture.dir("mods");
    let archive = fixture.root.join("inert.zip");
    write_zip(
        &archive,
        &[
            ("fixture/fixture.tp2", b"new tp2"),
            ("fixture/nested/data.bin", b"complete"),
        ],
    );
    let mut fault = Fault {
        fail: PlacementOperation::Rename,
        force_copy: true,
        observed: Vec::new(),
    };
    let (installed, _) =
        extract_one_archive_with_ops(&job(&fixture, &mods, &archive), false, &mut fault).unwrap();
    assert!(fault.observed.contains(&PlacementOperation::CopyFile));
    assert!(fault.observed.contains(&PlacementOperation::Promote));
    assert_eq!(
        fs::read(installed.join("nested/data.bin")).unwrap(),
        b"complete"
    );
    assert!(!mods.join(".bio-tmp").exists());
    fixture.finish();
}

#[test]
fn repeated_backup_identity_never_overwrites_earlier_backup() {
    let fixture = Fixture::new("backup-collision");
    let existing = fixture.dir("mods/fixture");
    let backups = fixture.dir("backups");
    let staging = StagingJob::create(
        &fixture.root.join("mods"),
        "backup collision",
        Path::new("inert.zip"),
    )
    .unwrap();
    fs::write(existing.join("fixture.tp2"), b"first").unwrap();
    let first = backup_existing_mod_root(
        &existing,
        &backups,
        "same-version",
        &staging,
        &mut FilesystemPlacement,
    )
    .unwrap();
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("fixture.tp2"), b"second").unwrap();
    let second = backup_existing_mod_root(
        &existing,
        &backups,
        "same-version",
        &staging,
        &mut FilesystemPlacement,
    )
    .unwrap();
    assert_ne!(first, second);
    assert_eq!(fs::read(first.join("fixture.tp2")).unwrap(), b"first");
    assert_eq!(fs::read(second.join("fixture.tp2")).unwrap(), b"second");
    staging.finish().unwrap();
    fixture.finish();
}

#[test]
fn real_config_restoration_preserves_backup_and_retains_recovery_on_write_failure() {
    for fail_write in [false, true] {
        let fixture = Fixture::new("config-restoration");
        let mods = fixture.dir("mods");
        fixture.file("mods/fixture/fixture.tp2", b"old tp2");
        fixture.file("mods/fixture/settings.ini", b"old settings");
        let pending = crate::app::modlist_config_files::pending_mod_configs_path();
        assert!(pending.starts_with(&fixture.root));
        fs::write(&pending, "format_version = 1\n[[files]]\ntp2 = \"legacy\"\nsource_id = \"FIXTURE-SOURCE\"\nrelative_path = \"settings.ini\"\nbase64_data = \"cmVzdG9yZWQ\"\n").unwrap();
        let archive = fixture.root.join("inert.zip");
        let config_path = if fail_write {
            "fixture/settings.ini/blocking-file"
        } else {
            "fixture/settings.ini"
        };
        write_zip(
            &archive,
            &[
                ("fixture/fixture.tp2", b"new tp2"),
                (config_path, b"archive default"),
            ],
        );
        let mut extract_job = job(&fixture, &mods, &archive);
        extract_job.aliases = vec!["legacy".to_string()];
        extract_job.target_root = Some(mods.join("fixture"));
        let result = extract_one_archive(&extract_job);
        assert_eq!(
            files_named(
                &fixture.root.join("backups"),
                "settings.ini",
                b"old settings"
            )
            .len(),
            1
        );
        assert!(pending.exists());
        if fail_write {
            let error = result.unwrap_err();
            assert!(error.contains("settings.ini"), "{error}");
            assert_eq!(
                fs::read(mods.join("fixture/fixture.tp2")).unwrap(),
                b"new tp2"
            );
            let retained = fs::read_dir(mods.join(".bio-tmp"))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect::<Vec<_>>();
            assert_eq!(retained.len(), 1);
            assert!(retained[0].join("retain").exists());
            let recovery = fs::read_to_string(retained[0].join("recovery.txt")).unwrap();
            assert!(recovery.contains("completed backup"));
            assert_eq!(
                sweep_abandoned(&mods).unwrap().removed,
                [] as [std::path::PathBuf; 0]
            );
        } else {
            let (installed, _) = result.unwrap();
            assert_eq!(
                fs::read(installed.join("settings.ini")).unwrap(),
                b"restored"
            );
            assert!(!mods.join(".bio-tmp").exists());
        }
        fixture.finish();
    }
}

#[derive(Default)]
struct ObservedPlacement(Vec<PlacementOperation>);

impl PlacementOps for ObservedPlacement {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        _source: &Path,
        _destination: &Path,
    ) -> Result<(), String> {
        self.0.push(operation);
        Ok(())
    }
}

struct ProtectedState {
    mods: PathBuf,
    sibling: StagingJob,
    lock: PathBuf,
    witness: PathBuf,
    lock_bytes: Vec<u8>,
    foreign: PathBuf,
    installed: PathBuf,
    backup: PathBuf,
}

impl ProtectedState {
    fn new(fixture: &Fixture) -> Self {
        let mods = fixture.dir("mods");
        let sibling = StagingJob::create(&mods, "live sibling", Path::new("inert.zip")).unwrap();
        fs::write(sibling.payload().join("keep"), b"live payload").unwrap();
        let lock = fixture.root.join(".bio-tmp.lock");
        let lock_bytes = fs::read(&lock).unwrap();
        let witness = fixture.root.join("coordination-identity");
        fs::hard_link(&lock, &witness).unwrap();
        let foreign = fixture.file("mods/.bio-tmp/foreign/keep", b"foreign namespace bytes");
        let installed = fixture.file("mods/installed/keep", b"installed bytes");
        let backup = fixture.file("backups/preexisting/keep", b"prior backup bytes");
        Self {
            mods,
            sibling,
            lock,
            witness,
            lock_bytes,
            foreign,
            installed,
            backup,
        }
    }

    fn assert_intact(&self) {
        assert_eq!(fs::read(&self.lock).unwrap(), self.lock_bytes);
        let witness = fs::File::options()
            .read(true)
            .write(true)
            .open(&self.witness)
            .unwrap();
        witness.try_lock().unwrap();
        let current = fs::File::options()
            .read(true)
            .write(true)
            .open(&self.lock)
            .unwrap();
        assert!(matches!(
            current.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        witness.unlock().unwrap();
        let lease = fs::File::options()
            .read(true)
            .write(true)
            .open(self.sibling.path().join("lease"))
            .unwrap();
        assert!(matches!(
            lease.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        assert_eq!(
            fs::read(self.sibling.payload().join("keep")).unwrap(),
            b"live payload"
        );
        assert_eq!(fs::read(&self.foreign).unwrap(), b"foreign namespace bytes");
        assert_eq!(fs::read(&self.installed).unwrap(), b"installed bytes");
        assert_eq!(fs::read(&self.backup).unwrap(), b"prior backup bytes");
    }

    fn assert_no_backup(&self) {
        let entries = fs::read_dir(self.backup.parent().unwrap().parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(entries, [std::ffi::OsString::from("preexisting")]);
    }

    fn assert_wrapper_cleaned_own_job(&self) {
        let mut entries = fs::read_dir(self.mods.join(".bio-tmp"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        entries.sort();
        let mut expected = [
            std::ffi::OsString::from("foreign"),
            self.sibling.path().file_name().unwrap().to_os_string(),
        ];
        expected.sort();
        assert_eq!(entries, expected);
    }

    fn finish(self) {
        self.sibling.finish().unwrap();
    }
}

fn assert_refusal_context(error: &str, candidate: &Path, mods: &Path) {
    assert!(
        error.contains(&candidate.display().to_string()),
        "candidate {} missing: {error}",
        candidate.display()
    );
    assert!(
        error.contains(&mods.join(".bio-tmp").display().to_string()),
        "protected namespace missing: {error}"
    );
    assert!(
        error.contains(
            &fs::canonicalize(crate::platform_defaults::app_config_dir().unwrap())
                .unwrap()
                .join(".bio-tmp.lock")
                .display()
                .to_string()
        ),
        "protected coordination missing: {error}"
    );
}

fn extracted_fixture(staging: &StagingJob) -> PathBuf {
    let extracted = staging.payload().join("fixture");
    fs::create_dir(&extracted).unwrap();
    fs::write(extracted.join("fixture.tp2"), b"new tp2").unwrap();
    extracted
}

#[test]
fn reserved_backup_and_source_alias_selections_refuse_before_any_placement() {
    for name in [".bio-tmp", ".bio-tmp.lock", ".BiO-TmP", ".BiO-TmP.LoCk"] {
        for by_alias in [false, true] {
            let fixture = Fixture::new("reserved-selection");
            let state = ProtectedState::new(&fixture);
            let archive = fixture.root.join("inert.zip");
            let tp2 = if by_alias {
                "inert alias selection".to_string()
            } else {
                format!("BACKUP ~{name}/backup~\n")
            };
            let data = format!("{name}/data");
            write_zip(
                &archive,
                &[("fixture.tp2", tp2.as_bytes()), (&data, b"new data")],
            );
            let mut extract_job = job(&fixture, &state.mods, &archive);
            if by_alias {
                extract_job.aliases = vec![name.to_string()];
            }
            let mut observed = ObservedPlacement::default();
            let error =
                extract_one_archive_with_ops(&extract_job, false, &mut observed).unwrap_err();
            assert_refusal_context(
                &error,
                &state.mods.join(name),
                &fs::canonicalize(&state.mods).unwrap(),
            );
            assert_eq!(observed.0, [] as [PlacementOperation; 0]);
            state.assert_intact();
            state.assert_no_backup();
            state.assert_wrapper_cleaned_own_job();
            state.finish();
            fixture.finish();
        }
    }
}

#[test]
fn existing_control_and_ancestor_roots_refuse_before_recovery_retention() {
    let fixture = Fixture::new("reserved-existing");
    let state = ProtectedState::new(&fixture);
    let mut current = StagingJob::create(&state.mods, "current", Path::new("inert.zip")).unwrap();
    let extracted = extracted_fixture(&current);
    let candidates = [
        state.mods.join(".bio-tmp"),
        state.lock.clone(),
        current.path().to_path_buf(),
        current.payload().to_path_buf(),
        state.sibling.path().to_path_buf(),
        state.mods.clone(),
        fixture.root.clone(),
    ];
    for candidate in candidates {
        let mut observed = ObservedPlacement::default();
        let error = replace_mod_root_with_ops(
            Some(&candidate),
            &state.mods.join("fixture"),
            &extracted,
            &fixture.root.join("backups"),
            "old",
            &mut current,
            &mut observed,
        )
        .unwrap_err();
        assert_refusal_context(&error, &candidate, &fs::canonicalize(&state.mods).unwrap());
        assert_eq!(observed.0, [] as [PlacementOperation; 0]);
        assert!(!current.path().join("retain").exists());
        assert!(!current.path().join("recovery.txt").exists());
        assert_eq!(fs::read(extracted.join("fixture.tp2")).unwrap(), b"new tp2");
        state.assert_intact();
        state.assert_no_backup();
    }
    current.finish().unwrap();
    state.finish();
    fixture.finish();
}

#[test]
fn refused_replacement_preserves_preexisting_recovery_location_and_record() {
    let fixture = Fixture::new("reserved-recovery");
    let state = ProtectedState::new(&fixture);
    let mut current = StagingJob::create(&state.mods, "current", Path::new("inert.zip")).unwrap();
    let extracted = extracted_fixture(&current);
    current
        .retain("existing complete recoverable tree")
        .unwrap();
    let path = current.path().to_path_buf();
    let before = fs::read(path.join("recovery.txt")).unwrap();
    let mut observed = ObservedPlacement::default();
    let candidate = state.mods.join(".bio-tmp");
    let error = replace_mod_root_with_ops(
        Some(&candidate),
        &state.mods.join("fixture"),
        &extracted,
        &fixture.root.join("backups"),
        "old",
        &mut current,
        &mut observed,
    )
    .unwrap_err();
    assert_refusal_context(&error, &candidate, &fs::canonicalize(&state.mods).unwrap());
    assert_eq!(current.path(), path);
    assert_eq!(fs::read(path.join("recovery.txt")).unwrap(), before);
    assert_eq!(observed.0, [] as [PlacementOperation; 0]);
    state.assert_intact();
    state.assert_no_backup();
    current.release_recovery().unwrap();
    current.finish().unwrap();
    state.finish();
    fixture.finish();
}

#[test]
fn existing_directory_aliases_and_lock_hard_link_refuse_before_placement() {
    let mut fixture = Fixture::new("reserved-aliases");
    let state = ProtectedState::new(&fixture);
    let mut current = StagingJob::create(&state.mods, "current", Path::new("inert.zip")).unwrap();
    let extracted = extracted_fixture(&current);
    let sibling = state
        .mods
        .join(".bio-tmp")
        .join(state.sibling.path().file_name().unwrap());
    let namespace_alias = fixture.alias("namespace-alias", &state.mods.join(".bio-tmp"));
    let sibling_alias = fixture.alias("sibling-alias", &sibling);
    let ancestor_alias = fixture.alias("ancestor-alias", &state.mods);
    let lock_alias = fixture.root.join("ordinary-file-name");
    fs::hard_link(&state.lock, &lock_alias).unwrap();
    for candidate in [namespace_alias, sibling_alias, ancestor_alias, lock_alias] {
        let mut observed = ObservedPlacement::default();
        let error = replace_mod_root_with_ops(
            Some(&candidate),
            &state.mods.join("fixture"),
            &extracted,
            &fixture.root.join("backups"),
            "old",
            &mut current,
            &mut observed,
        )
        .unwrap_err();
        assert_refusal_context(&error, &candidate, &fs::canonicalize(&state.mods).unwrap());
        assert_eq!(observed.0, [] as [PlacementOperation; 0]);
        assert!(!current.path().join("retain").exists());
        state.assert_intact();
        state.assert_no_backup();
    }
    current.finish().unwrap();
    state.finish();
    fixture.finish();
}

#[test]
fn ordinary_looking_final_target_alias_refuses_before_backup_checkpoint() {
    let mut fixture = Fixture::new("target-control-alias");
    let state = ProtectedState::new(&fixture);
    fixture.alias("mods/fixture", &state.mods.join(".bio-tmp"));
    let candidate = state.mods.join("fixture");
    let archive = fixture.root.join("inert.zip");
    write_zip(&archive, &[("fixture/fixture.tp2", b"new tp2")]);
    let mut observed = ObservedPlacement::default();
    let error =
        extract_one_archive_with_ops(&job(&fixture, &state.mods, &archive), false, &mut observed)
            .unwrap_err();
    assert_refusal_context(&error, &candidate, &fs::canonicalize(&state.mods).unwrap());
    assert_eq!(observed.0, [] as [PlacementOperation; 0]);
    state.assert_intact();
    state.assert_no_backup();
    state.assert_wrapper_cleaned_own_job();
    state.finish();
    fixture.finish();
}

#[test]
fn unresolved_directory_alias_refuses_before_retaining_or_moving_trees() {
    let mut fixture = Fixture::new("uncertain-alias");
    let state = ProtectedState::new(&fixture);
    let target = fixture.dir("vanishing-target");
    let candidate = fixture.alias("uncertain-alias", &target);
    fs::remove_dir(target).unwrap();
    let mut current = StagingJob::create(&state.mods, "current", Path::new("inert.zip")).unwrap();
    let extracted = extracted_fixture(&current);
    let mut observed = ObservedPlacement::default();
    let error = replace_mod_root_with_ops(
        Some(&candidate),
        &state.mods.join("fixture"),
        &extracted,
        &fixture.root.join("backups"),
        "old",
        &mut current,
        &mut observed,
    )
    .unwrap_err();
    assert_refusal_context(&error, &candidate, &fs::canonicalize(&state.mods).unwrap());
    assert_eq!(observed.0, [] as [PlacementOperation; 0]);
    assert!(!current.path().join("retain").exists());
    state.assert_intact();
    state.assert_no_backup();
    current.finish().unwrap();
    state.finish();
    fixture.finish();
}

#[test]
fn promotion_source_cannot_move_namespace_current_job_or_sibling_job() {
    let fixture = Fixture::new("protected-promotion-source");
    let state = ProtectedState::new(&fixture);
    let mut current = StagingJob::create(&state.mods, "current", Path::new("inert.zip")).unwrap();
    let candidates = [
        state.mods.join(".bio-tmp"),
        current.path().to_path_buf(),
        state.sibling.path().to_path_buf(),
        state.sibling.payload().to_path_buf(),
    ];
    for candidate in candidates {
        let mut observed = ObservedPlacement::default();
        let error = replace_mod_root_with_ops(
            None,
            &state.mods.join("fixture"),
            &candidate,
            &fixture.root.join("backups"),
            "old",
            &mut current,
            &mut observed,
        )
        .unwrap_err();
        assert_refusal_context(&error, &candidate, &fs::canonicalize(&state.mods).unwrap());
        assert_eq!(observed.0, [] as [PlacementOperation; 0]);
        assert!(!current.path().join("retain").exists());
        state.assert_intact();
        state.assert_no_backup();
    }
    current.finish().unwrap();
    state.finish();
    fixture.finish();
}

struct SwapCandidate<'a> {
    fixture: &'a mut Fixture,
    operation: PlacementOperation,
    namespace: PathBuf,
    observed: Vec<PlacementOperation>,
}

impl PlacementOps for SwapCandidate<'_> {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        source: &Path,
        destination: &Path,
    ) -> Result<(), String> {
        self.observed.push(operation);
        if self.operation == PlacementOperation::Promote && operation == PlacementOperation::Rename
        {
            return Err("force complete-copy preparation".to_string());
        }
        if operation == self.operation {
            let candidate = if operation == PlacementOperation::Backup {
                source
            } else {
                destination
            };
            if operation == PlacementOperation::Backup {
                fs::rename(candidate, self.fixture.root.join("saved-old-root")).unwrap();
            }
            let relative = candidate
                .strip_prefix(&self.fixture.root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            self.fixture.alias(&relative, &self.namespace);
        }
        Ok(())
    }
}

#[test]
fn gated_backup_and_promotion_rechecks_refuse_checkpoint_alias_swaps() {
    for operation in [
        PlacementOperation::Backup,
        PlacementOperation::Rename,
        PlacementOperation::Promote,
    ] {
        let mut fixture = Fixture::new("late-alias");
        let state = ProtectedState::new(&fixture);
        let archive = fixture.root.join("inert.zip");
        write_zip(&archive, &[("fixture/fixture.tp2", b"new tp2")]);
        let mut extract_job = job(&fixture, &state.mods, &archive);
        if operation == PlacementOperation::Backup {
            fixture.file("mods/fixture/fixture.tp2", b"old tp2");
            extract_job.target_root = Some(state.mods.join("fixture"));
        }
        let mut swap = SwapCandidate {
            fixture: &mut fixture,
            operation,
            namespace: state.mods.join(".bio-tmp"),
            observed: Vec::new(),
        };
        let error = extract_one_archive_with_ops(&extract_job, false, &mut swap).unwrap_err();
        assert!(
            swap.observed.contains(&operation),
            "missing controlled swap: {error}"
        );
        if operation == PlacementOperation::Rename {
            assert!(!swap.observed.contains(&PlacementOperation::CopyDirectory));
            assert!(!swap.observed.contains(&PlacementOperation::CopyFile));
        }
        assert_refusal_context(
            &error,
            &state.mods.join("fixture"),
            &fs::canonicalize(&state.mods).unwrap(),
        );
        state.assert_intact();
        state.assert_no_backup();
        if operation == PlacementOperation::Backup {
            assert_eq!(
                fs::read(fixture.root.join("saved-old-root/fixture.tp2")).unwrap(),
                b"old tp2"
            );
        }
        state.finish();
        fixture.finish();
    }
}

#[test]
fn backup_destination_alias_into_controls_refuses_before_backup_checkpoint() {
    let mut fixture = Fixture::new("backup-destination-alias");
    let state = ProtectedState::new(&fixture);
    fixture.file("mods/fixture/fixture.tp2", b"old tp2");
    let archive = fixture.root.join("inert.zip");
    write_zip(&archive, &[("fixture/fixture.tp2", b"new tp2")]);
    let mut extract_job = job(&fixture, &state.mods, &archive);
    extract_job.target_root = Some(state.mods.join("fixture"));
    extract_job.backup_root = fixture.alias("backup-alias", &state.mods.join(".bio-tmp"));
    let mut observed = ObservedPlacement::default();
    let error = extract_one_archive_with_ops(&extract_job, false, &mut observed).unwrap_err();
    assert!(
        error.contains(&extract_job.backup_root.display().to_string()),
        "{error}"
    );
    assert!(error.contains(".bio-tmp"), "{error}");
    assert_eq!(observed.0, [] as [PlacementOperation; 0]);
    assert_eq!(
        fs::read(state.mods.join("fixture/fixture.tp2")).unwrap(),
        b"old tp2"
    );
    state.assert_intact();
    state.assert_no_backup();
    state.finish();
    fixture.finish();
}

#[test]
fn legitimate_captured_root_and_installed_root_aliases_still_install() {
    let mut fixture = Fixture::new("legitimate-root-alias");
    let state = ProtectedState::new(&fixture);
    let old = fixture.dir("mods/legacy");
    fs::write(old.join("fixture.tp2"), b"old tp2").unwrap();
    let old_alias = fixture.alias("old-root-alias", &old);
    let selected = fixture.alias("selected-root", &state.mods);
    let archive = fixture.root.join("inert.zip");
    write_zip(&archive, &[("fixture/fixture.tp2", b"new tp2")]);
    let mut extract_job = job(&fixture, &selected, &archive);
    extract_job.target_root = Some(old_alias.clone());
    let (installed, _) =
        extract_one_archive_with_ops(&extract_job, false, &mut FilesystemPlacement).unwrap();
    assert_eq!(installed, selected.join("fixture"));
    assert_eq!(fs::read(installed.join("fixture.tp2")).unwrap(), b"new tp2");
    assert!(!old_alias.exists());
    assert!(
        fs::read_dir(fixture.root.join("backups"))
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| fs::read(entry.path().join("fixture.tp2"))
                .is_ok_and(|bytes| bytes == b"old tp2"))
    );
    state.assert_intact();
    state.assert_wrapper_cleaned_own_job();
    state.finish();
    fixture.finish();
}

#[cfg(windows)]
struct MixedCasePlacement {
    fault: Fault,
    prepared: Option<PathBuf>,
    canonical_prepared: Option<PathBuf>,
}

#[cfg(windows)]
impl PlacementOps for MixedCasePlacement {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        source: &Path,
        destination: &Path,
    ) -> Result<(), String> {
        if operation == PlacementOperation::CopyDirectory && self.prepared.is_none() {
            self.prepared = Some(destination.to_path_buf());
        }
        if operation == PlacementOperation::Promote {
            self.canonical_prepared = Some(fs::canonicalize(source).unwrap());
        }
        self.fault.checkpoint(operation, source, destination)
    }
}

#[cfg(windows)]
#[test]
fn mixed_case_existing_namespace_fallback_promotes_only_owned_prepared_root() {
    let fixture = Fixture::new("mixed-case-fallback");
    fixture.dir("mods/.BIO-TMP");
    let state = ProtectedState::new(&fixture);
    let forbidden = state.sibling.path().join("prepared/descendant");
    fs::create_dir_all(&forbidden).unwrap();
    assert!(state.sibling.validate_promotion_source(&forbidden).is_err());
    fixture.file("mods/fixture/fixture.tp2", b"old tp2");
    fixture.file("mods/fixture/nested/data.bin", b"old complete");
    let archive = fixture.root.join("inert.zip");
    write_zip(
        &archive,
        &[
            ("fixture/fixture.tp2", b"new tp2"),
            ("fixture/nested/data.bin", b"new complete"),
        ],
    );
    let mut extract_job = job(&fixture, &state.mods, &archive);
    extract_job.target_root = Some(state.mods.join("fixture"));
    let mut placement = MixedCasePlacement {
        fault: Fault {
            fail: PlacementOperation::Rename,
            force_copy: true,
            observed: Vec::new(),
        },
        prepared: None,
        canonical_prepared: None,
    };
    let result = extract_one_archive_with_ops(&extract_job, false, &mut placement);
    state.assert_intact();
    for operation in [
        PlacementOperation::Backup,
        PlacementOperation::Rename,
        PlacementOperation::CopyFile,
    ] {
        assert!(placement.fault.observed.contains(&operation), "{result:?}");
    }
    let prepared = placement.prepared.as_ref().unwrap();
    let canonical = placement
        .canonical_prepared
        .clone()
        .unwrap_or_else(|| fs::canonicalize(prepared).unwrap());
    eprintln!(
        "constructed prepared={}; canonical prepared={}; result={result:?}",
        prepared.display(),
        canonical.display()
    );
    assert!(
        prepared
            .components()
            .any(|part| part.as_os_str() == ".bio-tmp")
    );
    assert!(
        canonical
            .components()
            .any(|part| part.as_os_str() == ".BIO-TMP")
    );
    assert_ne!(*prepared, canonical);
    let old = files_named(&fixture.root.join("backups"), "fixture.tp2", b"old tp2");
    assert_eq!(old.len(), 1);
    assert_eq!(
        fs::read(old[0].parent().unwrap().join("nested/data.bin")).unwrap(),
        b"old complete"
    );
    if let Ok((installed, record)) = &result {
        assert!(
            placement
                .fault
                .observed
                .contains(&PlacementOperation::Promote)
        );
        assert_eq!(*installed, state.mods.join("fixture"));
        assert_eq!(fs::read(installed.join("fixture.tp2")).unwrap(), b"new tp2");
        assert_eq!(
            fs::read(installed.join("nested/data.bin")).unwrap(),
            b"new complete"
        );
        assert_eq!(record.source_ref.as_deref(), Some("fixture-version"));
        state.assert_wrapper_cleaned_own_job();
    } else {
        assert!(!state.mods.join("fixture").exists());
        assert_eq!(
            fs::read(prepared.join("nested/data.bin")).unwrap(),
            b"new complete"
        );
        let current = prepared.parent().unwrap();
        assert!(current.join("retain").exists());
        assert!(
            fs::read_to_string(current.join("recovery.txt"))
                .unwrap()
                .contains("completed backup")
        );
    }
    state.finish();
    fixture.finish();
    result.expect("mixed-case namespace must allow its exact owned prepared fallback");
}
