// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::platform_defaults::app_config_file;
use crate::settings::model::AppSettings;

pub const SETTINGS_FILE_NAME: &str = "bio_settings.json";

#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    #[must_use]
    pub fn new_default() -> Self {
        let path = app_config_file(SETTINGS_FILE_NAME, ".");
        Self { path }
    }

    #[must_use]
    pub fn new_with_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<AppSettings> {
        let raw = std::fs::read_to_string(&self.path)
            .with_context(|| format!("failed reading settings file {}", self.path.display()))?;
        let settings = serde_json::from_str::<AppSettings>(&raw)
            .with_context(|| format!("failed parsing settings file {}", self.path.display()))?;
        Ok(settings)
    }

    pub fn backup_corrupt_file(&self) -> std::io::Result<PathBuf> {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let new_path = self.path.with_extension(format!("json.corrupt-{ts}"));
        std::fs::rename(&self.path, &new_path)?;
        Ok(new_path)
    }

    pub fn save(&self, settings: &AppSettings) -> Result<()> {
        super::working_folders::validate(
            &settings.step1.global_mods_folder,
            &settings.step1.mods_archive_folder,
            &settings.step1.mods_backup_folder,
        )
        .map_err(anyhow::Error::msg)?;
        let raw =
            serde_json::to_string_pretty(settings).context("failed serializing settings json")?;
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("failed creating settings directory {}", parent.display())
            })?;
        }
        let tmp_path = self.path.with_extension("json.tmp");
        std::fs::write(&tmp_path, raw.as_bytes())
            .with_context(|| format!("failed writing settings tmp {}", tmp_path.display()))?;
        std::fs::rename(&tmp_path, &self.path)
            .with_context(|| format!("failed renaming settings file to {}", self.path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static C: AtomicU64 = AtomicU64::new(0);

    fn temp_path(label: &str) -> PathBuf {
        let n = C.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "bio_settings_test_{}_{}_{}.json",
            std::process::id(),
            n,
            label
        ))
    }

    #[test]
    fn load_missing_returns_err() {
        let path = temp_path("missing");
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new_with_path(&path);
        assert!(store.load().is_err(), "missing file is an Err");
    }

    #[test]
    fn round_trip() {
        let path = temp_path("round_trip");
        let store = SettingsStore::new_with_path(&path);
        let s = AppSettings {
            exe_fingerprint: "abc".to_string(),
            ..Default::default()
        };
        store.save(&s).expect("save");
        let s2 = store.load().expect("load");
        assert_eq!(s2.exe_fingerprint, "abc");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn corrupt_file_returns_err_and_load_stays_pure() {
        let path = temp_path("corrupt");
        std::fs::write(&path, b"{ not json").expect("write garbage");
        let store = SettingsStore::new_with_path(&path);
        assert!(store.load().is_err(), "corrupt file is an Err");

        let still_there = std::fs::read_to_string(&path).expect("file intact");
        assert_eq!(still_there, "{ not json");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn backup_corrupt_file_renames_to_unix_ts_suffix() {
        let path = temp_path("backup");
        std::fs::write(&path, b"{ bad").expect("write");
        let store = SettingsStore::new_with_path(&path);
        let new_path = store.backup_corrupt_file().expect("rename");
        assert!(!path.exists(), "original moved aside");
        assert!(new_path.exists(), "backup created");
        let name = new_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        assert!(
            name.contains("corrupt-"),
            "name `{name}` has timestamp suffix"
        );
        let _ = std::fs::remove_file(&new_path);
    }

    struct WorkingStoreRoot(PathBuf);

    impl WorkingStoreRoot {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!(
                "bio_working_store_{}_{}",
                std::process::id(),
                C.fetch_add(1, Ordering::Relaxed)
            )))
        }

        fn settings(&self) -> AppSettings {
            let mut settings = AppSettings::default();
            settings.step1.global_mods_folder = self.0.join("Mods").to_string_lossy().into_owned();
            settings.step1.mods_archive_folder =
                self.0.join("Archive").to_string_lossy().into_owned();
            settings.step1.mods_backup_folder =
                self.0.join("Backup").to_string_lossy().into_owned();
            settings
        }
    }

    impl Drop for WorkingStoreRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn working_folders_store_blocks_invalid_before_io_and_preserves_last_good_file() {
        let root = WorkingStoreRoot::new();
        let path = root.0.join("settings/bio_settings.json");
        let store = SettingsStore::new_with_path(&path);
        let valid = root.settings();
        let mut invalid = valid.clone();
        invalid
            .step1
            .mods_archive_folder
            .clone_from(&invalid.step1.global_mods_folder);
        assert!(
            store
                .save(&invalid)
                .unwrap_err()
                .to_string()
                .contains("must be separate")
        );
        assert!(!root.0.exists());
        store.save(&valid).unwrap();
        let before = std::fs::read(&path).unwrap();
        for nested in [false, true] {
            invalid.step1.mods_backup_folder = if nested {
                Path::new(&valid.step1.mods_archive_folder)
                    .join("inside")
                    .to_string_lossy()
                    .into_owned()
            } else {
                valid.step1.mods_archive_folder.clone()
            };
            invalid
                .step1
                .global_mods_folder
                .clone_from(&valid.step1.global_mods_folder);
            invalid
                .step1
                .mods_archive_folder
                .clone_from(&valid.step1.mods_archive_folder);
            assert!(store.save(&invalid).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert!(!path.with_extension("json.tmp").exists());
        }
        assert_eq!(store.load().unwrap(), valid);
    }

    #[test]
    fn working_folders_store_load_keeps_invalid_configuration_repairable() {
        let root = WorkingStoreRoot::new();
        let path = root.0.join("settings.json");
        let mut settings = root.settings();
        settings
            .step1
            .mods_backup_folder
            .clone_from(&settings.step1.mods_archive_folder);
        std::fs::create_dir_all(&root.0).unwrap();
        let raw = serde_json::to_string(&settings).unwrap();
        std::fs::write(&path, &raw).unwrap();
        let store = SettingsStore::new_with_path(&path);
        assert_eq!(store.load().unwrap(), settings);
        assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
        assert!(store.save(&settings).is_err());
    }
}
