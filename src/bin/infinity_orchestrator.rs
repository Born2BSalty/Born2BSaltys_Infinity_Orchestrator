// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Result, anyhow};
use clap::Parser;
use eframe::egui;

use bio::ui::orchestrator::OrchestratorApp;
use bio::ui::shared::redesign_fonts::install_redesign_fonts;

const APP_TITLE: &str = concat!("Infinity Orchestrator (beta) v", env!("CARGO_PKG_VERSION"));

const WINDOW_WIDTH: f32 = 1280.0;
const WINDOW_HEIGHT: f32 = 820.0;
const WINDOW_MIN_WIDTH: f32 = 1024.0;
const WINDOW_MIN_HEIGHT: f32 = 700.0;

#[derive(Parser, Debug)]
#[command(name = "BIO")]
#[command(version)]
#[command(about = "Infinity Orchestrator — the redesigned BIO frontend (beta)")]
struct OrchestratorCli {
    #[arg(long, default_value = "info")]
    log_level: String,
    #[arg(short = 'd', long, default_value_t = false)]
    dev_mode: bool,
}

fn main() -> Result<()> {
    let cli = OrchestratorCli::parse();
    bio::logging::setup::init(&cli.log_level)?;

    let settings_store = bio::settings::store::SettingsStore::new_default();
    log_legacy_step1_outcome(bio::settings::legacy_step1::migrate_legacy_step1_in_file(
        settings_store.path(),
    ));
    match bio::settings::migrate_general::fold_legacy_general_settings(&settings_store) {
        bio::settings::migrate_general::LegacyGeneralOutcome::NoLegacyFile => {}
        bio::settings::migrate_general::LegacyGeneralOutcome::Merged => {
            tracing::info!(
                target = "orchestrator",
                "folded bio_redesign_settings.json into bio_settings.json"
            );
        }
        bio::settings::migrate_general::LegacyGeneralOutcome::LegacyUnreadable(Some(backup)) => {
            tracing::warn!(
                target = "orchestrator",
                "legacy general settings file unreadable, backed up to {}",
                backup.display()
            );
        }
        bio::settings::migrate_general::LegacyGeneralOutcome::LegacyUnreadable(None) => {
            tracing::warn!(
                target = "orchestrator",
                "legacy general settings file unreadable and could not be moved aside; it stays in place"
            );
        }
        bio::settings::migrate_general::LegacyGeneralOutcome::MergedFileUnreadable(backup) => {
            tracing::warn!(
                target = "orchestrator",
                "bio_settings.json was unreadable during legacy general merge, backed up to {}",
                backup.display()
            );
        }
        bio::settings::migrate_general::LegacyGeneralOutcome::SaveFailed(err) => {
            tracing::warn!(
                target = "orchestrator",
                "failed saving merged settings during legacy general migration: {err}"
            );
        }
    }

    bio::app::config_folders_migrate::relocate_config_files_at_launch();
    bio::app::mod_downloads_migrate::migrate_source_files_at_launch();

    let options = native_options();

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| {
            install_redesign_fonts(&cc.egui_ctx);
            Ok(Box::new(OrchestratorApp::new(cli.dev_mode)))
        }),
    )
    .map_err(|err| anyhow!("failed to launch Infinity Orchestrator: {err}"))?;

    Ok(())
}

fn native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        system_font_fallback: false,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([WINDOW_WIDTH, WINDOW_HEIGHT])
            .with_min_inner_size([WINDOW_MIN_WIDTH, WINDOW_MIN_HEIGHT])
            .with_icon(app_icon())
            .with_decorations(cfg!(target_os = "windows"))
            .with_resizable(true),
        ..Default::default()
    }
}

fn log_legacy_step1_outcome(
    outcome: Result<bio::settings::legacy_step1::LegacyStep1Outcome, String>,
) {
    match outcome {
        Ok(bio::settings::legacy_step1::LegacyStep1Outcome::NoChange) => {}
        Ok(bio::settings::legacy_step1::LegacyStep1Outcome::Migrated {
            moved_mods_folder,
            stripped_keys,
        }) => {
            if let Some(folder) = moved_mods_folder {
                tracing::info!(
                    target = "orchestrator",
                    "moved the legacy mods folder {folder} into the Global mods folder"
                );
            }
            tracing::info!(
                target = "orchestrator",
                "removed {stripped_keys} per-list keys from bio_settings.json"
            );
        }
        Err(err) => tracing::warn!(
            target = "orchestrator",
            "legacy Step 1 settings migration failed: {err}"
        ),
    }
}

fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png"))
        .expect("assets/icon.png must be a valid PNG icon")
}

#[cfg(test)]
mod native_window_tests {
    use super::*;

    #[test]
    fn native_window_options_keep_identity_and_normal_startup() {
        let options = native_options();
        assert_eq!(options.viewport.inner_size, Some(egui::vec2(1280.0, 820.0)));
        assert_eq!(
            options.viewport.min_inner_size,
            Some(egui::vec2(1024.0, 700.0))
        );
        assert_eq!(
            options.viewport.decorations,
            Some(cfg!(target_os = "windows"))
        );
        assert_eq!(options.viewport.resizable, Some(true));
        assert_ne!(options.viewport.maximized, Some(true));
        assert_ne!(options.viewport.fullscreen, Some(true));
        assert_eq!(
            APP_TITLE,
            concat!("Infinity Orchestrator (beta) v", env!("CARGO_PKG_VERSION"))
        );
        let icon = options.viewport.icon.expect("production icon");
        let original = app_icon();
        assert_eq!(icon.width, original.width);
        assert_eq!(icon.height, original.height);
        assert_eq!(icon.rgba, original.rgba);
    }
}
