use super::staging_tests::{job, write_zip};
use super::*;
use crate::mods::{Fixture, StagingJob, sweep_abandoned};

struct Fault {
    fail: PlacementOperation,
    force_copy: bool,
    observed: Vec<PlacementOperation>,
    copy_destinations: Vec<PathBuf>,
}

impl PlacementOps for Fault {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        source: &Path,
        destination: &Path,
    ) -> Result<(), String> {
        self.observed.push(operation);
        if matches!(
            operation,
            PlacementOperation::CopyDirectory | PlacementOperation::CopyFile
        ) {
            self.copy_destinations.push(destination.to_path_buf());
        }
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

fn assert_incomplete_copy_is_recoverable(
    mods: &Path,
    fault: &Fault,
    error: &str,
    new_roots: &[PathBuf],
) {
    let destination = mods.join("fixture");
    assert!(
        fault
            .copy_destinations
            .iter()
            .all(|path| path.starts_with(&destination))
    );
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
    assert!(!fault.observed.contains(&PlacementOperation::Config));
    assert!(error.contains(&format!("final Mods destination={}", destination.display())));
    let staged = new_roots
        .iter()
        .find(|path| path.starts_with(mods.join(".bio-tmp")))
        .unwrap();
    assert_eq!(
        fs::read(staged.with_file_name("data.bin")).unwrap(),
        b"new data"
    );
    let mut namespace_jobs = fs::read_dir(mods.join(".bio-tmp")).unwrap();
    let retained = namespace_jobs.next().unwrap().unwrap().path();
    assert!(namespace_jobs.next().is_none());
    assert!(retained.join("retain").exists());
    assert!(!retained.join("prepared").exists());
}

fn assert_unchanged_placement_removed_staging(root: &Path, mods: &Path, error: &str) {
    assert!(!mods.join(".bio-tmp").exists(), "{error}");
    assert_eq!(
        fs::read(mods.join("fixture/fixture.tp2")).unwrap(),
        b"old tp2"
    );
    assert_eq!(
        fs::read(mods.join("fixture/data.bin")).unwrap(),
        b"old data"
    );
    assert_eq!(
        files_named(root, "fixture.tp2", b"new tp2"),
        [] as [PathBuf; 0]
    );
    let backups = fs::read_dir(root.join("backups"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(backups, [std::ffi::OsString::from("preexisting")]);
    assert!(error.contains("injected Backup"), "{error}");
    assert!(!error.contains("retained staging"), "{error}");
    assert!(!error.contains("recovery record"), "{error}");
    assert!(!error.contains(".bio-tmp"), "{error}");
}

fn assert_changed_placement_kept_recovery(root: &Path, mods: &Path, fault: &Fault, error: &str) {
    let operation = fault.fail;
    let old_roots = files_named(root, "fixture.tp2", b"old tp2");
    let new_roots = files_named(root, "fixture.tp2", b"new tp2");
    assert!(
        !old_roots.is_empty(),
        "old tree lost at {operation:?}: {error}"
    );
    assert!(
        !new_roots.is_empty(),
        "new tree lost at {operation:?}: {error}"
    );
    assert!(old_roots.iter().any(|path| {
        fs::read(path.parent().unwrap().join("data.bin")).is_ok_and(|bytes| bytes == b"old data")
    }));
    assert!(new_roots.iter().any(|path| {
        fs::read(path.parent().unwrap().join("data.bin")).is_ok_and(|bytes| bytes == b"new data")
    }));
    assert!(
        error.contains(&root.display().to_string()),
        "missing recovery root: {error}"
    );
    let destination = mods.join("fixture");
    if operation == PlacementOperation::CopyDirectory {
        assert_eq!(
            fault.copy_destinations.as_slice(),
            std::slice::from_ref(&destination)
        );
        assert!(!destination.exists());
    }
    if operation == PlacementOperation::CopyFile {
        assert_incomplete_copy_is_recoverable(mods, fault, error, &new_roots);
    }
    let _ = sweep_abandoned(mods).unwrap();
    for path in new_roots {
        assert!(path.exists(), "sweep deleted recoverable tree");
    }
}

#[test]
fn backup_copy_and_config_errors_preserve_complete_recoverable_trees() {
    for operation in [
        PlacementOperation::Backup,
        PlacementOperation::CopyDirectory,
        PlacementOperation::CopyFile,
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
                PlacementOperation::CopyDirectory | PlacementOperation::CopyFile
            ),
            observed: Vec::new(),
            copy_destinations: Vec::new(),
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
        if operation == PlacementOperation::Backup {
            assert_unchanged_placement_removed_staging(&fixture.root, &mods, &error);
        } else {
            assert_changed_placement_kept_recovery(&fixture.root, &mods, &fault, &error);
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
fn failed_rename_copies_directly_into_final_mod_folder() {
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
        copy_destinations: Vec::new(),
    };
    let (installed, _) =
        extract_one_archive_with_ops(&job(&fixture, &mods, &archive), false, &mut fault).unwrap();
    assert!(fault.observed.contains(&PlacementOperation::CopyFile));
    assert_eq!(fault.copy_destinations.first(), Some(&installed));
    assert!(
        fault
            .copy_destinations
            .iter()
            .all(|path| path.starts_with(&installed))
    );
    assert!(
        fault
            .copy_destinations
            .contains(&installed.join("nested/data.bin"))
    );
    assert_eq!(
        fs::read(installed.join("nested/data.bin")).unwrap(),
        b"complete"
    );
    assert!(!mods.join(".bio-tmp").exists());
    fixture.finish();
}

#[test]
fn only_a_confirmed_missing_destination_counts_as_untouched() {
    use std::io::{Error, ErrorKind};
    assert!(confirmed_absent(&Err(Error::from(ErrorKind::NotFound))));
    for kind in [ErrorKind::PermissionDenied, ErrorKind::Other] {
        assert!(!confirmed_absent(&Err(Error::from(kind))), "{kind:?}");
    }
    let present = std::fs::symlink_metadata(std::env::temp_dir());
    assert!(!confirmed_absent(&present));
}

#[test]
fn failed_rename_and_copy_keep_staging_only_once_the_destination_exists() {
    for operation in [
        PlacementOperation::CopyDirectory,
        PlacementOperation::CopyFile,
    ] {
        let fixture = Fixture::new("fresh-copy-fault");
        let mods = fixture.dir("mods");
        let archive = fixture.root.join("inert.zip");
        write_zip(
            &archive,
            &[
                ("fixture/fixture.tp2", b"new tp2"),
                ("fixture/data.bin", b"new data"),
            ],
        );
        let mut fault = Fault {
            fail: operation,
            force_copy: true,
            observed: Vec::new(),
            copy_destinations: Vec::new(),
        };
        let error =
            extract_one_archive_with_ops(&job(&fixture, &mods, &archive), false, &mut fault)
                .unwrap_err();
        assert!(
            error.contains(&format!("injected {operation:?}")),
            "{error}"
        );
        let destination = mods.join("fixture");
        if operation == PlacementOperation::CopyDirectory {
            assert!(!destination.exists());
            assert!(!mods.join(".bio-tmp").exists(), "{error}");
            assert!(error.contains("nothing changed on disk"), "{error}");
            assert!(!error.contains("; staging "), "{error}");
        } else {
            assert!(destination.exists());
            assert_eq!(fs::read_dir(mods.join(".bio-tmp")).unwrap().count(), 1);
            assert!(error.contains("; staging "), "{error}");
        }
        fixture.finish();
    }
}

struct ChangedCopyParent<'a> {
    fixture: &'a mut Fixture,
    unrelated: &'a Path,
}

impl PlacementOps for ChangedCopyParent<'_> {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        _source: &Path,
        destination: &Path,
    ) -> Result<(), String> {
        if operation == PlacementOperation::Rename {
            return Err("force direct copy".to_string());
        }
        if operation == PlacementOperation::CopyFile
            && destination
                .file_name()
                .is_some_and(|name| name == "data.bin")
        {
            fs::remove_dir(destination.parent().unwrap()).unwrap();
            self.fixture.alias("mods/fixture/nested", self.unrelated);
        }
        Ok(())
    }
}

#[test]
fn direct_copy_refuses_changed_member_parent_and_preserves_recovery() {
    let mut fixture = Fixture::new("copy-changed-parent");
    let mods = fixture.dir("mods");
    let unrelated = fixture.dir("unrelated");
    let untouched = fixture.file("unrelated/keep", b"unrelated");
    fixture.file("mods/fixture/fixture.tp2", b"old tp2");
    let archive = fixture.root.join("inert.zip");
    write_zip(
        &archive,
        &[
            ("fixture/fixture.tp2", b"new tp2"),
            ("fixture/nested/data.bin", b"new data"),
        ],
    );
    let extract_job = job(&fixture, &mods, &archive);
    let error = extract_one_archive_with_ops(
        &extract_job,
        false,
        &mut ChangedCopyParent {
            fixture: &mut fixture,
            unrelated: &unrelated,
        },
    )
    .unwrap_err();
    assert!(error.contains("refusing linked or non-directory final copy parent"));
    assert_eq!(fs::read(untouched).unwrap(), b"unrelated");
    assert!(!unrelated.join("data.bin").exists());
    let staged = files_named(&mods.join(".bio-tmp"), "data.bin", b"new data");
    assert_eq!(staged.len(), 1);
    assert_eq!(
        files_named(&fixture.root.join("backups"), "fixture.tp2", b"old tp2").len(),
        1
    );
    assert_eq!(sweep_abandoned(&mods).unwrap().removed, [] as [PathBuf; 0]);
    assert!(staged[0].is_file());
    fixture.finish();
}

struct OccupiedCopyDestination;

impl PlacementOps for OccupiedCopyDestination {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        _source: &Path,
        destination: &Path,
    ) -> Result<(), String> {
        match operation {
            PlacementOperation::Rename => Err("force direct copy".to_string()),
            PlacementOperation::CopyDirectory => {
                fs::create_dir(destination).unwrap();
                fs::write(destination.join("keep"), b"competing destination").unwrap();
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

#[test]
fn direct_copy_preserves_destination_that_appears_after_failed_rename() {
    let fixture = Fixture::new("copy-competing");
    let mods = fixture.dir("mods");
    let archive = fixture.root.join("inert.zip");
    write_zip(&archive, &[("fixture/fixture.tp2", b"new tp2")]);
    let extract_job = job(&fixture, &mods, &archive);
    let error = extract_one_archive_with_ops(&extract_job, false, &mut OccupiedCopyDestination)
        .unwrap_err();
    let destination = mods.join("fixture");
    assert!(error.contains("create final copy directory"));
    assert!(!destination.join("fixture.tp2").exists());
    assert_eq!(
        fs::read(destination.join("keep")).unwrap(),
        b"competing destination"
    );
    let staged = files_named(&mods.join(".bio-tmp"), "fixture.tp2", b"new tp2");
    assert_eq!(staged.len(), 1);
    assert_eq!(sweep_abandoned(&mods).unwrap().removed, [] as [PathBuf; 0]);
    assert!(staged[0].is_file());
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
    foreign: PathBuf,
    installed: PathBuf,
    backup: PathBuf,
}

impl ProtectedState {
    fn new(fixture: &Fixture) -> Self {
        let mods = fixture.dir("mods");
        let sibling = StagingJob::create(&mods, "live sibling", Path::new("inert.zip")).unwrap();
        fs::write(sibling.payload().join("keep"), b"live payload").unwrap();
        let lock = fixture.file(".bio-tmp.lock", b"legacy control bytes");
        let foreign = fixture.file("mods/.bio-tmp/foreign/keep", b"foreign namespace bytes");
        let installed = fixture.file("mods/installed/keep", b"installed bytes");
        let backup = fixture.file("backups/preexisting/keep", b"prior backup bytes");
        Self {
            mods,
            sibling,
            lock,
            foreign,
            installed,
            backup,
        }
    }

    fn assert_intact(&self) {
        assert_eq!(fs::read(&self.lock).unwrap(), b"legacy control bytes");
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
fn directory_aliases_and_legacy_file_hard_link_refuse_before_placement() {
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
        if self.operation == PlacementOperation::CopyDirectory
            && operation == PlacementOperation::Rename
        {
            return Err("force direct copy".to_string());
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
fn backup_rename_and_direct_copy_recheck_checkpoint_alias_swaps() {
    for operation in [
        PlacementOperation::Backup,
        PlacementOperation::Rename,
        PlacementOperation::CopyDirectory,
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
#[test]
fn mixed_case_existing_namespace_allows_direct_copy_from_owned_payload() {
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
    let mut fault = Fault {
        fail: PlacementOperation::Rename,
        force_copy: true,
        observed: Vec::new(),
        copy_destinations: Vec::new(),
    };
    let (installed, record) =
        extract_one_archive_with_ops(&extract_job, false, &mut fault).unwrap();
    state.assert_intact();
    assert_eq!(fault.copy_destinations.first(), Some(&installed));
    assert!(
        fault
            .copy_destinations
            .iter()
            .all(|path| path.starts_with(&installed))
    );
    assert!(
        fs::canonicalize(state.sibling.path())
            .unwrap()
            .components()
            .any(|part| part.as_os_str() == ".BIO-TMP")
    );
    let old = files_named(&fixture.root.join("backups"), "fixture.tp2", b"old tp2");
    assert_eq!(old.len(), 1);
    assert_eq!(
        fs::read(old[0].parent().unwrap().join("nested/data.bin")).unwrap(),
        b"old complete"
    );
    assert_eq!(installed, state.mods.join("fixture"));
    assert_eq!(fs::read(installed.join("fixture.tp2")).unwrap(), b"new tp2");
    assert_eq!(
        fs::read(installed.join("nested/data.bin")).unwrap(),
        b"new complete"
    );
    assert_eq!(record.source_ref.as_deref(), Some("fixture-version"));
    state.assert_wrapper_cleaned_own_job();
    state.finish();
    fixture.finish();
}

struct AppearingPromotionTarget;

impl PlacementOps for AppearingPromotionTarget {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        _source: &Path,
        destination: &Path,
    ) -> Result<(), String> {
        if operation == PlacementOperation::Rename {
            fs::create_dir(destination).unwrap();
            fs::write(destination.join("keep"), b"competing destination").unwrap();
        }
        Ok(())
    }
}

fn backup_entries(fixture: &Fixture) -> Vec<PathBuf> {
    fs::read_dir(fixture.root.join("backups")).map_or_else(
        |_| Vec::new(),
        |entries| entries.map(|entry| entry.unwrap().path()).collect(),
    )
}

#[test]
fn placement_failure_before_any_disk_change_removes_staging() {
    let fixture = Fixture::new("unchanged-placement");
    let mods = fixture.dir("mods");
    let archive = fixture.root.join("inert.zip");
    write_zip(&archive, &[("fixture/fixture.tp2", b"new tp2")]);
    let error = extract_one_archive_with_ops(
        &job(&fixture, &mods, &archive),
        false,
        &mut AppearingPromotionTarget,
    )
    .unwrap_err();
    assert!(error.contains("promotion target already exists"), "{error}");
    assert!(!error.contains("retained staging"), "{error}");
    assert!(!error.contains("recovery record"), "{error}");
    assert!(!error.contains(".bio-tmp"), "{error}");
    assert!(!mods.join(".bio-tmp").exists());
    assert_eq!(
        fs::read(mods.join("fixture/keep")).unwrap(),
        b"competing destination"
    );
    assert!(!mods.join("fixture/fixture.tp2").exists());
    assert_eq!(backup_entries(&fixture), [] as [PathBuf; 0]);
    fixture.finish();
}

#[test]
fn placement_failure_after_backup_keeps_staging_and_recovery() {
    let fixture = Fixture::new("changed-placement");
    let mods = fixture.dir("mods");
    fixture.file("mods/fixture/fixture.tp2", b"old tp2");
    let archive = fixture.root.join("inert.zip");
    write_zip(&archive, &[("fixture/fixture.tp2", b"new tp2")]);
    let mut extract_job = job(&fixture, &mods, &archive);
    extract_job.target_root = Some(mods.join("fixture"));
    let error = extract_one_archive_with_ops(&extract_job, false, &mut AppearingPromotionTarget)
        .unwrap_err();
    assert!(error.contains("promotion target already exists"), "{error}");
    assert!(error.contains("recovery record"), "{error}");
    let backups = backup_entries(&fixture);
    assert_eq!(backups.len(), 1);
    assert_eq!(
        fs::read(backups[0].join("fixture.tp2")).unwrap(),
        b"old tp2"
    );
    let jobs = fs::read_dir(mods.join(".bio-tmp"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(jobs.len(), 1);
    let staging_path = error
        .split("; staging ")
        .nth(1)
        .and_then(|rest| rest.split(": ").next())
        .unwrap_or_else(|| panic!("missing staging segment: {error}"));
    let job_tail = Path::new(".bio-tmp").join(jobs[0].file_name().unwrap());
    assert!(
        staging_path.ends_with(&job_tail.display().to_string()),
        "{error}"
    );
    assert!(jobs[0].join("retain").exists());
    let recovery = fs::read_to_string(jobs[0].join("recovery.txt")).unwrap();
    assert!(recovery.contains("completed backup"), "{recovery}");
    let staged = files_named(&jobs[0], "fixture.tp2", b"new tp2");
    assert_eq!(staged.len(), 1);
    assert_eq!(sweep_abandoned(&mods).unwrap().removed, [] as [PathBuf; 0]);
    assert!(staged[0].is_file());
    fixture.finish();
}

#[cfg(windows)]
struct LockedOldTree(Option<fs::File>);

#[cfg(windows)]
impl PlacementOps for LockedOldTree {
    fn checkpoint(
        &mut self,
        operation: PlacementOperation,
        source: &Path,
        _destination: &Path,
    ) -> Result<(), String> {
        use std::os::windows::fs::OpenOptionsExt;

        if operation == PlacementOperation::Backup {
            self.0 = Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(source.join("fixture.tp2"))
                    .unwrap(),
            );
        }
        Ok(())
    }
}

#[cfg(windows)]
#[test]
fn failed_backup_rename_removes_staging_and_keeps_old_tree() {
    let fixture = Fixture::new("locked-backup");
    let mods = fixture.dir("mods");
    fixture.file("mods/fixture/fixture.tp2", b"old tp2");
    fixture.file("mods/fixture/data.bin", b"old data");
    let archive = fixture.root.join("inert.zip");
    write_zip(&archive, &[("fixture/fixture.tp2", b"new tp2")]);
    let mut extract_job = job(&fixture, &mods, &archive);
    extract_job.target_root = Some(mods.join("fixture"));
    let mut locked = LockedOldTree(None);
    let error = extract_one_archive_with_ops(&extract_job, false, &mut locked).unwrap_err();
    assert!(locked.0.is_some());
    drop(locked);
    assert!(error.contains("backup mod"), "{error}");
    assert!(!error.contains("retained staging"), "{error}");
    assert!(!error.contains("recovery record"), "{error}");
    assert!(!error.contains(".bio-tmp"), "{error}");
    assert!(!mods.join(".bio-tmp").exists());
    assert_eq!(
        fs::read(mods.join("fixture/fixture.tp2")).unwrap(),
        b"old tp2"
    );
    assert_eq!(
        fs::read(mods.join("fixture/data.bin")).unwrap(),
        b"old data"
    );
    assert_eq!(
        backup_entries(&fixture)
            .iter()
            .filter(|path| path.join("fixture.tp2").exists())
            .count(),
        0
    );
    fixture.finish();
}
