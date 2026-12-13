use super::scan_local_sources;
use crate::app::mod_downloads::ModDownloadSource;
use crate::mods::discovery_fixture;

#[test]
fn catalog_presence_ignores_staging_states_even_when_sources_declare_aliases() {
    let mut fixture = discovery_fixture("catalog-scan");
    let sources = [
        "installed",
        "active",
        "partial",
        "stale",
        "recovery",
        "foreign",
        "ordinary",
    ]
    .map(|name| {
        (
            name.to_string(),
            vec![ModDownloadSource {
                name: name.to_string(),
                tp2: format!("absent-{name}"),
                aliases: vec![name.to_string()],
                ..ModDownloadSource::default()
            }],
        )
    });
    let results = scan_local_sources(&fixture.root, &sources);
    assert!(matches!(
        results.get("installed"),
        Some(super::LocalPresence::Found(_))
    ));
    assert!(matches!(
        results.get("ordinary"),
        Some(super::LocalPresence::Found(_))
    ));
    for name in ["active", "partial", "stale", "recovery", "foreign"] {
        assert_eq!(results.get(name), Some(&super::LocalPresence::NotFound));
    }
    let target = fixture.root.join(".bio-tmp");
    let alias = fixture.alias("catalog-root-alias", &target);
    let aliased = scan_local_sources(&alias, &sources);
    assert!(
        aliased
            .values()
            .all(|value| matches!(value, super::LocalPresence::NotFound))
    );
    fixture.finish();
}
