// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::app::compat_logic::apply_step2_compat_rules_with_load;
use crate::app::compat_predicate_constraints::ConstraintMetadata;
use crate::app::compat_rules::CompatRulesLoad;
use crate::app::controller::step3_sync::build_step3_items;
use crate::app::state::{Step1State, Step2ComponentState, Step2ModState};

use super::load_component_deprecated_hits_uncached;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "bio-deprecated-scan-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create unique fixture directory");
        Self(path)
    }

    fn path(&self, name: &str) -> String {
        self.0
            .join(name)
            .to_str()
            .expect("UTF-8 fixture path")
            .to_owned()
    }

    fn write(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.path(name);
        fs::write(&path, bytes).expect("write fixture");
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn finds_the_first_component_in_utf8_with_or_without_a_bom() {
    let fixture = Fixture::new();
    let text = "BEGIN ~Café~ DESIGNATED 60 DEPRECATED ~Replace café~\r\n";
    for (name, bytes) in [
        ("utf8.tp2", text.as_bytes().to_vec()),
        (
            "bom.tp2",
            [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
        ),
    ] {
        let path = fixture.write(name, &bytes);
        let hits = load_component_deprecated_hits_uncached(&path);
        assert_eq!(hits.len(), 1);
        let hit = &hits["60"];
        assert_eq!(hit.source, path);
        assert_eq!(hit.raw_evidence, "DEPRECATED ~Replace café~");
        assert_eq!(hit.message, "Replace café");
    }
}

#[test]
fn produces_no_hits_for_an_ordinary_component_or_unreadable_input() {
    let fixture = Fixture::new();
    let ordinary = fixture.write("ordinary.tp2", b"BEGIN ~Ordinary~ DESIGNATED 60\n");
    let mut invalid_utf16 = vec![0xff, 0xfe];
    invalid_utf16.extend(
        "BEGIN ~Outdated~ DESIGNATED 60 DEPRECATED ~Old~\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    invalid_utf16.push(0x41);
    let malformed = fixture.write("malformed.tp2", &invalid_utf16);
    for path in [
        ordinary,
        fixture.path("missing.tp2"),
        fixture.path(""),
        malformed,
    ] {
        assert!(
            load_component_deprecated_hits_uncached(&path).is_empty(),
            "{path}"
        );
    }
}

#[test]
fn deselects_only_the_deprecated_component_in_a_legacy_tp2() {
    let fixture = Fixture::new();
    let path = fixture.write(
        "synthetic.tp2",
        b"BEGIN ~Available~ DESIGNATED 60\n  // DEPRECATED ~Comment~\n  PRINT ~DEPRECATED component text~\n\
          BEGIN ~Outdated~ DESIGNATED 70\n  DEPRECATED ~It\x92s outdated~\n\
          BEGIN ~Also available~ DESIGNATED 80\n",
    );
    let mut mods = [Step2ModState {
        name: "Synthetic".to_owned(),
        tp_file: "setup-synthetic.tp2".to_owned(),
        tp2_path: path.clone(),
        readme_path: None,
        ini_path: None,
        web_url: None,
        package_marker: None,
        latest_checked_version: None,
        update_locked: false,
        mod_prompt_summary: None,
        mod_prompt_events: Vec::new(),
        checked: true,
        hidden_components: Vec::new(),
        components: ["60", "70", "80"]
            .into_iter()
            .enumerate()
            .map(|(order, id)| Step2ComponentState {
                component_id: id.to_owned(),
                label: id.to_owned(),
                weidu_group: None,
                collapsible_group: None,
                collapsible_group_is_umbrella: false,
                collapsible_group_combinable: false,
                raw_line: String::new(),
                prompt_summary: None,
                prompt_events: Vec::new(),
                is_meta_mode_component: false,
                disabled: false,
                compat_kind: None,
                compat_source: None,
                compat_related_mod: None,
                compat_related_component: None,
                compat_graph: None,
                compat_evidence: None,
                disabled_reason: None,
                checked: true,
                selected_order: Some(order),
            })
            .collect(),
    }];
    let before = mods[0].components.clone();
    let diagnostic = apply_step2_compat_rules_with_load(
        &Step1State::default(),
        &mut mods,
        &mut [],
        &ConstraintMetadata::default(),
        CompatRulesLoad {
            rules: Vec::new(),
            error: None,
        },
    );

    assert_eq!(diagnostic, None);
    assert_eq!(mods[0].components[0], before[0]);
    assert_eq!(mods[0].components[2], before[2]);
    let deprecated = &mods[0].components[1];
    assert!(deprecated.disabled);
    assert!(!deprecated.checked);
    assert_eq!(deprecated.selected_order, None);
    assert_eq!(deprecated.compat_kind.as_deref(), Some("deprecated"));
    assert_eq!(deprecated.compat_source.as_deref(), Some(path.as_str()));
    assert_eq!(
        deprecated.compat_graph.as_deref(),
        Some("synthetic #70 deprecated")
    );
    assert_eq!(
        deprecated.compat_evidence.as_deref(),
        Some("DEPRECATED ~It\u{92}s outdated~")
    );
    assert_eq!(
        deprecated.disabled_reason.as_deref(),
        Some("It\u{92}s outdated")
    );

    let step3 = build_step3_items(&mods);
    let children: Vec<_> = step3
        .iter()
        .filter(|item| !item.is_parent)
        .map(|item| item.component_id.as_str())
        .collect();
    assert_eq!(children, ["60", "80"]);
}
