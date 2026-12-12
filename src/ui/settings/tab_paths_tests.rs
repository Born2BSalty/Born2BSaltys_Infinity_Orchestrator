use super::*;
use crate::app::state::Step1State;
use crate::ui::settings::state_settings::SettingsTab;
use egui_kittest::{Harness, kittest::Queryable};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SUMMARY_WARNING: &str =
    "Working folders cannot be saved or used until these conflicts are corrected.";
const FIELDS: [&str; 3] = [
    validate_now::FIELD_GLOBAL_MODS_FOLDER,
    validate_now::FIELD_MODS_ARCHIVE_FOLDER,
    validate_now::FIELD_MODS_BACKUP_FOLDER,
];

struct FixtureRoot {
    path: PathBuf,
    previous_config: Option<PathBuf>,
}

impl FixtureRoot {
    fn next_path() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "bio_paths_page_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn try_new(path: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir(&path)?;
        let owner = Self {
            path,
            previous_config: crate::platform_defaults::app_config_dir(),
        };
        crate::platform_defaults::set_config_dir_override(Some(owner.path.clone()));
        Ok(owner)
    }

    fn new() -> Self {
        Self::try_new(Self::next_path()).unwrap()
    }
}

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        if crate::platform_defaults::app_config_dir().as_deref() == Some(self.path.as_path()) {
            crate::platform_defaults::set_config_dir_override(self.previous_config.take());
        }
        let _ = std::fs::remove_dir_all(&self.path);
        crate::app::mod_display_name::invalidate_names();
    }
}

struct Scene {
    app: OrchestratorApp,
    root: FixtureRoot,
}

fn siblings(root: &Path) -> [PathBuf; 3] {
    [root.join("Mods"), root.join("Archive"), root.join("Backup")]
}

fn set_paths(step1: &mut Step1State, paths: &[PathBuf; 3]) {
    step1.global_mods_folder = paths[0].to_string_lossy().into_owned();
    step1.mods_archive_folder = paths[1].to_string_lossy().into_owned();
    step1.mods_backup_folder = paths[2].to_string_lossy().into_owned();
}

fn scene(size: egui::Vec2, conflicting: Option<(usize, usize, bool)>) -> Harness<'static, Scene> {
    let root = FixtureRoot::new();
    let mut paths = siblings(&root.path);
    for path in &paths {
        std::fs::create_dir(path).unwrap();
    }
    if let Some((parent, child, nested)) = conflicting {
        paths[child] = if nested {
            paths[parent].join("Nested")
        } else {
            paths[parent].clone()
        };
    }
    let mut app = OrchestratorApp::new(false);
    app.settings_screen_state.active_tab = SettingsTab::Paths;
    set_paths(&mut app.wizard_state.step1, &paths);
    let mut fonts_ready = false;
    Harness::builder()
        .with_size(size)
        .with_max_steps(12)
        .build_ui_state(
            move |root_ui, scene: &mut Scene| {
                let ctx = &root_ui.ctx().clone();
                if !fonts_ready {
                    crate::ui::shared::redesign_fonts::install_redesign_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                ctx.set_visuals(crate::ui::shared::redesign_visuals::build_for(
                    scene.app.theme_palette,
                ));
                root_ui.set_style(ctx.global_style());
                egui::CentralPanel::default().show(root_ui, |ui| {
                    crate::ui::settings::page_settings::render(ui, &mut scene.app, ctx);
                });
            },
            Scene { app, root },
        )
}

fn assert_field_error(harness: &Harness<'_, Scene>, index: usize, expected: bool) {
    let report = &harness
        .state()
        .app
        .settings_screen_state
        .path_validation_results;
    let status = report.fields.get(FIELDS[index]).unwrap();
    assert_eq!(
        matches!(status, PathStatus::Error { .. }),
        expected,
        "{status:?}"
    );
    let direct =
        validate_now::run_for_field(&harness.state().app.wizard_state.step1, FIELDS[index]);
    assert_eq!(
        matches!(direct, PathStatus::Error { .. }),
        expected,
        "{direct:?}"
    );
    if let PathStatus::Error { reason } = status {
        assert!(reason.contains("must be separate"));
        assert!(harness.query_by_label(reason.as_str()).is_none());
    }
}

fn edit_value(harness: &mut Harness<'_, Scene>, old: &str, new: &str) {
    harness.get_all_by_value(old).next().unwrap().focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text(new.to_owned()));
    harness.run();
    harness.run_steps(2);
}

#[test]
fn paths_ui_rejects_all_equal_and_nested_pairs_in_both_directions() {
    let mut harness = scene(egui::vec2(1280.0, 820.0), None);
    for [left, right] in [[0, 1], [0, 2], [1, 2]] {
        for (parent, child, nested) in [
            (left, right, false),
            (left, right, true),
            (right, left, true),
        ] {
            let mut paths = siblings(&harness.state().root.path);
            paths[child] = if nested {
                paths[parent].join("Nested")
            } else {
                paths[parent].clone()
            };
            set_paths(&mut harness.state_mut().app.wizard_state.step1, &paths);
            harness.run();
            assert!(harness.query_by_label(SUMMARY_WARNING).is_none());
            for index in 0..FIELDS.len() {
                assert_field_error(&harness, index, index == left || index == right);
            }
        }
    }
    let common = harness.state().root.path.join("Mods");
    set_paths(
        &mut harness.state_mut().app.wizard_state.step1,
        &[common.clone(), common.clone(), common],
    );
    harness.run();
    assert!(harness.query_by_label(SUMMARY_WARNING).is_none());
    for index in 0..FIELDS.len() {
        assert_field_error(&harness, index, true);
    }
    let paths = siblings(&harness.state().root.path);
    set_paths(&mut harness.state_mut().app.wizard_state.step1, &paths);
    harness.run();
    assert!(harness.query_by_label(SUMMARY_WARNING).is_none());
    for index in 0..FIELDS.len() {
        assert_field_error(&harness, index, false);
    }
    let owned = harness.state().root.path.clone();
    drop(harness);
    assert!(!owned.exists());
}

#[test]
fn paths_ui_loaded_conflict_marks_both_fields_before_debounce() {
    let harness = scene(egui::vec2(960.0, 720.0), Some((1, 2, true)));
    assert!(harness.query_by_label(SUMMARY_WARNING).is_none());
    assert_field_error(&harness, 0, false);
    assert_field_error(&harness, 1, true);
    assert_field_error(&harness, 2, true);
    assert!(
        harness
            .state()
            .app
            .settings_screen_state
            .path_edit_debounce
            .is_empty()
    );
}

#[test]
fn paths_ui_edit_errors_survive_pending_debounce_and_clear_after_correction() {
    let mut harness = scene(egui::vec2(1280.0, 820.0), None);
    let original = harness
        .state()
        .app
        .wizard_state
        .step1
        .mods_archive_folder
        .clone();
    let nested = Path::new(&harness.state().app.wizard_state.step1.global_mods_folder)
        .join("Nested")
        .to_string_lossy()
        .into_owned();
    edit_value(&mut harness, &original, &nested);
    assert_eq!(
        harness.state().app.wizard_state.step1.mods_archive_folder,
        nested
    );
    assert!(
        harness
            .state()
            .app
            .settings_screen_state
            .path_edit_debounce
            .contains_key(FIELDS[1])
    );
    assert!(harness.query_by_label(SUMMARY_WARNING).is_none());
    assert_field_error(&harness, 0, true);
    assert_field_error(&harness, 1, true);
    let settled = Instant::now() + Duration::from_millis(validate_debounce::DEBOUNCE_MS * 10);
    validate_debounce::tick(&mut harness.state_mut().app, settled);
    harness.run();
    assert_field_error(&harness, 0, true);
    assert_field_error(&harness, 1, true);
    edit_value(&mut harness, &nested, &original);
    assert!(harness.query_by_label(SUMMARY_WARNING).is_none());
    for index in 0..FIELDS.len() {
        assert_field_error(&harness, index, false);
    }
    let settled = Instant::now() + Duration::from_millis(validate_debounce::DEBOUNCE_MS * 10);
    validate_debounce::tick(&mut harness.state_mut().app, settled);
    assert!(
        harness
            .state()
            .app
            .settings_screen_state
            .path_edit_debounce
            .is_empty()
    );
}

#[test]
fn paths_working_folders_production_render_normal_and_narrow() {
    for (width, height) in [(1280_u16, 820_u16), (960, 720)] {
        for (name, conflict) in [
            ("siblings", None),
            ("equal", Some((0, 1, false))),
            ("nested", Some((1, 2, true))),
        ] {
            let mut harness = scene(egui::vec2(f32::from(width), f32::from(height)), conflict);
            assert!(harness.query_by_label(SUMMARY_WARNING).is_none());
            for index in 0..FIELDS.len() {
                assert_field_error(
                    &harness,
                    index,
                    conflict.is_some_and(|(left, right, _)| index == left || index == right),
                );
            }
            if let Some(directory) = std::env::var_os("BIO_TEST_SCREENSHOT_DIR") {
                let directory = PathBuf::from(directory);
                let image = harness.render().unwrap();
                std::fs::create_dir_all(&directory).unwrap();
                image
                    .save(directory.join(format!("working-folders-{name}-{width}.png")))
                    .unwrap();
            }
        }
    }
}

#[test]
fn paths_ui_fixture_rejects_an_occupied_root() {
    let owner = FixtureRoot::new();
    let occupied = owner.path.join("occupied");
    std::fs::create_dir(&occupied).unwrap();
    let marker = occupied.join("marker");
    std::fs::write(&marker, b"existing").unwrap();

    let Err(error) = FixtureRoot::try_new(occupied) else {
        panic!("claimed an occupied Paths fixture root");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(marker).unwrap(), b"existing");
    assert_eq!(
        crate::platform_defaults::app_config_dir(),
        Some(owner.path.clone())
    );
}

#[test]
fn paths_ui_fixture_restores_config_and_cleans_on_setup_error_and_unwind() {
    let previous = crate::platform_defaults::app_config_dir();
    let failed_path = FixtureRoot::next_path();
    let result = (|| -> std::io::Result<()> {
        let root = FixtureRoot::try_new(failed_path.clone())?;
        std::fs::write(root.path.join("blocker"), b"not a directory")?;
        std::fs::create_dir(root.path.join("blocker/child"))
    })();
    assert!(result.is_err());
    assert!(!failed_path.exists());
    assert_eq!(crate::platform_defaults::app_config_dir(), previous);
    let path = FixtureRoot::next_path();
    let result = std::panic::catch_unwind(|| {
        let root = FixtureRoot::try_new(path.clone()).unwrap();
        std::fs::write(root.path.join("owned"), b"fixture").unwrap();
        panic!("controlled Paths fixture unwind");
    });
    assert!(result.is_err());
    assert!(!path.exists());
    assert_eq!(crate::platform_defaults::app_config_dir(), previous);
}
