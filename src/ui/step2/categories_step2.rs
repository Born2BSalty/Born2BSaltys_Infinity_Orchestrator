// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;

use crate::app::game_authority::{self, GameSlot};
use crate::app::mod_downloads::{self, ModDownloadsLoad, normalize_mod_download_tp2};
use crate::app::state::{Step2ModState, Step2State};
use crate::ui::shared::redesign_tokens::{
    ThemePalette, redesign_accent, redesign_border_soft, redesign_hover_overlay,
    redesign_text_muted, redesign_text_primary,
};
use crate::ui::shared::selected_row::selected_row_fill;

#[derive(Debug, Clone)]
pub(super) struct CategoryRow {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) count: usize,
}

pub(super) struct CategoryIndex {
    rows: Vec<CategoryRow>,
    memberships: BTreeMap<String, BTreeSet<String>>,
    all_count: usize,
}

impl CategoryIndex {
    pub(super) fn from_load(mods: &[Step2ModState], load: &ModDownloadsLoad) -> Self {
        let mut rows = BTreeMap::<String, CategoryRow>::new();
        let mut memberships = BTreeMap::new();
        for mod_state in mods {
            let tp2 = normalize_mod_download_tp2(&mod_state.tp_file);
            let values = load.categories.get(&tp2).cloned().unwrap_or_else(|| {
                load.find_sources(&mod_state.tp_file)
                    .first()
                    .map_or_else(Vec::new, |source| source.categories.clone())
            });
            let mut keys = BTreeSet::new();
            for value in values {
                let label = value.trim();
                if label.is_empty() {
                    continue;
                }
                let key = label.to_lowercase();
                let row = rows.entry(key.clone()).or_insert_with(|| CategoryRow {
                    key: key.clone(),
                    label: label.to_string(),
                    count: 0,
                });
                if label < row.label.as_str() {
                    row.label = label.to_string();
                }
                if keys.insert(key) {
                    row.count += 1;
                }
            }
            memberships.insert(tp2, keys);
        }
        Self {
            rows: rows.into_values().collect(),
            memberships,
            all_count: mods.len(),
        }
    }

    pub(super) const fn rows(&self) -> &[CategoryRow] {
        self.rows.as_slice()
    }

    pub(super) const fn all_count(&self) -> usize {
        self.all_count
    }

    pub(super) fn matches(&self, tp_file: &str, category: Option<&str>) -> bool {
        let Some(category) = category else {
            return true;
        };
        let category = category.trim().to_lowercase();
        self.memberships
            .get(&normalize_mod_download_tp2(tp_file))
            .is_some_and(|keys| keys.contains(&category))
    }

    pub(super) fn normalize_filter(&self, step2: &mut Step2State) {
        if !step2.categories.open {
            step2.categories.filter = None;
            return;
        }
        if let Some(selected) = &step2.categories.filter {
            let key = selected.trim().to_lowercase();
            step2.categories.filter = self.rows.iter().any(|row| row.key == key).then_some(key);
        }
    }
}

type FileStamp = (u64, u128);
type MetadataKey = (PathBuf, Option<PathBuf>, FileStamp, FileStamp);

#[derive(Clone)]
struct MetadataCache {
    key: MetadataKey,
    loaded: Arc<ModDownloadsLoad>,
}

fn file_stamp(path: &Path) -> FileStamp {
    let Ok(metadata) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_nanos());
    (metadata.len(), modified)
}

fn cached_metadata(ctx: &egui::Context) -> Arc<ModDownloadsLoad> {
    let user_path = mod_downloads::mod_downloads_user_path();
    let modlist_path = mod_downloads::active_modlist_downloads_path();
    let user_stamp = file_stamp(&user_path);
    let modlist_stamp = modlist_path.as_deref().map_or((0, 0), file_stamp);
    let key = (user_path, modlist_path, user_stamp, modlist_stamp);
    let id = egui::Id::new("step2_category_metadata");
    if let Some(cache) = ctx.data(|data| data.get_temp::<MetadataCache>(id))
        && cache.key == key
    {
        return cache.loaded;
    }
    let loaded = Arc::new(mod_downloads::load_mod_download_sources());
    ctx.data_mut(|data| {
        data.insert_temp(
            id,
            MetadataCache {
                key,
                loaded: loaded.clone(),
            },
        );
    });
    loaded
}

pub(super) fn index_for_state(ctx: &egui::Context, step2: &Step2State) -> CategoryIndex {
    let mods = match game_authority::slot_for_tab(&step2.active_game_tab) {
        GameSlot::First => &step2.bgee_mods,
        GameSlot::Second => &step2.bg2ee_mods,
    };
    CategoryIndex::from_load(mods, &cached_metadata(ctx))
}

pub(super) fn render_header(ui: &mut egui::Ui, step2: &mut Step2State, palette: ThemePalette) {
    ui.horizontal(|ui| {
        if step2.categories.open {
            ui.label(
                egui::RichText::new("Categories")
                    .size(12.0)
                    .color(redesign_text_muted(palette)),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if step2.categories.open {
                "Hide categories"
            } else {
                "Show categories"
            };
            let response = ui.add_sized(egui::vec2(24.0, 20.0), egui::Button::new("").small());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
            });
            let painter = ui.painter();
            let center = response.rect.center();
            let stroke = egui::Stroke::new(1.0_f32, redesign_text_muted(palette));
            for offset in [-4.0, 0.0, 4.0] {
                painter.circle_filled(center + egui::vec2(-5.0, offset), 1.0, stroke.color);
                painter.line_segment(
                    [
                        center + egui::vec2(-1.0, offset),
                        center + egui::vec2(6.0, offset),
                    ],
                    stroke,
                );
            }
            if response.on_hover_text(label).clicked() {
                step2.categories.open = !step2.categories.open;
                step2.categories.filter = None;
            }
        });
    });
}
pub(super) fn render_sidebar(
    ui: &mut egui::Ui,
    step2: &mut Step2State,
    index: &CategoryIndex,
    palette: ThemePalette,
) {
    egui::ScrollArea::vertical()
        .id_salt("step2_categories_scroll")
        .max_height(ui.available_height())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if category_row(
                ui,
                palette,
                "All",
                index.all_count(),
                step2.categories.filter.is_none(),
            )
            .clicked()
            {
                step2.categories.filter = None;
            }
            for row in index.rows() {
                ui.push_id(&row.key, |ui| {
                    let selected = step2.categories.filter.as_deref() == Some(row.key.as_str());
                    if category_row(ui, palette, &row.label, row.count, selected).clicked() {
                        step2.categories.filter = Some(row.key.clone());
                    }
                });
            }
        });
}

fn category_row(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    label: &str,
    count: usize,
    selected: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    if ui.is_rect_visible(rect) {
        if selected {
            let fill = selected_row_fill(palette).unwrap_or_else(|| ui.visuals().selection.bg_fill);
            ui.painter().rect_filled(rect, 2.0, fill);
            ui.painter().line_segment(
                [rect.left_top(), rect.left_bottom()],
                egui::Stroke::new(2.0_f32, redesign_accent(palette)),
            );
        } else if response.hovered() {
            ui.painter()
                .rect_filled(rect, 2.0, redesign_hover_overlay(palette));
        }
        let count_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 18.0, rect.center().y),
            egui::vec2(28.0, 17.0),
        );
        ui.painter()
            .rect_filled(count_rect, 4.0, redesign_border_soft(palette));
        ui.painter().text(
            count_rect.center(),
            egui::Align2::CENTER_CENTER,
            count,
            egui::FontId::new(11.0, egui::FontFamily::Name("poppins_light".into())),
            redesign_text_muted(palette),
        );
        let text_rect = egui::Rect::from_min_max(
            rect.min + egui::vec2(8.0, 0.0),
            egui::pos2(count_rect.left() - 4.0, rect.bottom()),
        );
        ui.painter()
            .with_clip_rect(ui.clip_rect().intersect(text_rect))
            .text(
                egui::pos2(text_rect.left(), text_rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::new(12.0, egui::FontFamily::Name("poppins_light".into())),
                redesign_text_primary(palette),
            );
    }
    response
}
