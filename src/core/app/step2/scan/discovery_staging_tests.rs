use super::group_tp2s;
use crate::mods::discovery_fixture;

#[test]
fn step2_scan_prunes_all_staging_states_and_preserves_ordinary_dot_folders() {
    let fixture = discovery_fixture("step2-scan");
    let grouped = group_tp2s(&fixture.root, 20).unwrap();
    let paths = grouped
        .iter()
        .flat_map(|(_, paths)| paths)
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 2);
    assert!(
        paths
            .iter()
            .any(|path| path.ends_with("installed/installed.tp2"))
    );
    assert!(
        paths
            .iter()
            .any(|path| path.ends_with(".ordinary/ordinary.tp2"))
    );
    assert_eq!(
        group_tp2s(&fixture.root.join(".bio-tmp"), 20).unwrap(),
        [] as [(String, Vec<std::path::PathBuf>); 0]
    );
    assert_eq!(
        group_tp2s(&fixture.root, 1).unwrap(),
        [] as [(String, Vec<std::path::PathBuf>); 0]
    );
    fixture.finish();
}

#[test]
fn step2_scan_root_alias_into_staging_is_empty() {
    let mut fixture = discovery_fixture("step2-alias");
    let target = fixture.root.join(".bio-tmp");
    let alias = fixture.alias("ordinary-looking-root", &target);
    assert_eq!(
        group_tp2s(&alias, 20).unwrap(),
        [] as [(String, Vec<std::path::PathBuf>); 0]
    );
    fixture.finish();
}
