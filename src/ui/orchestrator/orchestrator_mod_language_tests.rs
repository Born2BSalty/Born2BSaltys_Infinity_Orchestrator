use super::*;
use crate::app::state::{Step2ComponentState, Step2ModState, Step2ScanReport};
use crate::settings::installation_language::{INSTALLATION_LANGUAGES, installation_language_label};
use crate::settings::redesign_fields::UiLanguage;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

#[test]
fn combination_language_rescan_gate_requires_a_matching_completed_scan() {
    let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut app = OrchestratorApp::new_isolated_for_test("matching-locale-completion");
    app.workspace_view.modlist_id = "MATCHING".to_string();
    app.workspace_state.insert(
        "MATCHING".to_string(),
        crate::registry::workspace_model::ModlistWorkspaceState::default(),
    );
    app.wizard_state.step1.game_install = "BGEE".to_string();
    app.wizard_state.step1.language = "en_US".to_string();
    app.wizard_state.step2.bgee_mods =
        vec![mod_state("TEST/TEST.TP2", vec![comp("1", true, Some(1))])];
    for (locale, stale) in [("de_DE", "en_US"), ("en_US", "de_DE")] {
        assert!(app.select_mod_installation_language(locale));
        assert!(app.mod_language_rescan_required);
        app.workspace_view.current_step =
            crate::ui::workspace::state_workspace::WorkspaceStep::Step5;
        assert!(crate::ui::workspace::workspace_view::enforce_mod_language_rescan_gate(&mut app));
        assert_eq!(
            app.workspace_view.current_step,
            crate::ui::workspace::state_workspace::WorkspaceStep::Step2
        );
        crate::ui::workspace::step2::step2_rescan_reconcile::snapshot_current_selection(&mut app);
        app.wizard_state.step2.last_scan_report = Some(Step2ScanReport {
            preferred_locale: stale.to_string(),
            ..Default::default()
        });
        assert!(
            crate::ui::workspace::step2::step2_rescan_reconcile::reconcile_on_scan_complete(
                &mut app
            )
        );
        assert!(app.mod_language_rescan_required);
        crate::ui::workspace::step2::step2_rescan_reconcile::snapshot_current_selection(&mut app);
        let (sender, receiver) = std::sync::mpsc::channel();
        app.step2_scan_rx = Some(receiver);
        app.wizard_state.step2.is_scanning = true;
        sender
            .send(Step2ScanEvent::Finished {
                bgee_mods: vec![mod_state("TEST/TEST.TP2", vec![comp("1", false, None)])],
                bg2ee_mods: Vec::new(),
                mod_languages: crate::app::scan::ModInstallLanguages::default(),
                report: Box::new(Step2ScanReport {
                    preferred_locale: locale.to_string(),
                    ..Default::default()
                }),
            })
            .unwrap();
        app.poll_step2_channels();
        app.reconcile_scan_and_advance_log_imports();
        assert!(!app.mod_language_rescan_required);
        assert!(app.wizard_state.step2.bgee_mods[0].components[0].checked);
        assert_eq!(
            app.wizard_state.step2.bgee_mods[0].components[0].selected_order,
            Some(1)
        );
    }
}

fn comp(id: &str, checked: bool, order: Option<usize>) -> Step2ComponentState {
    Step2ComponentState {
        component_id: id.to_string(),
        label: String::new(),
        weidu_group: None,
        collapsible_group: None,
        collapsible_group_is_umbrella: false,
        collapsible_group_combinable: false,
        raw_line: format!("~FIXTURE/FIXTURE.TP2~ #0 #{id} // Fixture"),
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
        checked,
        selected_order: order,
    }
}

fn mod_state(tp: &str, mut comps: Vec<Step2ComponentState>) -> Step2ModState {
    for component in &mut comps {
        if component.raw_line.starts_with("~FIXTURE/FIXTURE.TP2~") {
            component.raw_line = format!("~{tp}~ #0 #{} // Fixture", component.component_id);
        }
    }
    Step2ModState {
        name: tp.to_string(),
        tp_file: tp.to_string(),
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
        components: comps,
    }
}

#[test]
fn mod_language_setter_detaches_old_queued_events_and_preserves_selected_answers() {
    let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut app = OrchestratorApp::new_isolated_for_test("locale-detach");
    app.wizard_state.step1.language = "en_US".to_string();
    app.redesign_settings.language = UiLanguage::English;
    let mut component = comp("1", true, Some(7));
    component.raw_line.push_str(" WLB_INPUTS=kept");
    app.wizard_state.step2.bgee_mods = vec![mod_state("TEST/TEST.TP2", vec![component])];
    let original = app.wizard_state.step2.bgee_mods.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    app.step2_scan_rx = Some(receiver);
    let cancel = Arc::new(AtomicBool::new(false));
    app.step2_cancel = Some(Arc::clone(&cancel));
    app.wizard_state.step2.is_scanning = true;
    app.step2_progress_queue
        .push_back((1, 2, "old progress".to_string()));
    sender
        .send(Step2ScanEvent::Preview {
            bgee_mods: Vec::new(),
            bg2ee_mods: Vec::new(),
            total: 0,
        })
        .unwrap();
    sender
        .send(Step2ScanEvent::Finished {
            bgee_mods: Vec::new(),
            bg2ee_mods: Vec::new(),
            mod_languages: crate::app::scan::ModInstallLanguages::default(),
            report: Box::new(Step2ScanReport {
                preferred_locale: "en_US".to_string(),
                ..Default::default()
            }),
        })
        .unwrap();
    sender
        .send(Step2ScanEvent::Failed("obsolete".to_string()))
        .unwrap();
    sender.send(Step2ScanEvent::Canceled).unwrap();
    assert!(app.select_mod_installation_language(" DE-de "));
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(app.step2_scan_rx.is_none());
    assert!(app.step2_cancel.is_none());
    assert!(app.step2_progress_queue.is_empty());
    assert!(!app.wizard_state.step2.is_scanning);
    assert!(app.wizard_state.step2.last_scan_report.is_none());
    assert!(app.mod_language_rescan_required);
    app.poll_step2_channels();
    assert_eq!(app.wizard_state.step2.bgee_mods, original);
    assert_eq!(app.wizard_state.step1.language, "de_DE");
    assert_eq!(app.redesign_settings.language, UiLanguage::English);
}

#[test]
fn mod_language_setter_normalized_reselection_keeps_worker_and_rejects_invalid() {
    let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut app = OrchestratorApp::new_isolated_for_test("locale-equivalent");
    for (locale, variant) in [
        ("de_DE", " DE-de "),
        ("hu_HU", " HU-hu "),
        ("ja_JP", " JA-jp "),
        ("ko_KR", " KO-kr "),
        ("zh_CN", " ZH-cn "),
    ] {
        app.wizard_state.step1.language = "en_US".to_string();
        assert!(app.select_mod_installation_language(variant));
        assert_eq!(app.wizard_state.step1.language, locale);
        assert_eq!(app.redesign_settings.language, UiLanguage::English);
        app.wizard_state.step1.language = variant.to_string();
        app.mod_language_rescan_required = false;
        let (_sender, receiver) = std::sync::mpsc::channel();
        app.step2_scan_rx = Some(receiver);
        assert!(app.select_mod_installation_language(locale));
        assert!(app.step2_scan_rx.is_some());
        assert!(!app.mod_language_rescan_required);
        assert!(!app.select_mod_installation_language("unknown"));
        assert!(!app.select_mod_installation_language(""));
        assert_eq!(app.wizard_state.step1.language, locale);
    }
}

#[test]
fn mod_language_setter_rejects_each_active_or_pending_install_phase() {
    let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut app = OrchestratorApp::new_isolated_for_test("locale-install-guard");
    app.wizard_state.step1.language = "en_US".to_string();
    for phase in 0..6 {
        app.wizard_state.step5.start_install_requested = phase == 0;
        app.wizard_state.step5.prep_running = phase == 1;
        app.wizard_state.step5.install_running = phase == 2;
        app.wizard_state.step5.cancel_pending = phase == 3;
        app.wizard_state.step5.cancel_requested = phase == 4;
        let (_sender, receiver) = std::sync::mpsc::channel();
        app.step5_prep_rx = (phase == 5).then_some(receiver);
        assert!(!app.mod_installation_language_change_available());
        for locale in ["de_DE", "hu_HU", "ja_JP", "ko_KR", "zh_CN"] {
            assert!(!app.select_mod_installation_language(locale));
            assert_eq!(app.wizard_state.step1.language, "en_US");
        }
    }
    app.step5_prep_rx = None;
    app.wizard_state.step5.cancel_requested = false;
    assert!(app.mod_installation_language_change_available());
}

#[test]
fn mod_language_settings_debounce_round_trip_exit_flush_and_failed_save_keep_memory() {
    let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut app = OrchestratorApp::new_isolated_for_test("locale-persistence");
    app.wizard_state.step1.language = "en_US".to_string();
    app.redesign_settings.language = UiLanguage::German;
    app.settings_store
        .save(&app.bio_settings_snapshot())
        .unwrap();
    assert!(app.select_mod_installation_language("de_DE"));
    let now = Instant::now();
    app.tick_bio_settings(now);
    assert_eq!(app.settings_store.load().unwrap().step1.language, "en_US");
    app.tick_bio_settings(now + Duration::from_millis(BIO_SETTINGS_DEBOUNCE_MS));
    let persisted = app.settings_store.load().unwrap();
    assert_eq!(persisted.step1.language, "de_DE");
    assert_eq!(persisted.general.language, UiLanguage::German);
    assert!(app.select_mod_installation_language("fr_FR"));
    app.flush_all_now();
    assert_eq!(app.settings_store.load().unwrap().step1.language, "fr_FR");
    let old_store = app.settings_store.clone();
    app.settings_store =
        crate::settings::store::SettingsStore::new_with_path(old_store.path().join("blocked.json"));
    assert!(app.select_mod_installation_language("de_DE"));
    app.tick_bio_settings(now + Duration::from_secs(2));
    app.tick_bio_settings(now + Duration::from_secs(4));
    assert_eq!(app.wizard_state.step1.language, "de_DE");
    assert_eq!(old_store.load().unwrap().step1.language, "fr_FR");
    app.settings_store = old_store;
}

#[test]
fn mod_language_english_german_english_persists_after_debounce_and_exit() {
    let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut app = OrchestratorApp::new_isolated_for_test("locale-round-trip-persist");
    app.wizard_state.step1.language = "en_US".to_string();
    app.redesign_settings.language = UiLanguage::German;
    app.flush_all_now();
    let start = Instant::now();
    for (index, locale) in [
        (1, "de_DE"),
        (2, "en_US"),
        (3, "hu_HU"),
        (4, "ja_JP"),
        (5, "ko_KR"),
        (6, "zh_CN"),
    ] {
        let previous = app.settings_store.load().unwrap().step1.language;
        assert!(app.select_mod_installation_language(locale));
        let now = start + Duration::from_secs(index * 3);
        app.tick_bio_settings(now);
        assert_eq!(app.settings_store.load().unwrap().step1.language, previous);
        assert_eq!(app.wizard_state.step1.language, locale);
        app.tick_bio_settings(now + Duration::from_millis(BIO_SETTINGS_DEBOUNCE_MS));
        let loaded = app.settings_store.load().unwrap();
        assert_eq!(loaded.step1.language, locale);
        assert_eq!(loaded.general.language, UiLanguage::German);
        app.flush_all_now();
        assert_eq!(app.settings_store.load().unwrap().step1.language, locale);
    }
    assert!(app.select_mod_installation_language("de_DE"));
    app.flush_all_now();
    assert_eq!(app.settings_store.load().unwrap().step1.language, "de_DE");
    assert!(app.select_mod_installation_language("en_US"));
    app.flush_all_now();
    assert_eq!(app.settings_store.load().unwrap().step1.language, "en_US");
}

#[test]
fn mod_language_choices_preserve_existing_order_and_append_four_locales() {
    assert_eq!(
        INSTALLATION_LANGUAGES,
        &[
            ("en_US", "English"),
            ("de_DE", "German"),
            ("fr_FR", "French"),
            ("es_ES", "Spanish"),
            ("it_IT", "Italian"),
            ("pl_PL", "Polish"),
            ("pt_BR", "Portuguese"),
            ("cs_CZ", "Czech"),
            ("tr_TR", "Turkish"),
            ("uk_UA", "Ukrainian"),
            ("ru_RU", "Russian"),
            ("hu_HU", "Hungarian"),
            ("ja_JP", "Japanese"),
            ("ko_KR", "Korean"),
            ("zh_CN", "Simplified Chinese"),
        ]
    );
    let unique = INSTALLATION_LANGUAGES
        .iter()
        .map(|(locale, _)| locale)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(unique.len(), 15);
    for (locale, label) in &INSTALLATION_LANGUAGES[11..] {
        assert_eq!(installation_language_label(locale), *label);
    }
}

fn mod_language_combo<'h>(harness: &'h Harness<'_, OrchestratorApp>) -> egui_kittest::Node<'h> {
    harness
        .query_all_by_role(egui::accesskit::Role::ComboBox)
        .next()
        .unwrap()
}

fn mod_language_capture(harness: &mut Harness<'_, OrchestratorApp>, name: &str) {
    if let Some(directory) = std::env::var_os("BIO_TEST_SCREENSHOT_DIR") {
        let directory = std::path::PathBuf::from(directory);
        assert!(directory.is_absolute());
        std::fs::create_dir_all(&directory).unwrap();
        harness
            .render()
            .unwrap()
            .save(directory.join(format!("{name}.png")))
            .unwrap();
    }
}

#[test]
fn mod_language_dropdown_selects_new_choices_and_disables_during_install() {
    let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut app = OrchestratorApp::new_isolated_for_test("language-dropdown");
    let root = app.isolated_test_config_root.clone().unwrap();
    app.wizard_state.step1.language = "en_US".to_string();
    app.redesign_settings.language = UiLanguage::German;
    let mut fonts_ready = false;
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 820.0))
        .with_max_steps(12)
        .build_ui_state(
            move |root_ui, app| {
                let ctx = &root_ui.ctx().clone();
                if !fonts_ready {
                    crate::ui::shared::redesign_fonts::install_redesign_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                ctx.set_visuals(crate::ui::shared::redesign_visuals::build_for(
                    app.theme_palette,
                ));
                root_ui.set_style(ctx.global_style());
                egui::CentralPanel::default().show(root_ui, |ui| {
                    crate::ui::settings::tab_general::render(ui, app);
                });
            },
            app,
        );
    for (locale, label) in &INSTALLATION_LANGUAGES[11..] {
        mod_language_combo(&harness).click();
        harness.run();
        INSTALLATION_LANGUAGES
            .iter()
            .find_map(|(_, label)| harness.query_by_label(label))
            .expect("an open dropdown has a visible language option")
            .hover();
        harness.run();
        harness.input_mut().events.extend([egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            delta: egui::vec2(0.0, -600.0),
            modifiers: egui::Modifiers::NONE,
        }]);
        harness.run_steps(3);
        harness.get_by_label(label).click();
        harness.run();
        assert_eq!(harness.state().wizard_state.step1.language, *locale);
        assert_eq!(
            harness.state().redesign_settings.language,
            UiLanguage::German
        );
        assert!(harness.output().shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == *label)
        }));
    }
    mod_language_capture(&mut harness, "language-dropdown-selected");
    mod_language_combo(&harness).click();
    harness.run();
    mod_language_capture(&mut harness, "language-dropdown-open");
    mod_language_combo(&harness).click();
    harness.run();
    harness.state_mut().wizard_state.step5.install_running = true;
    harness.run();
    assert!(mod_language_combo(&harness).accesskit_node().is_disabled());
    mod_language_combo(&harness).click();
    harness.run();
    assert!(harness.query_by_label("Hungarian").is_none());
    assert_eq!(harness.state().wizard_state.step1.language, "zh_CN");
    harness.get_by_label("available after installation finishes");
    mod_language_capture(&mut harness, "language-dropdown-disabled");
    harness.state_mut().wizard_state.step5.install_running = false;
    drop(harness);
    assert!(
        !root.exists(),
        "isolated app root leaked: {}",
        root.display()
    );
}
