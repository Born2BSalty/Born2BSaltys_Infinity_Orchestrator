// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use chrono::Utc;
use tracing::warn;

use crate::app::state::WizardState;
use crate::install_runtime::flag_policies::{self, InstallWorkflow};
use crate::install_runtime::registry_transition;
use crate::registry::model::ModlistRegistry;
use crate::registry::share_export::{self, ShareMeta};
use crate::registry::store::RegistryStore;
use crate::registry::workspace_model::ModsSource;
use crate::settings::model::Step1Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallButtonVariant {
    Install,

    Restart,

    Resume,

    Reinstall,
}

#[cfg(test)]
pub mod working_folder_test_support {
    use std::path::{Path, PathBuf};

    pub(crate) struct CallerRoot {
        pub(crate) root: PathBuf,
        ambient: Option<PathBuf>,
        owned: bool,
        previous_config: Option<PathBuf>,
    }

    impl CallerRoot {
        pub(crate) fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let mut fixture = Self {
                root: std::env::temp_dir().join(format!(
                    "bio_working_caller_{tag}_{}_{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                )),
                ambient: crate::app::mod_downloads::active_modlist_dir(),
                owned: false,
                previous_config: crate::platform_defaults::app_config_dir(),
            };
            assert!(!fixture.root.exists());
            std::fs::create_dir(&fixture.root).expect("caller root");
            fixture.owned = true;
            crate::platform_defaults::set_config_dir_override(Some(fixture.root.join("config")));
            crate::app::mod_downloads::set_active_modlist_dir(None);
            fixture
        }

        pub(crate) fn step1(&self) -> crate::app::state::Step1State {
            crate::app::state::Step1State {
                global_mods_folder: self.root.join("Global").to_string_lossy().into_owned(),
                mods_archive_folder: self.root.join("Archive").to_string_lossy().into_owned(),
                mods_backup_folder: self.root.join("Backup").to_string_lossy().into_owned(),
                mods_folder: self.root.join("mods").to_string_lossy().into_owned(),
                ..Default::default()
            }
        }

        pub(crate) fn app(&self) -> crate::ui::orchestrator::OrchestratorApp {
            let mut app = crate::ui::orchestrator::OrchestratorApp::new(false);
            app.wizard_state.step1 = self.step1();
            app.registry = crate::registry::model::ModlistRegistry::default();
            app.registry_store = crate::registry::store::RegistryStore::new_with_path(
                self.root.join("registry.json"),
            );
            app.settings_store = crate::settings::store::SettingsStore::new_with_path(
                self.root.join("settings.json"),
            );
            app.bio_settings_last_saved.step1 = app.wizard_state.step1.clone().into();
            app
        }

        pub(crate) fn save_raw_settings(app: &crate::ui::orchestrator::OrchestratorApp) {
            let settings = crate::settings::model::AppSettings {
                step1: app.wizard_state.step1.clone().into(),
                ..Default::default()
            };
            std::fs::write(
                app.settings_store.path(),
                serde_json::to_vec(&settings).expect("settings"),
            )
            .expect("raw persisted fixture");
        }

        pub(crate) fn snapshot(&self) -> Vec<(PathBuf, Option<Vec<u8>>)> {
            fn walk(root: &Path, path: &Path, entries: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
                for entry in std::fs::read_dir(path).expect("fixture inventory") {
                    let entry = entry.expect("fixture entry");
                    let path = entry.path();
                    let relative = path.strip_prefix(root).expect("owned entry").to_path_buf();
                    if path.is_dir() {
                        entries.push((relative, None));
                        walk(root, &path, entries);
                    } else {
                        entries.push((relative, Some(std::fs::read(path).expect("fixture bytes"))));
                    }
                }
            }
            let mut entries = Vec::new();
            walk(&self.root, &self.root, &mut entries);
            entries.sort_by(|left, right| left.0.cmp(&right.0));
            entries
        }

        pub(crate) fn completed_worker() -> super::super::destination_prep::DestinationPrepWorker {
            use super::super::destination_prep::{
                DestinationPrepReport, DestinationPrepWorker, SkipReason,
            };
            let (sender, receiver) = std::sync::mpsc::channel();
            sender
                .send(Ok(DestinationPrepReport::Skipped {
                    reason: SkipReason::Continue,
                }))
                .expect("completed fixture response");
            DestinationPrepWorker::from_parts_for_test(receiver, std::thread::spawn(|| {}))
        }
    }

    impl Drop for CallerRoot {
        fn drop(&mut self) {
            let config = self.root.join("config");
            if crate::platform_defaults::app_config_dir().as_ref() == Some(&config) {
                crate::platform_defaults::clear_config_dir_override_if(&config);
                if crate::platform_defaults::app_config_dir() != self.previous_config {
                    crate::platform_defaults::set_config_dir_override(self.previous_config.take());
                }
            }
            crate::app::mod_downloads::set_active_modlist_dir(self.ambient.take());
            if self.owned {
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }
    }

    #[test]
    fn working_folders_caller_fixture_cleans_success_error_and_unwind() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_config = crate::platform_defaults::app_config_dir();
        let previous_ambient = crate::app::mod_downloads::active_modlist_dir();
        let normal = {
            let fixture = CallerRoot::new("normal");
            let mut app = fixture.app();
            CallerRoot::save_raw_settings(&app);
            app.wizard_state.step5.last_status_text = "fixture".to_string();
            let path = fixture.root.clone();
            drop(app);
            path
        };
        assert!(!normal.exists());
        assert_eq!(crate::platform_defaults::app_config_dir(), previous_config);
        assert_eq!(
            crate::app::mod_downloads::active_modlist_dir(),
            previous_ambient
        );
        let mut failed_path = None;
        let result = (|| -> std::io::Result<()> {
            let fixture = CallerRoot::new("error");
            failed_path = Some(fixture.root.clone());
            std::fs::write(fixture.root.join("blocked"), b"owned")?;
            std::fs::create_dir(fixture.root.join("blocked/child"))
        })();
        assert!(result.is_err());
        assert!(!failed_path.expect("failed path").exists());
        assert_eq!(crate::platform_defaults::app_config_dir(), previous_config);
        assert_eq!(
            crate::app::mod_downloads::active_modlist_dir(),
            previous_ambient
        );
        let mut unwind_path = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let fixture = CallerRoot::new("unwind");
            let _app = fixture.app();
            unwind_path = Some(fixture.root.clone());
            panic!("controlled owned caller unwind");
        }));
        assert!(result.is_err());
        assert!(!unwind_path.expect("unwind path").exists());
        assert_eq!(crate::platform_defaults::app_config_dir(), previous_config);
        assert_eq!(
            crate::app::mod_downloads::active_modlist_dir(),
            previous_ambient
        );
    }
}

impl InstallButtonVariant {
    #[must_use]
    pub const fn from_step5(state: &WizardState, reinstall: bool) -> Self {
        if reinstall {
            Self::Reinstall
        } else if state.step5.resume_available {
            Self::Resume
        } else if state.step5.has_run_once {
            Self::Restart
        } else {
            Self::Install
        }
    }

    #[must_use]
    pub fn from_step5_and_reinstall(
        state: &WizardState,
        modlist_id: &str,
        pending_reinstall_id: Option<&str>,
    ) -> Self {
        Self::from_step5(state, pending_reinstall_id == Some(modlist_id))
    }
}

fn ensure_destination_exists(modlist_id: &str, destination: &str) {
    if destination.is_empty() {
        return;
    }
    if let Err(err) = std::fs::create_dir_all(destination) {
        warn!(
            target = "orchestrator",
            "creating the destination {destination} for {modlist_id} at install start failed: {err}"
        );
    }
}

pub fn write_install_start_artifacts(
    modlist_id: &str,
    wizard_state: &WizardState,
    registry: &mut ModlistRegistry,
    store: &RegistryStore,
) -> Result<(), String> {
    crate::install_runtime::active_modlist_source_path::set_ambient_for_modlist(modlist_id);

    let entry = registry
        .find(modlist_id)
        .ok_or_else(|| format!("modlist {modlist_id} not in registry at install start"))?;
    let destination = entry.destination_folder.trim().to_string();
    let meta = ShareMeta::from_entry(entry, false)
        .with_archive_meta(share_export::archive_meta_for_draft(wizard_state));

    let share_code = share_export::pack_meta(wizard_state, &meta)?;

    let entry_mut = registry
        .find_mut(modlist_id)
        .ok_or_else(|| format!("modlist {modlist_id} vanished from registry mid-hook"))?;
    ensure_destination_exists(modlist_id, &destination);
    entry_mut.set_latest_share_code(share_code);

    entry_mut.install_started_at = Some(Utc::now());

    store
        .save(registry)
        .map_err(|err| format!("registry write at install start failed: {err}"))?;

    Ok(())
}

pub fn write_install_start_artifacts_with_code(
    modlist_id: &str,
    code_source: &str,
    registry: &mut ModlistRegistry,
    store: &RegistryStore,
) -> Result<(), String> {
    let entry = registry
        .find(modlist_id)
        .ok_or_else(|| format!("modlist {modlist_id} not in registry at install start"))?;
    let destination = entry.destination_folder.trim().to_string();
    let trimmed_source = code_source.trim();
    let identity = ShareMeta::from_entry(entry, false);
    let share_code = match share_export::set_allow_auto_install(trimmed_source, false)
        .and_then(|code| share_export::set_packed_identity(&code, &identity))
    {
        Ok(code) => code,
        Err(err) => {
            warn!(
                target = "orchestrator",
                "install-start: could not decode the held code for {modlist_id} \
                 to set allow_auto_install=false ({err}) — persisting it \
                 VERBATIM (the real code is the priority; SPEC §13.13)"
            );
            trimmed_source.to_string()
        }
    };

    let entry_mut = registry
        .find_mut(modlist_id)
        .ok_or_else(|| format!("modlist {modlist_id} vanished from registry mid-hook"))?;
    ensure_destination_exists(modlist_id, &destination);
    entry_mut.set_latest_share_code(share_code);
    entry_mut.install_started_at = Some(Utc::now());

    store
        .save(registry)
        .map_err(|err| format!("registry write at install start failed: {err}"))?;

    Ok(())
}

pub struct InstallStartCtx<'a> {
    pub settings: &'a Step1Settings,
    pub mods_source: ModsSource,
}

fn global_mods_folder_override(ctx: &InstallStartCtx<'_>) -> Option<String> {
    if ctx.mods_source != ModsSource::GlobalModsFolder {
        return None;
    }
    let folder = ctx.settings.effective_global_mods_folder().trim();
    (!folder.is_empty()).then(|| folder.to_string())
}

pub(crate) fn validate_proposed_destination_working_folders(
    step1: &crate::app::state::Step1State,
    destination: &str,
    game: crate::registry::model::Game,
) -> Result<(), String> {
    let derived = crate::install_runtime::per_install_dirs::resolve(destination, game);
    crate::app::state_validation::validate_proposed_working_folders(step1, &derived.mods_folder)
}

pub(crate) fn validate_start_working_folders(
    modlist_id: &str,
    wizard_state: &WizardState,
    registry: &ModlistRegistry,
    ctx: &InstallStartCtx<'_>,
) -> Result<(), String> {
    crate::settings::working_folders::validate(
        &ctx.settings.global_mods_folder,
        &ctx.settings.mods_archive_folder,
        &ctx.settings.mods_backup_folder,
    )?;
    let entry = registry
        .find(modlist_id)
        .ok_or_else(|| format!("modlist {modlist_id} not in registry at install start"))?;
    validate_proposed_destination_working_folders(
        &wizard_state.step1,
        &entry.destination_folder,
        entry.game,
    )?;
    if let Some(mods) = global_mods_folder_override(ctx) {
        crate::app::state_validation::validate_proposed_working_folders(
            &wizard_state.step1,
            std::path::Path::new(&mods),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod working_folder_source_caller_tests {
    use super::working_folder_test_support::CallerRoot;
    use super::*;
    use crate::registry::model::{Game, ModlistEntry};

    #[test]
    fn working_folders_start_hook_checks_selected_global_and_created_mods_before_effects() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for conflict in 0..2 {
            let root = CallerRoot::new("selected-source");
            let mut state = WizardState {
                step1: root.step1(),
                ..Default::default()
            };
            let settings: Step1Settings = root.step1().into();
            state.step1.global_mods_folder =
                root.root.join("DraftGlobal").to_string_lossy().into_owned();
            if conflict == 0 {
                state.step1.mods_archive_folder = root
                    .root
                    .join("Global/nested")
                    .to_string_lossy()
                    .into_owned();
            } else {
                state.step1.mods_backup_folder =
                    root.root.join("mods/nested").to_string_lossy().into_owned();
            }
            let mut registry = ModlistRegistry::default();
            registry.entries.push(ModlistEntry {
                id: "WFSOURCE0001".to_string(),
                game: Game::BGEE,
                destination_folder: root.root.to_string_lossy().into_owned(),
                ..Default::default()
            });
            let store = RegistryStore::new_with_path(root.root.join("registry.json"));
            let files = root.snapshot();
            let before = serde_json::to_value(&registry).expect("registry");
            let state_before = state.step1.clone();
            let result = on_install_start(
                "WFSOURCE0001",
                InstallButtonVariant::Install,
                InstallWorkflow::FreshCreate,
                &mut state,
                &mut registry,
                &store,
                &InstallStartCtx {
                    settings: &settings,
                    mods_source: ModsSource::GlobalModsFolder,
                },
            );
            assert!(
                result
                    .expect_err("selected or created Mods conflict")
                    .contains("must be separate")
            );
            assert_eq!(state.step1, state_before);
            assert_eq!(serde_json::to_value(&registry).expect("registry"), before);
            assert!(crate::app::mod_downloads::active_modlist_dir().is_none());
            assert_eq!(root.snapshot(), files);
        }
    }
}

pub fn on_install_start(
    modlist_id: &str,
    variant: InstallButtonVariant,
    workflow: InstallWorkflow,
    wizard_state: &mut WizardState,
    registry: &mut ModlistRegistry,
    store: &RegistryStore,
    ctx: &InstallStartCtx<'_>,
) -> Result<(), String> {
    validate_start_working_folders(modlist_id, wizard_state, registry, ctx)?;
    flag_policies::apply_flags(&mut wizard_state.step1, workflow, ctx.settings);

    write_install_start_artifacts(modlist_id, wizard_state, registry, store)?;

    let destination = registry
        .find(modlist_id)
        .map(|e| e.destination_folder.trim().to_string())
        .ok_or_else(|| {
            format!("modlist {modlist_id} vanished from registry after §13.13 artifacts")
        })?;

    if variant == InstallButtonVariant::Reinstall {
        tracing::debug!(
            target = "orchestrator",
            "on_install_start saw InstallButtonVariant::Reinstall for \
             {modlist_id}; the Installed→InProgress flip is performed at \
             the Install-Modlist Install-click via \
             reinstall_flip_at_install_click (the Reinstall route does not \
             pass through on_install_start — see start_hooks module note)"
        );
    }

    let game = registry
        .find(modlist_id)
        .map(|e| e.game)
        .ok_or_else(|| format!("modlist {modlist_id} vanished from registry before dir derive"))?;
    crate::install_runtime::per_install_dirs::derive_per_install_dirs(
        &mut wizard_state.step1,
        &destination,
        game,
    )
    .map_err(|err| format!("per-install directory derivation failed for {modlist_id}: {err}"))?;

    if let Some(folder) = global_mods_folder_override(ctx) {
        wizard_state.step1.mods_folder = folder;
    }

    Ok(())
}

pub fn reinstall_flip_at_install_click(
    modlist_id: &str,
    wizard_state: &WizardState,
    registry: &mut ModlistRegistry,
    store: &RegistryStore,
    pending_reinstall_id: &mut Option<String>,
) -> bool {
    let variant = InstallButtonVariant::from_step5_and_reinstall(
        wizard_state,
        modlist_id,
        pending_reinstall_id.as_deref(),
    );
    if variant != InstallButtonVariant::Reinstall {
        return false;
    }

    let flipped = registry_transition::flip_to_in_progress(modlist_id, registry, store);

    *pending_reinstall_id = None;

    if flipped {
        tracing::info!(
            target = "orchestrator",
            "Reinstall: {modlist_id} flipped Installed → InProgress at \
             Install-click (SPEC §3.1); pending_reinstall_id cleared"
        );
    } else {
        warn!(
            target = "orchestrator",
            "Reinstall: flip_to_in_progress for {modlist_id} did not persist \
             (see prior log); pending_reinstall_id cleared anyway — the \
             install proceeds, the entry stays Installed (returns to \
             Installed on clean exit via flip_to_installed). SPEC §13.14"
        );
    }
    flipped
}

#[cfg(test)]
mod tests {

    struct AmbientGuard(Option<std::path::PathBuf>);

    impl AmbientGuard {
        fn acquire() -> Self {
            Self(crate::app::mod_downloads::active_modlist_dir())
        }
    }

    impl Drop for AmbientGuard {
        fn drop(&mut self) {
            crate::app::mod_downloads::set_active_modlist_dir(self.0.take());
        }
    }
    use super::*;
    use crate::app::state::WizardState;

    #[test]
    fn ambient_guard_restores_previous_path_after_early_error_and_unwind() {
        let _ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient_guard = AmbientGuard::acquire();
        let previous = std::env::temp_dir().join("bio_start_hooks_guard_previous");
        crate::app::mod_downloads::set_active_modlist_dir(Some(previous.clone()));

        let fail = || -> Result<(), ()> {
            let _guard = AmbientGuard::acquire();
            crate::app::mod_downloads::set_active_modlist_dir(None);
            Err(())?;
            Ok(())
        };
        assert_eq!(fail(), Err(()));
        assert_eq!(
            crate::app::mod_downloads::active_modlist_dir(),
            Some(previous.clone())
        );

        let unwind = std::panic::catch_unwind(|| {
            let _guard = AmbientGuard::acquire();
            crate::app::mod_downloads::set_active_modlist_dir(None);
            panic!("exercise ambient restoration during unwind");
        });
        assert!(unwind.is_err());
        assert_eq!(
            crate::app::mod_downloads::active_modlist_dir(),
            Some(previous)
        );
    }

    #[test]
    fn variant_from_step5_mirrors_bio_label_logic() {
        let mut s = WizardState::default();
        assert_eq!(
            InstallButtonVariant::from_step5(&s, false),
            InstallButtonVariant::Install
        );

        s.step5.has_run_once = true;
        assert_eq!(
            InstallButtonVariant::from_step5(&s, false),
            InstallButtonVariant::Restart
        );

        s.step5.resume_available = true;
        assert_eq!(
            InstallButtonVariant::from_step5(&s, false),
            InstallButtonVariant::Resume
        );

        assert_eq!(
            InstallButtonVariant::from_step5(&s, true),
            InstallButtonVariant::Reinstall
        );
    }

    #[test]
    fn from_step5_and_reinstall_wires_pending_reinstall_id() {
        let s = WizardState::default();

        assert_eq!(
            InstallButtonVariant::from_step5_and_reinstall(&s, "MOD-A", None),
            InstallButtonVariant::Install
        );

        assert_eq!(
            InstallButtonVariant::from_step5_and_reinstall(&s, "MOD-A", Some("MOD-B")),
            InstallButtonVariant::Install,
            "a pending reinstall for a different modlist must not tag this one"
        );

        assert_eq!(
            InstallButtonVariant::from_step5_and_reinstall(&s, "MOD-A", Some("MOD-A")),
            InstallButtonVariant::Reinstall,
            "pending_reinstall_id == Some(this id) ⇒ Reinstall (SPEC §3.1)"
        );
    }

    use crate::registry::model::{Game, ModlistEntry, ModlistRegistry, ModlistState};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_registry_store(label: &str) -> (RegistryStore, std::path::PathBuf) {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join(format!(
                "bio_start_hooks_test_{}_{}_{}",
                std::process::id(),
                n,
                label
            ))
            .with_extension("json");
        (RegistryStore::new_with_path(&path), path)
    }

    fn installed_entry(id: &str) -> ModlistEntry {
        ModlistEntry {
            id: id.to_string(),
            name: "Polished EET".to_string(),
            game: Game::EET,
            state: ModlistState::Installed,
            latest_share_code: Some("BIO-MODLIST-V1:VERIFIED".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn reinstall_flip_at_install_click_flips_and_clears_when_reinstall() {
        let (store, path) = temp_registry_store("flip_happy");
        let mut registry = ModlistRegistry::default();
        registry.entries.push(installed_entry("REINSTALL0001"));
        let s = WizardState::default();
        let mut pending = Some("REINSTALL0001".to_string());

        let flipped = reinstall_flip_at_install_click(
            "REINSTALL0001",
            &s,
            &mut registry,
            &store,
            &mut pending,
        );

        assert!(flipped, "a real Reinstall route flips + persists");
        assert_eq!(
            registry.find("REINSTALL0001").unwrap().state,
            ModlistState::InProgress,
            "Installed → InProgress at Install-click (SPEC §3.1)"
        );
        assert_eq!(
            pending, None,
            "pending_reinstall_id cleared so a later frame cannot re-flip"
        );

        let again = reinstall_flip_at_install_click(
            "REINSTALL0001",
            &s,
            &mut registry,
            &store,
            &mut pending,
        );
        assert!(!again, "marker cleared ⇒ no-op (not a Reinstall anymore)");
        assert_eq!(
            registry.find("REINSTALL0001").unwrap().state,
            ModlistState::InProgress
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reinstall_flip_at_install_click_is_noop_without_pending() {
        let (store, path) = temp_registry_store("flip_nopending");
        let mut registry = ModlistRegistry::default();
        registry.entries.push(installed_entry("SOME-MODLIST"));
        let s = WizardState::default();
        let mut pending: Option<String> = None;

        let flipped = reinstall_flip_at_install_click(
            "SOME-MODLIST",
            &s,
            &mut registry,
            &store,
            &mut pending,
        );
        assert!(
            !flipped,
            "no pending_reinstall_id ⇒ not a Reinstall ⇒ no-op"
        );
        assert_eq!(
            registry.find("SOME-MODLIST").unwrap().state,
            ModlistState::Installed,
            "a non-Reinstall Install-Modlist paste must NOT flip state"
        );
        assert_eq!(pending, None);

        assert!(!path.exists());
    }

    #[test]
    fn reinstall_flip_at_install_click_pending_for_other_modlist_is_noop() {
        let (store, _path) = temp_registry_store("flip_other");
        let mut registry = ModlistRegistry::default();
        registry.entries.push(installed_entry("MOD-A"));
        let s = WizardState::default();
        let mut pending = Some("MOD-B".to_string());

        let flipped =
            reinstall_flip_at_install_click("MOD-A", &s, &mut registry, &store, &mut pending);
        assert!(
            !flipped,
            "pending is for MOD-B, not MOD-A ⇒ no-op for MOD-A"
        );
        assert_eq!(
            registry.find("MOD-A").unwrap().state,
            ModlistState::Installed
        );
        assert_eq!(
            pending,
            Some("MOD-B".to_string()),
            "MOD-B's pending marker is untouched (only MOD-B's own \
             Install-click consumes it)"
        );
    }

    #[test]
    fn write_install_start_artifacts_errs_cleanly_when_share_code_ungeneratable() {
        let _ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient_guard = AmbientGuard::acquire();
        let (store, store_path) = temp_registry_store("artifacts_pack_err");
        let mut registry = ModlistRegistry::default();
        registry.entries.push(installed_entry("MODLIST-ART-1"));
        let before = registry.find("MODLIST-ART-1").unwrap().clone();
        let s = WizardState::default();

        let r = write_install_start_artifacts("MODLIST-ART-1", &s, &mut registry, &store);

        assert!(
            r.is_err(),
            "ungeneratable share code ⇒ Err (SPEC §13.14 — caller must not \
             proceed-as-clean)"
        );

        let after = registry.find("MODLIST-ART-1").unwrap();
        assert_eq!(
            after.latest_share_code, before.latest_share_code,
            "Err before any entry mutation — latest_share_code untouched"
        );
        assert_eq!(
            after.install_started_at, before.install_started_at,
            "Err before any entry mutation — install_started_at untouched"
        );

        assert!(
            !store_path.exists(),
            "the §13.13 helper must not save the registry when it Errs early"
        );
    }

    #[test]
    fn write_install_start_artifacts_errs_when_modlist_not_in_registry() {
        let _ambient_lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient_guard = AmbientGuard::acquire();
        let (store, store_path) = temp_registry_store("artifacts_no_entry");
        let mut registry = ModlistRegistry::default();
        let s = WizardState::default();

        let r = write_install_start_artifacts("GHOST-MODLIST", &s, &mut registry, &store);

        let msg = r.expect_err("a missing registry entry must Err");
        assert!(
            msg.contains("GHOST-MODLIST") && msg.contains("not in registry"),
            "documented Err message naming the missing modlist; got: {msg}"
        );
        assert!(
            !store_path.exists(),
            "no registry save on the missing-entry early Err"
        );
    }

    #[test]
    fn global_mods_folder_override_returns_some_for_global_source_with_path() {
        let settings = Step1Settings {
            global_mods_folder: r"D:\GlobalMods".to_string(),
            ..Step1Settings::default()
        };
        let ctx = InstallStartCtx {
            settings: &settings,
            mods_source: ModsSource::GlobalModsFolder,
        };
        let result = global_mods_folder_override(&ctx);
        assert_eq!(result, Some(r"D:\GlobalMods".to_string()));
    }

    #[test]
    fn global_mods_folder_override_returns_none_when_the_global_folder_is_blank() {
        let settings = Step1Settings {
            global_mods_folder: "   ".to_string(),
            ..Step1Settings::default()
        };
        let ctx = InstallStartCtx {
            settings: &settings,
            mods_source: ModsSource::GlobalModsFolder,
        };
        let result = global_mods_folder_override(&ctx);
        assert_eq!(result, None);
    }

    #[test]
    fn global_mods_folder_override_returns_none_for_installation_folder_source() {
        let settings = Step1Settings {
            global_mods_folder: r"D:\GlobalMods".to_string(),
            ..Step1Settings::default()
        };
        let ctx = InstallStartCtx {
            settings: &settings,
            mods_source: ModsSource::InstallationFolder,
        };
        let result = global_mods_folder_override(&ctx);
        assert_eq!(result, None);
    }

    #[test]
    fn write_install_start_artifacts_with_code_stamps_the_entry_identity_onto_a_carried_code() {
        use crate::app::modlist_share::{ForkAncestor, preview_modlist_share_code};

        struct StoreFileGuard(std::path::PathBuf);
        impl Drop for StoreFileGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }

        let (store, store_path) = temp_registry_store("carried_identity");
        let _guard = StoreFileGuard(store_path);
        let mut registry = ModlistRegistry::default();
        registry.entries.push(ModlistEntry {
            id: "FORK-1".to_string(),
            name: "EET Essentials +++".to_string(),
            game: Game::EET,
            state: ModlistState::InProgress,
            author: Some("Xgatt".to_string()),
            forked_from: vec![ForkAncestor {
                name: "EET Essentials".to_string(),
                author: "BIO Team".to_string(),
            }],
            ..Default::default()
        });
        let parent_code = crate::app::modlist_share::encode_share_payload_text(
            r#"{
                "format_version": 1,
                "game_install": "EET",
                "install_mode": "start_from_scratch",
                "allow_auto_install": true,
                "name": "EET Essentials",
                "author": "BIO Team",
                "weidu_logs": { "bgee": "~MOD/MOD.TP2~ #0 #0 // A component" }
            }"#,
        )
        .expect("mint parent code");

        write_install_start_artifacts_with_code("FORK-1", &parent_code, &mut registry, &store)
            .expect("hook ok");

        let stored = registry
            .find("FORK-1")
            .unwrap()
            .latest_share_code
            .clone()
            .expect("code stored");
        let preview = preview_modlist_share_code(&stored).expect("preview");
        assert_eq!(preview.name.as_deref(), Some("EET Essentials +++"));
        assert_eq!(preview.author.as_deref(), Some("Xgatt"));
        assert_eq!(
            preview.forked_from,
            vec![ForkAncestor {
                name: "EET Essentials".to_string(),
                author: "BIO Team".to_string(),
            }]
        );
        assert!(!preview.allow_auto_install);
        assert_eq!(preview.bgee_entries, 1);
    }

    #[test]
    fn install_start_creates_the_destination_and_writes_the_code_file() {
        use crate::registry::share_code_file::IMPORT_CODE_FILENAME;

        struct TempRoot(std::path::PathBuf);
        impl Drop for TempRoot {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let root = TempRoot(std::env::temp_dir().join(format!(
            "bio_start_hooks_code_file_{}_{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        )));
        let destination = root.0.join("install here");
        let store = RegistryStore::new_with_path(root.0.join("registry.json"));
        let mut registry = ModlistRegistry::default();
        registry.entries.push(ModlistEntry {
            id: "RESUME000001".to_string(),
            name: "Resumed run".to_string(),
            game: Game::BGEE,
            state: ModlistState::InProgress,
            destination_folder: destination.to_string_lossy().into_owned(),
            ..Default::default()
        });
        let carried = crate::app::modlist_share::encode_share_payload_text(
            r#"{
                "format_version": 1,
                "game_install": "BGEE",
                "install_mode": "start_from_scratch",
                "name": "Resumed run",
                "weidu_logs": { "bgee": "~MOD/MOD.TP2~ #0 #0 // A component" }
            }"#,
        )
        .expect("mint code");

        write_install_start_artifacts_with_code("RESUME000001", &carried, &mut registry, &store)
            .expect("hook ok");

        let stored = registry
            .find("RESUME000001")
            .unwrap()
            .latest_share_code
            .clone()
            .expect("code stored");
        assert_eq!(
            std::fs::read_to_string(destination.join(IMPORT_CODE_FILENAME))
                .expect("the file is written into the created destination"),
            stored
        );
    }
    struct WorkingHookRoot(std::path::PathBuf);

    impl WorkingHookRoot {
        fn new() -> Self {
            let root = Self(std::env::temp_dir().join(format!(
                "bio_working_start_hook_{}_{}",
                std::process::id(),
                TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            )));
            crate::platform_defaults::set_config_dir_override(Some(root.0.join("config")));
            root
        }

        fn settings(&self) -> Step1Settings {
            Step1Settings {
                global_mods_folder: self.0.join("Global").to_string_lossy().into_owned(),
                mods_archive_folder: self.0.join("Archive").to_string_lossy().into_owned(),
                mods_backup_folder: self.0.join("Backup").to_string_lossy().into_owned(),
                ..Step1Settings::default()
            }
        }

        fn state(&self) -> WizardState {
            let settings = self.settings();
            let mut state = WizardState::default();
            state.step1.global_mods_folder = settings.global_mods_folder;
            state.step1.mods_archive_folder = settings.mods_archive_folder;
            state.step1.mods_backup_folder = settings.mods_backup_folder;
            state.step1.mods_folder = self
                .0
                .join("stale-workspace")
                .to_string_lossy()
                .into_owned();
            state
        }
    }

    impl Drop for WorkingHookRoot {
        fn drop(&mut self) {
            crate::platform_defaults::clear_config_dir_override_if(&self.0.join("config"));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn working_folders_start_hook_rejects_context_draft_and_prospective_overlap_before_artifacts() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient = AmbientGuard::acquire();
        let root = WorkingHookRoot::new();
        for scenario in 0..3 {
            let mut settings = root.settings();
            let mut state = root.state();
            let mut registry = ModlistRegistry::default();
            let destination = root.0.join("Installation");
            registry.entries.push(ModlistEntry {
                id: "WORKING00001".to_string(),
                game: Game::BGEE,
                destination_folder: destination.to_string_lossy().into_owned(),
                ..Default::default()
            });
            match scenario {
                0 => settings
                    .mods_archive_folder
                    .clone_from(&settings.global_mods_folder),
                1 => state
                    .step1
                    .global_mods_folder
                    .clone_from(&state.step1.mods_backup_folder),
                _ => {
                    state.step1.mods_archive_folder = destination
                        .join("mods/inside")
                        .to_string_lossy()
                        .into_owned();
                }
            }
            let before_state = state.step1.clone();
            let before_registry = serde_json::to_value(&registry).unwrap();
            let before_ambient = crate::app::mod_downloads::active_modlist_dir();
            let store = RegistryStore::new_with_path(root.0.join("registry.json"));
            let ctx = InstallStartCtx {
                settings: &settings,
                mods_source: ModsSource::InstallationFolder,
            };
            let error = on_install_start(
                "WORKING00001",
                InstallButtonVariant::Install,
                InstallWorkflow::FreshCreate,
                &mut state,
                &mut registry,
                &store,
                &ctx,
            )
            .unwrap_err();
            assert!(error.contains("must be separate"));
            assert_eq!(state.step1, before_state);
            assert_eq!(serde_json::to_value(&registry).unwrap(), before_registry);
            assert_eq!(
                crate::app::mod_downloads::active_modlist_dir(),
                before_ambient
            );
            assert!(!root.0.exists());
        }
    }

    #[test]
    fn working_folders_start_hook_validates_prospective_folder_instead_of_stale_workspace() {
        let root = WorkingHookRoot::new();
        let settings = root.settings();
        let mut state = root.state();
        state
            .step1
            .mods_folder
            .clone_from(&state.step1.mods_archive_folder);
        let mut registry = ModlistRegistry::default();
        registry.entries.push(ModlistEntry {
            id: "WORKING00002".to_string(),
            game: Game::BGEE,
            destination_folder: root.0.join("Installation").to_string_lossy().into_owned(),
            ..Default::default()
        });
        for mods_source in [ModsSource::InstallationFolder, ModsSource::GlobalModsFolder] {
            let ctx = InstallStartCtx {
                settings: &settings,
                mods_source,
            };
            validate_start_working_folders("WORKING00002", &state, &registry, &ctx).unwrap();
            assert!(!root.0.exists());
        }
    }
}
