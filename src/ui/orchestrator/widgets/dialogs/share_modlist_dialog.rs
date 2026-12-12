// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::registry::share_author::{USER_NAME_RULE_HINT, user_name_is_valid};
use crate::ui::orchestrator::widgets::{BtnOpts, InputOpts, redesign_btn, redesign_text_input};
use crate::ui::shared::redesign_tokens::{
    REDESIGN_BORDER_RADIUS_U8, REDESIGN_BORDER_WIDTH_PX, ThemePalette, redesign_border_strong,
    redesign_error, redesign_input_bg, redesign_shell_bg, redesign_text_faint, redesign_text_muted,
    redesign_text_primary,
};

pub struct ShareModlistDialog<'a> {
    pub id_salt: &'a str,
    pub modlist_name: &'a str,
    pub has_code: bool,
    pub name_prompt: Option<&'a mut String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShareOutcome {
    #[default]
    Pending,
    ExportFile,
    CopyCode,
    Closed,
}

const MAX_WIDTH_PX: f32 = 460.0;

#[must_use]
pub fn render(
    ctx: &egui::Context,
    palette: ThemePalette,
    dialog: &mut ShareModlistDialog<'_>,
) -> ShareOutcome {
    let mut outcome = ShareOutcome::Pending;

    let frame = egui::Frame::default()
        .fill(redesign_shell_bg(palette))
        .stroke(egui::Stroke::new(
            REDESIGN_BORDER_WIDTH_PX,
            redesign_border_strong(palette),
        ))
        .corner_radius(egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8))
        .inner_margin(egui::Margin::same(18));

    egui::Window::new("Share this modlist")
        .id(egui::Id::unique((
            "orchestrator_share_modlist_dialog",
            dialog.id_salt,
        )))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_max_width(MAX_WIDTH_PX);

            render_header(ui, palette, dialog.modlist_name);

            let prompt_invalid = dialog.name_prompt.as_deref_mut().is_some_and(|name| {
                render_name_prompt(ui, palette, name);
                !user_name_is_valid(name)
            });
            let enabled = dialog.has_code && !prompt_invalid;

            if let Some(choice) = render_export_choice(ui, palette, enabled) {
                outcome = choice;
            }

            ui.add_space(12.0);

            if let Some(choice) = render_copy_choice(ui, palette, enabled) {
                outcome = choice;
            }

            if !dialog.has_code {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("No share code yet for this modlist.")
                        .size(12.0)
                        .color(redesign_text_faint(palette)),
                );
            }

            ui.add_space(14.0);

            if render_footer(ui, palette) {
                outcome = ShareOutcome::Closed;
            }
        });

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        outcome = ShareOutcome::Closed;
    }

    outcome
}

fn render_header(ui: &mut egui::Ui, palette: ThemePalette, modlist_name: &str) {
    ui.label(
        egui::RichText::new("Share this modlist")
            .size(15.0)
            .family(egui::FontFamily::Name("poppins_medium".into()))
            .color(redesign_text_primary(palette)),
    );
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(modlist_name)
            .size(13.0)
            .color(redesign_text_muted(palette)),
    );
    ui.add_space(14.0);
}

fn render_name_prompt(ui: &mut egui::Ui, palette: ThemePalette, name: &mut String) {
    ui.label(
        egui::RichText::new("Your name")
            .size(13.0)
            .family(egui::FontFamily::Name("poppins_medium".into()))
            .color(redesign_text_primary(palette)),
    );
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(
            "Needed to share. You'll be credited as the author; saved to Settings.",
        )
        .size(12.0)
        .family(egui::FontFamily::Name("poppins_light".into()))
        .color(redesign_text_muted(palette)),
    );
    ui.add_space(6.0);
    let margin = egui::Margin::symmetric(8, 4);
    let _response = redesign_text_input(
        ui,
        palette,
        InputOpts {
            edit: egui::TextEdit::singleline(name)
                .font(egui::FontId::new(
                    14.0,
                    egui::FontFamily::Name("poppins_medium".into()),
                ))
                .text_color(redesign_text_primary(palette))
                .background_color(redesign_input_bg(palette))
                .margin(margin)
                .hint_text(
                    egui::RichText::new("e.g. Xgatt")
                        .size(14.0)
                        .family(egui::FontFamily::Name("poppins_medium".into()))
                        .color(redesign_text_faint(palette)),
                ),
            margin,
            size: egui::vec2(ui.available_width(), 28.0),
            border: None,
        },
    );
    ui.add_space(4.0);
    render_user_name_rule(ui, palette, name);
    ui.add_space(14.0);
}

pub fn render_user_name_rule(ui: &mut egui::Ui, palette: ThemePalette, name: &str) {
    let color = if !name.trim().is_empty() && !user_name_is_valid(name) {
        redesign_error(palette)
    } else {
        redesign_text_muted(palette)
    };
    ui.add(
        egui::Label::new(
            egui::RichText::new(USER_NAME_RULE_HINT)
                .size(12.0)
                .family(egui::FontFamily::Name("poppins_light".into()))
                .color(color),
        )
        .wrap_mode(egui::TextWrapMode::Extend),
    );
}

fn render_export_choice(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    enabled: bool,
) -> Option<ShareOutcome> {
    let clicked = redesign_btn(
        ui,
        palette,
        "Export modlist file",
        BtnOpts {
            primary: true,
            block: true,
            disabled: !enabled,
            ..Default::default()
        },
    )
    .clicked();

    ui.label(
        egui::RichText::new(
            "Saves a .biolist file with everything needed to reinstall this list. \
             Send it, upload it, or submit it to the gallery. \
             Plain WeiDU logs do not carry BIO parser phrase metadata.",
        )
        .size(12.0)
        .family(egui::FontFamily::Name("poppins_light".into()))
        .color(redesign_text_muted(palette)),
    );

    clicked.then_some(ShareOutcome::ExportFile)
}

fn render_copy_choice(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    enabled: bool,
) -> Option<ShareOutcome> {
    let clicked = redesign_btn(
        ui,
        palette,
        "Copy share code",
        BtnOpts {
            block: true,
            disabled: !enabled,
            ..Default::default()
        },
    )
    .clicked();

    ui.label(
        egui::RichText::new(
            "A text code you can paste into a chat. Long lists make long codes; \
             the file is easier to hand around.",
        )
        .size(12.0)
        .family(egui::FontFamily::Name("poppins_light".into()))
        .color(redesign_text_muted(palette)),
    );

    clicked.then_some(ShareOutcome::CopyCode)
}

fn render_footer(ui: &mut egui::Ui, palette: ThemePalette) -> bool {
    let mut close_clicked = false;
    let footer_h = 30.0;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), footer_h),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            close_clicked = redesign_btn(
                ui,
                palette,
                "Close",
                BtnOpts {
                    small: true,
                    ..Default::default()
                },
            )
            .clicked();
        },
    );
    close_clicked
}
