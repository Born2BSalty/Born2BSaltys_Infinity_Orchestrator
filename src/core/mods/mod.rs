// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

pub mod component;
pub mod discovery;
include!("extraction_staging.rs");
pub mod log_file;

#[cfg(test)]
pub(crate) struct Fixture {
    pub(crate) root: PathBuf,
    aliases: Vec<PathBuf>,
    owned: bool,
}

#[cfg(test)]
pub(crate) fn discovery_fixture(label: &str) -> Fixture {
    let fixture = Fixture::new(label);
    fixture.file("installed/installed.tp2", b"installed");
    fixture.file(".ordinary/ordinary.tp2", b"ordinary");
    for relative in [
        ".bio-tmp/j_000000000001/p/active/active.tp2",
        ".BIO-TMP/partial/partial.tp2",
        ".bio-tmp/j_000000000002/p/stale/stale.tp2",
        ".bio-tmp/j_000000000003/p/recovery/recovery.tp2",
        ".bio-tmp/foreign/foreign.tp2",
    ] {
        fixture.file(relative, b"hidden");
    }
    fixture
}

#[cfg(test)]
pub(crate) fn abandon(mut job: StagingJob) -> PathBuf {
    let path = job.path().to_path_buf();
    drop(job.lease.take());
    job.finished = true;
    drop(job);
    path
}
