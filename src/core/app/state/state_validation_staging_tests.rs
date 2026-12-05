use super::has_tp2_within_depth;
use crate::mods::Fixture;

#[test]
fn validation_does_not_accept_staging_tp2s_or_aliased_staging_roots() {
    let mut fixture = Fixture::new("validation-scan");
    fixture.file(".BIO-TMP/partial/mod/mod.tp2", b"hidden");
    fixture.file(".bio-tmp/j_000000000001/p/mod/mod.tp2", b"hidden");
    assert!(!has_tp2_within_depth(&fixture.root, 20));
    assert!(!has_tp2_within_depth(&fixture.root.join(".BIO-TMP"), 20));
    let target = fixture.root.join(".bio-tmp");
    let alias = fixture.alias("root-alias", &target);
    assert!(!has_tp2_within_depth(&alias, 20));
    fixture.file(".ordinary/ordinary.tp2", b"valid");
    assert!(has_tp2_within_depth(&fixture.root, 1));
    assert!(!has_tp2_within_depth(&fixture.root, 0));
    fixture.finish();
}
