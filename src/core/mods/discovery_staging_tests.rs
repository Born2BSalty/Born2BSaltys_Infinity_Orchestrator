use super::DiscoveryIndex;
use crate::mods::component::Component;
use crate::mods::discovery_fixture;

fn component(name: &str) -> Component {
    Component {
        name: name.to_string(),
        tp_file: format!("{name}.tp2"),
        lang: "0".to_string(),
        component: "0".to_string(),
        component_name: String::new(),
        sub_component: String::new(),
        version: String::new(),
        wlb_inputs: None,
    }
}

#[test]
fn installer_discovery_excludes_staging_states_case_variants_and_aliases() {
    let mut fixture = discovery_fixture("installer-scan");
    let staging = fixture.root.join(".bio-tmp");
    let staging_alias = fixture.alias("innocent-staging-alias", &staging);
    let ordinary = fixture.root.join("installed");
    let ordinary_alias = fixture.alias("ordinary-alias", &ordinary);
    let index = DiscoveryIndex::build(&fixture.root, 20).unwrap();
    assert!(index.find_folder(&component("installed")).is_some());
    let mut ordinary_component = component(".ordinary");
    ordinary_component.tp_file = "ordinary.tp2".to_string();
    assert!(index.find_folder(&ordinary_component).is_some());
    for name in ["active", "partial", "stale", "recovery", "foreign"] {
        assert!(index.find_folder(&component(name)).is_none(), "{name}");
    }
    let alias_index = DiscoveryIndex::build(&staging_alias, 20).unwrap();
    assert!(alias_index.find_folder(&component("active")).is_none());
    let linked_index = DiscoveryIndex::build(&ordinary_alias, 20).unwrap();
    let mut linked_component = component("ordinary-alias");
    linked_component.tp_file = "installed.tp2".to_string();
    assert!(linked_index.find_folder(&linked_component).is_some());
    let shallow = DiscoveryIndex::build(&fixture.root, 1).unwrap();
    assert!(shallow.find_folder(&component("installed")).is_none());
    fixture.finish();
}
