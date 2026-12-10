use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

impl Fixture {
    pub(crate) fn new(label: &str) -> Self {
        let mut fixture = Self {
            root: std::env::temp_dir().join(format!(
                "bio-staging-{label}-{}-{}",
                std::process::id(),
                FIXTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
            aliases: Vec::new(),
            owned: false,
        };
        fs::create_dir(&fixture.root).unwrap();
        fixture.owned = true;
        crate::platform_defaults::set_config_dir_override(Some(fixture.root.clone()));
        fixture
    }

    pub(crate) fn dir(&self, relative: &str) -> PathBuf {
        let path = self.root.join(relative);
        assert!(path.starts_with(&self.root));
        fs::create_dir_all(&path).unwrap();
        path
    }

    pub(crate) fn file(&self, relative: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.join(relative);
        assert!(path.starts_with(&self.root));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    pub(crate) fn alias(&mut self, relative: &str, target: &Path) -> PathBuf {
        assert!(target.starts_with(&self.root));
        let path = self.root.join(relative);
        assert!(path.starts_with(&self.root));
        self.aliases.push(path.clone());
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, &path).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(target, &path).is_err() {
            use std::os::windows::ffi::{OsStrExt, OsStringExt};

            let native_path = |value: &Path| {
                let units: Vec<_> = value
                    .as_os_str()
                    .encode_wide()
                    .map(|unit| {
                        if unit == u16::from(b'/') {
                            u16::from(b'\\')
                        } else {
                            unit
                        }
                    })
                    .collect();
                std::ffi::OsString::from_wide(&units)
            };
            let result = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(native_path(&path))
                .arg(native_path(target))
                .current_dir(&self.root)
                .output()
                .unwrap();
            assert!(result.status.success(), "junction: {result:?}");
        }
        path
    }

    fn remove(&mut self) -> std::io::Result<()> {
        crate::platform_defaults::clear_config_dir_override_if(&self.root);
        for alias in self.aliases.iter().rev() {
            if fs::symlink_metadata(alias).is_ok() {
                #[cfg(windows)]
                fs::remove_dir(alias)?;
                #[cfg(unix)]
                fs::remove_file(alias)?;
            }
        }
        if self.owned {
            fs::remove_dir_all(&self.root)?;
            self.owned = false;
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) {
        self.remove().unwrap();
        assert!(!self.root.exists());
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

use super::{
    Fixture, StagingJob, abandon, discovery_fixture, exclusive_job_path, should_scan_path,
    sweep_abandoned,
};
use std::io;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn owned_fixture_removes_normal_and_unwinding_outputs() {
    let fixture = Fixture::new("fixture-normal");
    let normal_path = fixture.root.clone();
    fixture.file("nested/output", b"normal");
    fixture.finish();
    assert!(!normal_path.exists());
    let mut unwound_path = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let fixture = Fixture::new("fixture-unwind");
        unwound_path = Some(fixture.root.clone());
        fixture.file("nested/output", b"unwind");
        panic!("controlled fixture unwind");
    }));
    assert!(result.is_err());
    assert!(!unwound_path.unwrap().exists());
}

#[test]
fn collision_never_reuses_foreign_owned_or_retained_candidates() {
    let fixture = Fixture::new("collision");
    let mods = fixture.dir("mods");
    let first = StagingJob::create_inner(
        &mods,
        "old",
        Path::new("old.zip"),
        ["j_000000000001".to_string()],
        |_| Ok(()),
    )
    .unwrap();
    let owned = abandon(first);
    let mut retained = StagingJob::create_inner(
        &mods,
        "recover",
        Path::new("old.zip"),
        ["j_000000000002".to_string()],
        |_| Ok(()),
    )
    .unwrap();
    retained.retain("recover old installation").unwrap();
    let retained_path = abandon(retained);
    let foreign = fixture.file("mods/.bio-tmp/j_000000000003/sentinel", b"foreign");
    let owned_marker = fs::read(owned.join("owner.json")).unwrap();
    let recovery_marker = fs::read(retained_path.join("retain")).unwrap();
    let job = StagingJob::create_inner(
        &mods,
        &"label".repeat(200),
        Path::new("new.zip"),
        (1..=4).map(|id| format!("j_{id:012x}")),
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(job.path().file_name().unwrap(), "j_000000000004");
    assert_eq!(job.path().file_name().unwrap().len(), 14);
    assert_eq!(fs::read(owned.join("owner.json")).unwrap(), owned_marker);
    assert_eq!(
        fs::read(retained_path.join("retain")).unwrap(),
        recovery_marker
    );
    assert_eq!(fs::read(foreign).unwrap(), b"foreign");
    job.finish().unwrap();
    let exhausted = StagingJob::create_inner(
        &mods,
        "exhausted",
        Path::new("a.zip"),
        std::iter::repeat_n("j_000000000001".to_string(), 65),
        |_| Ok(()),
    );
    assert!(exhausted.is_err());
    assert_eq!(fs::read(owned.join("owner.json")).unwrap(), owned_marker);
    fixture.finish();
}

#[test]
fn another_jobs_last_cleanup_does_not_prevent_exclusive_creation() {
    let fixture = Fixture::new("parent-race");
    let mods = fixture.dir("mods");
    let first = StagingJob::create_inner(
        &mods,
        "first",
        Path::new("a.zip"),
        ["j_000000000001".to_string()],
        |_| Ok(()),
    )
    .unwrap();
    let parent = first.path().parent().unwrap().to_path_buf();
    let candidates =
        std::iter::once("j_000000000001".to_string()).chain(std::iter::once_with(|| {
            first.finish().unwrap();
            assert!(!parent.exists());
            "j_000000000002".to_string()
        }));
    let created = exclusive_job_path(&parent, candidates).unwrap();
    let sibling = StagingJob::create(&mods, "sibling", Path::new("a.zip")).unwrap();
    assert_eq!(created.file_name().unwrap(), "j_000000000002");
    assert!(sweep_abandoned(&mods).unwrap().preserved.contains(&created));
    assert!(sibling.path().exists());
    fs::remove_dir(&created).unwrap();
    sibling.finish().unwrap();
    assert!(!parent.exists());
    fixture.finish();
}

#[test]
fn setup_error_and_unwind_remove_owned_job_and_preserve_sibling() {
    let fixture = Fixture::new("setup-lifecycle");
    let mods = fixture.dir("mods");
    let sentinel = fixture.file("mods/.bio-tmp/foreign/keep", b"untouched");
    let failed = StagingJob::create_inner(
        &mods,
        "failed",
        Path::new("a.zip"),
        ["j_000000000005".to_string()],
        |path| {
            fs::write(path.join("partial"), b"partial").unwrap();
            Err("injected setup failure".to_string())
        },
    );
    assert!(failed.err().unwrap().contains("injected setup failure"));
    assert!(!mods.join(".bio-tmp/j_000000000005").exists());
    let result = std::panic::catch_unwind(|| {
        let _ = StagingJob::create_inner(
            &mods,
            "panic",
            Path::new("a.zip"),
            ["j_000000000006".to_string()],
            |path| {
                fs::write(path.join("partial"), b"partial").unwrap();
                panic!("controlled staging setup unwind");
            },
        );
    });
    assert!(result.is_err());
    assert!(!mods.join(".bio-tmp/j_000000000006").exists());
    assert_eq!(fs::read(sentinel).unwrap(), b"untouched");
    fixture.finish();
}

#[test]
fn simultaneous_jobs_and_unwind_preserve_active_sibling() {
    let fixture = Fixture::new("siblings");
    let mods = fixture.dir("mods");
    let first = StagingJob::create(&mods, "first", Path::new("a.zip")).unwrap();
    let second = StagingJob::create(&mods, "second", Path::new("a.zip")).unwrap();
    let second_path = second.path().to_path_buf();
    assert_ne!(first.path(), second.path());
    first.finish().unwrap();
    assert!(second_path.exists());
    let unwind = std::panic::catch_unwind(|| {
        let job = StagingJob::create(&mods, "unwind", Path::new("a.zip")).unwrap();
        fs::write(job.payload().join("member"), b"payload").unwrap();
        panic!("controlled operation unwind");
    });
    assert!(unwind.is_err());
    assert_eq!(fs::read_dir(mods.join(".bio-tmp")).unwrap().count(), 1);
    second.finish().unwrap();
    assert!(!mods.join(".bio-tmp").exists());
    assert!(!mods.join(".bio-tmp.lock").exists());
    assert!(!fixture.root.join(".bio-tmp.lock").exists());
    fixture.finish();
}

#[test]
fn cleanup_failure_reports_exact_retained_path_without_deleting_siblings() {
    let fixture = Fixture::new("locked-cleanup");
    let mods = fixture.dir("mods");
    let sibling = fixture.file("mods/.bio-tmp/foreign/keep", b"keep");
    let job = StagingJob::create(&mods, "locked", Path::new("a.zip")).unwrap();
    let retained = job.path().to_path_buf();
    let locked = job.payload().join("locked-member");
    fs::write(&locked, b"locked").unwrap();
    let mut recovery = StagingJob::create(&mods, "recovery", Path::new("recover.zip")).unwrap();
    recovery.retain("backup must survive").unwrap();
    let recovery = abandon(recovery);
    let recovery_record = fs::read(recovery.join("recovery.txt")).unwrap();
    let owner = fs::read(retained.join("owner.json")).unwrap();
    let error = job
        .finish_with(|path, directory| {
            if path == locked {
                let report = sweep_abandoned(&mods).unwrap();
                assert_eq!(report.removed, [] as [PathBuf; 0]);
                assert!(report.preserved.contains(&retained));
                assert!(report.preserved.contains(&recovery));
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected sharing denial",
                ))
            } else if directory {
                fs::remove_dir(path)
            } else {
                fs::remove_file(path)
            }
        })
        .unwrap_err();
    assert_eq!(error.retained_path, retained);
    assert!(error.to_string().contains("injected sharing denial"));
    assert!(error.to_string().contains(&retained.display().to_string()));
    assert_eq!(fs::read(&sibling).unwrap(), b"keep");
    assert_eq!(fs::read(locked).unwrap(), b"locked");
    assert_eq!(fs::read(retained.join("owner.json")).unwrap(), owner);
    assert_eq!(
        fs::read(retained.join("lease")).unwrap(),
        b"BIO-STAGING-LEASE-1\n"
    );
    assert_eq!(
        sweep_abandoned(&mods).unwrap().removed.as_slice(),
        std::slice::from_ref(&retained)
    );
    assert!(!retained.exists());
    assert_eq!(fs::read(sibling).unwrap(), b"keep");
    assert_eq!(
        fs::read(recovery.join("recovery.txt")).unwrap(),
        recovery_record
    );
    fixture.finish();
}

#[test]
fn sweep_removes_only_proven_abandoned_disposable_jobs() {
    let fixture = Fixture::new("sweep");
    let mods = fixture.dir("mods");
    let live = StagingJob::create(&mods, "live", Path::new("a.zip")).unwrap();
    let live_path = live.path().to_path_buf();
    let stale = abandon(StagingJob::create(&mods, "stale", Path::new("a.zip")).unwrap());
    let mut recovery = StagingJob::create(&mods, "recovery", Path::new("a.zip")).unwrap();
    recovery.retain("backup must survive").unwrap();
    let recovery_path = abandon(recovery);
    let unknown = fixture.file("mods/.bio-tmp/j_000000000011/owner.json", b"{\"pid\":1}");
    let partial = fixture.file("mods/.bio-tmp/j_000000000012/partial", b"unknown");
    let foreign = fixture.file("mods/.bio-tmp/foreign/keep", b"foreign");
    let report = sweep_abandoned(&mods).unwrap();
    assert!(report.removed.contains(&stale));
    assert!(!stale.exists());
    for path in [&live_path, &recovery_path, &unknown, &partial, &foreign] {
        assert!(path.exists(), "must preserve {}", path.display());
    }
    assert_eq!(
        sweep_abandoned(&mods).unwrap().removed,
        [] as [std::path::PathBuf; 0]
    );
    live.finish().unwrap();
    fixture.finish();
}

#[test]
fn dropped_retention_lets_finish_remove_the_job() {
    let fixture = Fixture::new("drop-retention");
    let mods = fixture.dir("mods");
    let mut job = StagingJob::create(&mods, "unchanged", Path::new("a.zip")).unwrap();
    fs::write(job.payload().join("extracted"), b"copy").unwrap();
    job.retain("placement pending").unwrap();
    let path = job.path().to_path_buf();
    job.drop_retention().unwrap();
    assert!(!path.join("retain").exists());
    assert!(!path.join("recovery.txt").exists());
    assert_eq!(job.recovery_diagnostic(), "");
    job.finish().unwrap();
    assert!(!path.exists());
    assert!(!mods.join(".bio-tmp").exists());
    fixture.finish();
}

#[test]
fn jobs_and_sweeps_leave_legacy_locks_alone_and_do_not_create_unknown_roots() {
    let fixture = Fixture::new("missing-sweep");
    let missing = fixture.root.join("missing");
    assert_eq!(
        sweep_abandoned(&missing).unwrap().removed,
        [] as [std::path::PathBuf; 0]
    );
    assert!(!missing.exists());
    let mods = fixture.dir("mods");
    let profile_lock = fixture.file(".bio-tmp.lock", b"legacy profile bytes");
    let mods_lock = fixture.file("mods/.bio-tmp.lock", b"legacy Mods bytes");
    let live = StagingJob::create(&mods, "live", Path::new("a.zip")).unwrap();
    let stale = abandon(StagingJob::create(&mods, "stale", Path::new("a.zip")).unwrap());
    assert_eq!(sweep_abandoned(&mods).unwrap().removed, [stale]);
    live.finish().unwrap();
    assert_eq!(fs::read(profile_lock).unwrap(), b"legacy profile bytes");
    assert_eq!(fs::read(mods_lock).unwrap(), b"legacy Mods bytes");
    assert!(!mods.join(".bio-tmp").exists());
    fixture.finish();
}

#[test]
fn scanner_and_cleanup_reject_staging_aliases_and_linked_parent() {
    let mut fixture = discovery_fixture("aliases");
    let staging = fixture.root.join(".bio-tmp");
    let alias = fixture.alias("innocent", &staging);
    assert!(!should_scan_path(&alias));
    assert!(!should_scan_path(
        &alias.join("j_000000000001/p/active/active.tp2")
    ));
    assert!(!should_scan_path(&fixture.root.join(".BIO-TMP/partial")));
    let ordinary = fixture.root.join("installed");
    let legitimate = fixture.alias("legitimate", &ordinary);
    assert!(should_scan_path(&legitimate));
    let selected = fixture.dir("selected");
    let sentinel = fixture.file("target/keep", b"outside namespace");
    let target = fixture.root.join("target");
    fixture.alias("selected/.bio-tmp", &target);
    assert!(StagingJob::create(&selected, "blocked", Path::new("a.zip")).is_err());
    let _ = sweep_abandoned(&selected);
    assert_eq!(fs::read(sentinel).unwrap(), b"outside namespace");
    fixture.finish();
}

#[test]
fn cleanup_preserves_linked_descendant_target() {
    let mut fixture = Fixture::new("linked-descendant");
    let mods = fixture.dir("mods");
    let job = StagingJob::create(&mods, "linked", Path::new("a.zip")).unwrap();
    let path = job.path().to_path_buf();
    let target = fixture.dir("target");
    let sentinel = fixture.file("target/keep", b"keep");
    let relative = job
        .payload()
        .join("linked")
        .strip_prefix(fs::canonicalize(&fixture.root).unwrap())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    fixture.alias(&relative, &target);
    let diagnostic = job.finish().unwrap_err();
    assert_eq!(diagnostic.retained_path, path);
    assert_eq!(fs::read(sentinel).unwrap(), b"keep");
    fixture.finish();
}

struct ChildOwner(Option<Child>);

impl ChildOwner {
    fn wait(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            let child = self.0.as_mut().unwrap();
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "child status {status}");
                self.0 = None;
                return;
            }
            assert!(Instant::now() < deadline, "child exit deadline exceeded");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for ChildOwner {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[test]
fn independent_process_lease_blocks_sweep_until_owner_exits() {
    let fixture = Fixture::new("process-owner");
    let mods = fixture.dir("mods");
    let ready = fixture.root.join("ready");
    let release = fixture.root.join("release");
    let mut child = ChildOwner(None);
    let filter = format!(
        "{}::child_process_lease_helper",
        module_path!().split_once("::").unwrap().1
    );
    child.0 = Some(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &filter, "--nocapture"])
            .env("BIO_STAGING_CHILD_ROOT", &mods)
            .env("BIO_STAGING_CHILD_READY", &ready)
            .env("BIO_STAGING_CHILD_RELEASE", &release)
            .current_dir(&fixture.root)
            .stdin(Stdio::null())
            .stdout(Stdio::from(
                fs::File::create(fixture.root.join("child.stdout")).unwrap(),
            ))
            .stderr(Stdio::from(
                fs::File::create(fixture.root.join("child.stderr")).unwrap(),
            ))
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ready.exists() {
        assert!(
            child.0.as_mut().unwrap().try_wait().unwrap().is_none(),
            "child exited before readiness"
        );
        assert!(
            Instant::now() < deadline,
            "child readiness deadline exceeded"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let job_path = PathBuf::from(fs::read_to_string(&ready).unwrap());
    assert!(job_path.starts_with(fs::canonicalize(&mods).unwrap()));
    assert!(job_path.exists());
    assert_eq!(
        sweep_abandoned(&mods).unwrap().removed,
        [] as [std::path::PathBuf; 0]
    );
    assert!(job_path.exists());
    fs::write(&release, b"release").unwrap();
    child.wait(Duration::from_secs(15));
    assert!(sweep_abandoned(&mods).unwrap().removed.contains(&job_path));
    assert!(!job_path.exists());
    drop(child);
    fixture.finish();
}

#[test]
fn child_process_lease_helper() {
    let Some(root) = std::env::var_os("BIO_STAGING_CHILD_ROOT") else {
        return;
    };
    let ready = PathBuf::from(std::env::var_os("BIO_STAGING_CHILD_READY").unwrap());
    let release = PathBuf::from(std::env::var_os("BIO_STAGING_CHILD_RELEASE").unwrap());
    let root = PathBuf::from(root);
    assert!(
        ready
            .parent()
            .is_some_and(|parent| root.starts_with(parent))
    );
    assert_eq!(ready.parent(), release.parent());
    let job = StagingJob::create(&root, "independent-child", Path::new("fixture.zip")).unwrap();
    fs::write(&ready, job.path().to_string_lossy().as_bytes()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !release.exists() {
        assert!(
            Instant::now() < deadline,
            "parent release deadline exceeded"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::mem::forget(job);
}
