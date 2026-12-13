use super::{bootstrap_staging_roots, prepare_bootstrap_staging};
use crate::app::state::Step1State;
use crate::mods::{Fixture, StagingJob, abandon, sweep_abandoned};
use std::path::Path;

#[test]
fn bootstrap_hook_scrubs_then_sweeps_only_distinct_resolved_roots() {
    let fixture = Fixture::new("bootstrap-roots");
    let current = fixture.dir("current");
    let global = fixture.dir("global");
    let unrelated = fixture.dir("unrelated");
    let make =
        |root: &Path| abandon(StagingJob::create(root, "stale", Path::new("inert.zip")).unwrap());
    let current_job = make(&current);
    let global_job = make(&global);
    let unrelated_job = make(&unrelated);
    let mut state = Step1State {
        mods_folder: current.to_string_lossy().into_owned(),
        global_mods_folder: global.to_string_lossy().into_owned(),
        bio_full_debug: true,
        tick_dev_enabled: true,
        log_raw_output_dev: true,
        ..Step1State::default()
    };
    let mut swept = Vec::new();
    prepare_bootstrap_staging(&mut state, false, |roots| {
        for root in roots {
            sweep_abandoned(&root).unwrap();
            swept.push(root);
        }
    });
    assert!(!state.bio_full_debug);
    assert!(!state.tick_dev_enabled);
    assert!(!state.log_raw_output_dev);
    assert_eq!(swept.len(), 2);
    assert!(swept.contains(&current));
    assert!(swept.contains(&global));
    assert!(!current_job.exists());
    assert!(!global_job.exists());
    assert!(unrelated_job.exists());
    state.global_mods_folder.clone_from(&state.mods_folder);
    assert_eq!(bootstrap_staging_roots(&state), vec![current]);
    state.mods_folder = " ".to_string();
    state.global_mods_folder.clear();
    assert_eq!(
        bootstrap_staging_roots(&state),
        [] as [std::path::PathBuf; 0]
    );
    fixture.finish();
}

#[test]
fn bootstrap_dev_mode_preserves_dev_flags_and_no_roots_allocate_nothing() {
    let mut state = Step1State {
        bio_full_debug: true,
        tick_dev_enabled: true,
        log_raw_output_dev: true,
        ..Step1State::default()
    };
    let mut called = false;
    prepare_bootstrap_staging(&mut state, true, |roots| {
        assert_eq!(roots, [] as [std::path::PathBuf; 0]);
        called = true;
    });
    assert!(called);
    assert!(state.bio_full_debug && state.tick_dev_enabled && state.log_raw_output_dev);
}
