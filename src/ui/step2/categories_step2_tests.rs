// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use super::categories_step2::CategoryIndex;
use super::list_pane_step2::render_list_pane_with_categories;
use super::service_list_ops_step2::select_visible_in_category;
use crate::app::mod_display_name::{display_mod_names, set_display_mod_names};
use crate::app::mod_downloads::{ModDownloadsLoad, load_mod_download_sources_from_texts};
use crate::app::state::{Step2ComponentState, Step2ModState, Step2Selection, WizardState};
use crate::ui::shared::redesign_tokens::ThemePalette;
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use std::fmt::Write;

fn component(id: &str, label: &str) -> Step2ComponentState {
    Step2ComponentState {
        component_id: id.to_string(),
        label: label.to_string(),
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
        checked: false,
        selected_order: None,
    }
}

fn mod_state(name: &str, tp2: &str, labels: &[&str]) -> Step2ModState {
    Step2ModState {
        name: name.to_string(),
        tp_file: format!("{tp2}.tp2"),
        tp2_path: String::new(),
        readme_path: None,
        ini_path: None,
        web_url: None,
        package_marker: None,
        latest_checked_version: None,
        update_locked: false,
        mod_prompt_summary: None,
        mod_prompt_events: Vec::new(),
        checked: false,
        hidden_components: Vec::new(),
        components: labels
            .iter()
            .enumerate()
            .map(|(index, label)| component(&index.to_string(), label))
            .collect(),
    }
}

fn metadata() -> ModDownloadsLoad {
    let loaded = load_mod_download_sources_from_texts(
        r#"
[[mods]]
tp2 = "alpha"
aliases = ["alpha-alias"]
categories = [" Graphics ", "graphics", "Tools", ""]
[[mods.sources]]
id = "main"
url = "https://example.test/alpha.zip"
[[mods.sources]]
id = "mirror"
url = "https://example.test/alpha-mirror.zip"
[[mods]]
tp2 = "beta"
categories = ["Tools"]
[[mods]]
tp2 = "cleared"
categories = ["Old"]
[[mods]]
tp2 = "gamma"
categories = ["Second game"]
"#,
        r#"
[[mods]]
tp2 = "cleared"
categories = []
[[mods]]
tp2 = "orphan"
categories = ["Tools"]
"#,
        r#"
[[mods]]
tp2 = "beta"
categories = ["Quests"]
"#,
    );
    assert_eq!(loaded.error, None);
    loaded
}

fn rows(index: &CategoryIndex) -> Vec<(&str, usize)> {
    index
        .rows()
        .iter()
        .map(|row| (row.key.as_str(), row.count))
        .collect()
}

#[test]
fn effective_categories_handle_overrides_aliases_and_multiple_sources() {
    let mods = vec![
        mod_state("Alpha", "ALPHA-ALIAS", &["One"]),
        mod_state("Beta", "beta", &["One"]),
        mod_state("Cleared", "cleared", &["One"]),
        mod_state("Orphan", "orphan", &["One"]),
        mod_state("Unknown", "unknown", &["One"]),
    ];
    let loaded = metadata();
    let index = CategoryIndex::from_load(&mods, &loaded);
    assert_eq!(index.all_count(), 5);
    assert_eq!(rows(&index), [("graphics", 1), ("quests", 1), ("tools", 2)]);
    assert!(index.matches("ALPHA-ALIAS.tp2", Some("graphics")));
    assert!(index.matches("ALPHA-ALIAS.tp2", Some("tools")));
    assert!(index.matches("orphan.tp2", Some("tools")));
    assert!(!index.matches("beta.tp2", Some("tools")));
    assert!(!index.matches("cleared.tp2", Some("old")));
    assert!(index.matches("unknown.tp2", None));
    assert!(index.rows().iter().all(|row| row.label == row.label.trim()));
    let second = CategoryIndex::from_load(&[mod_state("Gamma", "gamma", &["One"])], &loaded);
    assert_eq!(rows(&second), [("second game", 1)]);
    assert_eq!(second.all_count(), 1);
}

#[test]
fn authored_all_category_has_a_separate_identity_from_all_mods() {
    let loaded = load_mod_download_sources_from_texts(
        "[[mods]]\ntp2 = 'alpha'\ncategories = ['All']",
        "",
        "",
    );
    let mods = vec![
        mod_state("Alpha", "alpha", &["One"]),
        mod_state("Beta", "beta", &["One"]),
    ];
    let index = CategoryIndex::from_load(&mods, &loaded);
    assert_eq!(index.all_count(), 2);
    assert_eq!(rows(&index), [("all", 1)]);
    assert!(index.matches("beta.tp2", None));
    assert!(!index.matches("beta.tp2", Some("all")));
}

#[test]
fn category_select_visible_respects_component_search_and_preserves_hidden_order() {
    let mut mods = vec![
        mod_state(
            "Alpha",
            "alpha",
            &["Portrait package", "Shared option", "Shared disabled"],
        ),
        mod_state("Beta", "beta", &["Shared option"]),
    ];
    mods[0].components[2].disabled = true;
    mods[1].components[0].checked = true;
    mods[1].components[0].selected_order = Some(3);
    mods[1].checked = true;
    let hidden_before = mods[1].clone();
    let index = CategoryIndex::from_load(&mods, &metadata());
    let mut next_order = 8;
    select_visible_in_category(
        &mut mods,
        "shared",
        &mut next_order,
        &index,
        Some("graphics"),
    );
    assert!(!mods[0].components[0].checked);
    assert!(mods[0].components[1].checked);
    assert_eq!(mods[0].components[1].selected_order, Some(8));
    assert!(!mods[0].components[2].checked);
    assert_eq!(next_order, 9);
    assert_eq!(mods[1], hidden_before);
}

struct NamingMode(bool);

impl NamingMode {
    fn new(show_names: bool) -> Self {
        let guard = Self(display_mod_names());
        set_display_mod_names(show_names);
        guard
    }
}

impl Drop for NamingMode {
    fn drop(&mut self) {
        set_display_mod_names(self.0);
    }
}

struct Scene {
    _name_mode: NamingMode,
    state: WizardState,
    metadata: ModDownloadsLoad,
    palette: ThemePalette,
}

fn scene_state() -> WizardState {
    let mut state = WizardState::default();
    state.step1.game_install = "BGEE".to_string();
    state.step2.active_game_tab = "BGEE".to_string();
    state.step2.categories.open = true;
    state.step2.bgee_mods = vec![
        mod_state("Alpha", "alpha", &["Portrait package", "Shared option"]),
        mod_state("Beta", "beta", &["Quest component", "Shared option"]),
    ];
    state.step2.bgee_mods[0].components[1].checked = true;
    state.step2.bgee_mods[0].components[1].selected_order = Some(7);
    state.step2.bgee_mods[1].components[0].checked = true;
    state.step2.bgee_mods[1].components[0].selected_order = Some(3);
    state.step2.bg2ee_mods = vec![mod_state("Gamma", "gamma", &["Second option"])];
    state.step2.next_selection_order = 8;
    state.step2.selected = Some(Step2Selection::Mod {
        game_tab: "BGEE".to_string(),
        tp_file: "beta.tp2".to_string(),
    });
    state.step2.collapse_default_open = true;
    state
}

fn scene(
    size: egui::Vec2,
    palette: ThemePalette,
    state: WizardState,
    metadata: ModDownloadsLoad,
) -> Harness<'static, Scene> {
    let name_mode = NamingMode::new(false);
    let mut fonts_ready = false;
    Harness::builder()
        .with_size(size)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_ui_state(
            move |root_ui, scene| {
                let ctx = &root_ui.ctx().clone();
                if !fonts_ready {
                    crate::ui::shared::redesign_fonts::install_redesign_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                ctx.set_visuals(crate::ui::shared::redesign_visuals::build_for(
                    scene.palette,
                ));
                root_ui.set_style(ctx.global_style());
                egui::CentralPanel::default().show(root_ui, |ui| {
                    ui.heading("Step 2 — Scan and Select");
                    let rect = ui.available_rect_before_wrap();
                    let mods = if scene.state.step2.active_game_tab == "BG2EE" {
                        &scene.state.step2.bg2ee_mods
                    } else {
                        &scene.state.step2.bgee_mods
                    };
                    let categories = CategoryIndex::from_load(mods, &scene.metadata);
                    render_list_pane_with_categories(
                        ui,
                        &mut scene.state,
                        &mut None,
                        rect,
                        &mut false,
                        scene.palette,
                        &categories,
                    );
                });
            },
            Scene {
                _name_mode: name_mode,
                state,
                metadata,
                palette,
            },
        )
}

fn shape_label(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
    match shape {
        egui::Shape::Text(text) if text.galley.text() == label => {
            Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
        }
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| shape_label(shape, label)),
        _ => None,
    }
}

fn label_rect(harness: &Harness<'_, Scene>, label: &str) -> Option<egui::Rect> {
    harness.output().shapes.iter().find_map(|shape| {
        shape_label(&shape.shape, label).filter(|rect| rect.intersects(shape.clip_rect))
    })
}

fn click(harness: &mut Harness<'_, Scene>, label: &str) {
    harness.get_by_label(label).click();
    harness.run();
}

fn expansion_id(state: &WizardState) -> egui::Id {
    let mods = &state.step2.bgee_mods;
    egui::Id::unique((
        "mod_header",
        state.step2.collapse_epoch,
        &mods[0].tp_file,
        &mods[0].name,
        &mods[0].tp2_path,
    ))
}

#[test]
fn real_sidebar_filters_and_collapse_preserves_checks_order_search_and_expansion() {
    let mut harness = scene(
        egui::vec2(900.0, 560.0),
        ThemePalette::Dark,
        scene_state(),
        metadata(),
    );
    let mods_before = harness.state().state.step2.bgee_mods.clone();
    let selection_before = harness.state().state.step2.selected.clone();
    let header_id = expansion_id(&harness.state().state);
    let mut expansion = egui::collapsing_header::CollapsingState::load_with_default_open(
        &harness.ctx,
        header_id,
        true,
    );
    expansion.set_open(false);
    expansion.store(&harness.ctx);
    harness.run();
    click(&mut harness, "Graphics");
    assert_eq!(
        harness.state().state.step2.categories.filter.as_deref(),
        Some("graphics")
    );
    assert!(label_rect(&harness, "alpha (1/2)").is_some());
    assert!(label_rect(&harness, "beta (1/2)").is_none());
    harness.state_mut().state.step2.search_query = "quest".to_string();
    harness.run();
    assert!(label_rect(&harness, "alpha (1/2)").is_none());
    assert!(label_rect(&harness, "beta (1/2)").is_none());
    click(&mut harness, "Hide categories");
    assert!(!harness.state().state.step2.categories.open);
    assert_eq!(harness.state().state.step2.categories.filter, None);
    assert!(label_rect(&harness, "beta (1/2)").is_some());
    assert_eq!(harness.state().state.step2.search_query, "quest");
    click(&mut harness, "Show categories");
    assert!(harness.state().state.step2.categories.open);
    assert_eq!(harness.state().state.step2.categories.filter, None);
    assert_eq!(harness.state().state.step2.bgee_mods, mods_before);
    assert_eq!(harness.state().state.step2.next_selection_order, 8);
    assert_eq!(harness.state().state.step2.selected, selection_before);
    let expansion =
        egui::collapsing_header::CollapsingState::load(&harness.ctx, header_id).unwrap();
    assert!(!expansion.is_open());
}

#[test]
fn real_sidebar_intersects_component_search_and_resets_stale_game_category() {
    let mut harness = scene(
        egui::vec2(900.0, 560.0),
        ThemePalette::Dark,
        scene_state(),
        metadata(),
    );
    click(&mut harness, "Graphics");
    harness.state_mut().state.step2.search_query = "portrait".to_string();
    harness.run();
    assert!(label_rect(&harness, "alpha (1/2)").is_some());
    assert!(label_rect(&harness, "beta (1/2)").is_none());
    harness.state_mut().state.step2.active_game_tab = "BG2EE".to_string();
    harness.state_mut().state.step2.search_query.clear();
    harness.run();
    assert_eq!(harness.state().state.step2.categories.filter, None);
    assert!(label_rect(&harness, "gamma (0/1)").is_some());
    assert!(label_rect(&harness, "Graphics").is_none());
    assert!(label_rect(&harness, "Second game").is_some());
    click(&mut harness, "Second game");
    let state = &mut harness.state_mut().state;
    let index = CategoryIndex::from_load(&state.step2.bg2ee_mods, &metadata());
    select_visible_in_category(
        super::state_step2::active_mods_mut(&mut state.step2),
        "second",
        &mut 8,
        &index,
        Some("second game"),
    );
    assert!(harness.state().state.step2.bg2ee_mods[0].components[0].checked);
    assert!(!harness.state().state.step2.bgee_mods[0].components[0].checked);
}

fn wheel(harness: &mut Harness<'_, Scene>, pos: egui::Pos2) {
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            delta: egui::vec2(0.0, -90.0),
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    harness.run();
}

#[test]
fn categories_and_mod_tree_scroll_independently_inside_the_pane() {
    let mut state = scene_state();
    let mut text = String::new();
    state.step2.bgee_mods.clear();
    state.step2.collapse_default_open = false;
    for index in 0..50 {
        let tp2 = format!("mod{index:02}");
        state
            .step2
            .bgee_mods
            .push(mod_state(&format!("Mod {index:02}"), &tp2, &["One"]));
        writeln!(
            text,
            "[[mods]]\ntp2 = '{tp2}'\ncategories = ['Category {index:02}']"
        )
        .unwrap();
    }
    let loaded = load_mod_download_sources_from_texts(&text, "", "");
    let mut harness = scene(egui::vec2(900.0, 560.0), ThemePalette::Dark, state, loaded);
    let category_before = label_rect(&harness, "Category 08").unwrap();
    let mod_before = label_rect(&harness, "mod08 (0/1)").unwrap();
    let category_pos = label_rect(&harness, "Category 02").unwrap().center();
    wheel(&mut harness, category_pos);
    let category_after = label_rect(&harness, "Category 08").unwrap();
    let mod_after = label_rect(&harness, "mod08 (0/1)").unwrap();
    assert!(category_after.top() < category_before.top() - 10.0);
    assert!((mod_after.top() - mod_before.top()).abs() < 1.0);
    wheel(&mut harness, mod_after.center());
    let category_final = label_rect(&harness, "Category 08").unwrap();
    let mod_final = label_rect(&harness, "mod08 (0/1)").unwrap();
    assert!(mod_final.top() < mod_after.top() - 10.0);
    assert!((category_final.top() - category_after.top()).abs() < 1.0);
    assert!(label_rect(&harness, "Categories").unwrap().top() >= 0.0);
}

#[test]
fn implemented_categories_render_dark_light_normal_narrow_and_collapsed() {
    for (palette_name, palette) in [("dark", ThemePalette::Dark), ("light", ThemePalette::Light)] {
        for (size_name, size) in [
            ("normal", egui::vec2(1100.0, 620.0)),
            ("narrow", egui::vec2(600.0, 450.0)),
        ] {
            let mut harness = scene(size, palette, scene_state(), metadata());
            for mode in ["all", "category", "collapsed"] {
                match mode {
                    "category" => click(&mut harness, "Graphics"),
                    "collapsed" => click(&mut harness, "Hide categories"),
                    _ => {}
                }
                let alpha = label_rect(&harness, "alpha (1/2)").unwrap();
                assert!(alpha.left() >= 0.0 && alpha.right() <= size.x);
                assert!(alpha.top() >= 0.0 && alpha.bottom() <= size.y);
                if mode == "category" {
                    assert!(label_rect(&harness, "beta (1/2)").is_none());
                } else {
                    assert!(label_rect(&harness, "beta (1/2)").is_some());
                }
                if let Some(directory) = std::env::var_os("BIO_TEST_SCREENSHOT_DIR") {
                    let directory = std::path::PathBuf::from(directory);
                    let image = harness.render().unwrap();
                    std::fs::create_dir_all(&directory).unwrap();
                    let path =
                        directory.join(format!("categories-{mode}-{palette_name}-{size_name}.png"));
                    let file = std::fs::File::create(&path).unwrap_or_else(|error| {
                        panic!("cannot create screenshot {}: {error}", path.display())
                    });
                    image
                        .write_to(&mut std::io::BufWriter::new(file), image::ImageFormat::Png)
                        .unwrap();
                }
            }
        }
    }
}

#[test]
fn scenes_restore_the_previous_naming_mode_on_drop_and_unwind() {
    let _original = NamingMode::new(true);
    {
        let harness = scene(
            egui::vec2(900.0, 560.0),
            ThemePalette::Dark,
            scene_state(),
            metadata(),
        );
        assert!(!display_mod_names());
        assert!(label_rect(&harness, "alpha (1/2)").is_some());
    }
    assert!(display_mod_names());
    let result = std::panic::catch_unwind(|| {
        let _harness = scene(
            egui::vec2(900.0, 560.0),
            ThemePalette::Dark,
            scene_state(),
            metadata(),
        );
        assert!(!display_mod_names());
        panic!("controlled category scene unwind");
    });
    assert!(result.is_err());
    assert!(display_mod_names());
}
