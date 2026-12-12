// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::BTreeMap;

use eframe::egui;

use crate::app::source_form::SourceForm;
use crate::ui::orchestrator::widgets::{BtnOpts, redesign_btn};
use crate::ui::shared::redesign_tokens::{
    ThemePalette, redesign_border_soft, redesign_input_bg, redesign_text_muted,
    redesign_text_primary,
};

use super::versions_form;

pub(super) fn render(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    configured: &[String],
) {
    ui.horizontal(|ui| {
        ui.label(label("Categories", palette, true));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if button(ui, palette, "Clear categories").clicked() {
                form.kept.categories.clear();
                form.category_editor.clear_requested = true;
            }
        });
    });
    ui.add_space(6.0);
    let available = choices(form, configured);
    let response = render_input(ui, palette, form, &available);
    ui.add_space(10.0);
    if let Some(category) = render_cloud(ui, palette, form, &available) {
        form.add_category(&category);
        form.category_editor.input.clear();
        response.request_focus();
    }
}

fn label(value: &str, palette: ThemePalette, muted: bool) -> egui::RichText {
    egui::RichText::new(value)
        .size(12.0)
        .family(egui::FontFamily::Name("poppins_light".into()))
        .color(if muted {
            redesign_text_muted(palette)
        } else {
            redesign_text_primary(palette)
        })
}

fn button(ui: &mut egui::Ui, palette: ThemePalette, text: &str) -> egui::Response {
    redesign_btn(
        ui,
        palette,
        text,
        BtnOpts {
            small: true,
            ..Default::default()
        },
    )
}

fn chip(ui: &egui::Ui, palette: ThemePalette, value: &str, width: f32) -> egui::Button<'static> {
    let text: egui::WidgetText = label(value, palette, false).into();
    egui::Button::new(text.into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        width,
        egui::TextStyle::Button,
    ))
}

fn render_cloud(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    available: &BTreeMap<String, String>,
) -> Option<String> {
    let mut remove = None;
    let mut add = None;
    let query = form.category_editor.input.trim().to_lowercase();
    let padding = ui.spacing().button_padding.x;
    let width = 2.0_f32.mul_add(-padding, ui.available_width()).max(1.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        for (index, category) in form.kept.categories.iter().enumerate() {
            if ui
                .add(
                    chip(ui, palette, &format!("{category}  ×"), width)
                        .fill(redesign_border_soft(palette)),
                )
                .on_hover_text(format!("Remove {category}"))
                .clicked()
            {
                remove = Some(index);
            }
        }
        for (key, value) in available {
            if key.contains(&query)
                && !form
                    .kept
                    .categories
                    .iter()
                    .any(|category| category.trim().to_lowercase() == *key)
                && ui
                    .add(
                        chip(ui, palette, value, width)
                            .fill(redesign_input_bg(palette))
                            .stroke(egui::Stroke::new(1.0_f32, redesign_border_soft(palette))),
                    )
                    .clicked()
            {
                add = Some(value.clone());
            }
        }
        if !query.is_empty() && !available.contains_key(&query) {
            let value = form.category_editor.input.trim();
            if ui
                .add(
                    chip(ui, palette, value, width)
                        .fill(redesign_input_bg(palette))
                        .stroke(egui::Stroke::new(1.0_f32, redesign_border_soft(palette))),
                )
                .clicked()
            {
                add = Some(value.to_string());
            }
        }
    });
    if let Some(index) = remove {
        form.kept.categories.remove(index);
    }
    add
}

fn choices(form: &SourceForm, configured: &[String]) -> BTreeMap<String, String> {
    let mut choices = BTreeMap::new();
    for value in configured
        .iter()
        .chain(&form.category_editor.original)
        .chain(&form.kept.categories)
    {
        let label = value.trim();
        if !label.is_empty() {
            choices
                .entry(label.to_lowercase())
                .or_insert_with(|| label.to_string());
        }
    }
    choices
}

fn render_input(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    available: &BTreeMap<String, String>,
) -> egui::Response {
    let width = ui.available_width();
    let response = versions_form::text_field(
        ui,
        palette,
        &mut form.category_editor.input,
        "Find or add a category…",
        false,
        width,
    );
    let enter = (response.has_focus() || response.lost_focus())
        && ui.input(|input| input.key_pressed(egui::Key::Enter));
    if enter {
        let input = std::mem::take(&mut form.category_editor.input);
        let value = available
            .get(&input.trim().to_lowercase())
            .map_or_else(|| input.trim(), String::as_str);
        form.add_category(value);
        response.request_focus();
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_chips_wrap_at_full_cloud_width() {
        let long = "A deliberately long category name that exceeds a narrow panel";
        let labels = [
            "Tweaks", "Rules", "BG1", "BG2", "BGEE", "SoD", "BG2EE", "EET", "Tutu", "BGT", "IWD",
            "IWDEE", long,
        ];
        for width in [180.0_f32, 319.0, 547.0] {
            for mode in 0..3 {
                let ctx = egui::Context::default();
                crate::ui::shared::redesign_fonts::install_redesign_fonts(&ctx);
                let mut form = crate::app::source_form::from_source(
                    &crate::app::mod_downloads::ModDownloadSource::default(),
                    crate::app::source_form::SourceFormIdentity::default(),
                    crate::app::step2_action::ModSourceEditDestination::GlobalDefault,
                    "category-wrap-fixture",
                );
                if mode != 0 {
                    form.kept.categories = labels.iter().map(|value| (*value).to_owned()).collect();
                }
                if mode == 2 {
                    form.category_editor.input =
                        "Custom category with another deliberately long readable name".to_owned();
                }
                let available = labels
                    .iter()
                    .map(|value| (value.to_lowercase(), (*value).to_owned()))
                    .collect();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0));
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let _ = render_cloud(ui, ThemePalette::Dark, &mut form, &available);
                        });
                    },
                );
                output.textures_delta.clear();
                let texts: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) => Some(text),
                        _ => None,
                    })
                    .collect();
                assert_eq!(texts.len(), labels.len() + usize::from(mode == 2));
                for text in texts {
                    let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                    assert!(bounds.left() >= 0.0 && bounds.right() <= width);
                    assert!(
                        text.galley.rows.len() <= if text.galley.text().len() > 30 { 6 } else { 1 }
                    );
                }
            }
        }
    }
}
