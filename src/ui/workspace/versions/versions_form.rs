// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::app::app_step2_router::is_new_mod_form;
use crate::app::github_release_list::{CachedRelease, ReleaseListState, ReleaseListStatus};
use crate::app::source_form::{self, AssetPick, Follow, SourceForm, SourceKind};
use crate::app::step2_action::ModSourceEditDestination;
use crate::ui::orchestrator::widgets::{BtnOpts, InputOpts, redesign_btn, redesign_text_input};
use crate::ui::shared::redesign_tokens::{
    REDESIGN_BORDER_RADIUS_U8, REDESIGN_BORDER_WIDTH_PX, ThemePalette, redesign_accent,
    redesign_border_soft, redesign_border_strong, redesign_chrome_bg, redesign_hover_overlay,
    redesign_input_bg, redesign_pill_text, redesign_shell_bg, redesign_text_faint,
    redesign_text_muted, redesign_text_primary, redesign_warning,
};

use super::{versions_categories, versions_icons};

const FIELD_H: f32 = 36.0;
const FIELD_MARGIN: egui::Margin = egui::Margin {
    left: 10,
    right: 10,
    top: 9,
    bottom: 9,
};
const SOURCE_KIND_W: f32 = 170.0;
const ROW_GAP: f32 = 16.0;
const FIELD_LABEL_GAP: f32 = 6.0;
const TOGGLE_TRACK_W: f32 = 32.0;
const TOGGLE_TRACK_H: f32 = 18.0;

pub(crate) struct FormEnv<'a> {
    pub(crate) has_modlist_destination: bool,
    pub(crate) logged_in: bool,
    pub(crate) release_list: &'a ReleaseListState,
    pub(crate) category_options: &'a [String],
}

#[derive(Default)]
pub(crate) struct FormOutcome {
    pub(crate) request_release_list: Option<String>,
}

pub(crate) fn render(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    env: &FormEnv<'_>,
) -> FormOutcome {
    let mut outcome = FormOutcome::default();

    let new_mod_form = is_new_mod_form(form);
    if new_mod_form {
        render_mod_name_row(ui, palette, form);
        ui.add_space(ROW_GAP);
    }

    if env.has_modlist_destination {
        render_save_to(ui, palette, form);
        ui.add_space(ROW_GAP);
    }

    render_source_row(ctx, ui, palette, form);
    ui.add_space(ROW_GAP);

    if matches!(form.kind, SourceKind::GitHub | SourceKind::GitLab) {
        render_follow_pills(ui, palette, form);
        ui.add_space(ROW_GAP);
        render_follow_body(ctx, ui, palette, form, env, &mut outcome);
        if let Some(notice) = form.notice.clone() {
            ui.add_space(8.0);
            render_notice(ui, palette, &notice);
        }
        ui.add_space(ROW_GAP);
    }

    render_note_row(ui, palette, form);
    ui.add_space(ROW_GAP);
    versions_categories::render(ui, palette, form, env.category_options);
    ui.add_space(ROW_GAP);
    render_advanced(ui, palette, form);
    ui.add_space(ROW_GAP);
    render_will_fetch(ui, palette, form);

    outcome
}

fn menu_id(card_key: &str, which: &str) -> egui::Id {
    egui::Id::unique((
        "versions_form_menu",
        card_key.to_string(),
        which.to_string(),
    ))
}

pub(crate) fn reset_dropdown_state(ctx: &egui::Context, card_key: &str) {
    for which in ["kind", "release", "asset"] {
        set_menu_open(ctx, menu_id(card_key, which), false);
    }
}

pub(crate) fn any_popover_open(ctx: &egui::Context, card_key: &str) -> bool {
    ["kind", "release", "asset"]
        .into_iter()
        .any(|which| is_menu_open(ctx, menu_id(card_key, which)))
}

fn is_menu_open(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false)
}

fn set_menu_open(ctx: &egui::Context, id: egui::Id, open: bool) {
    ctx.data_mut(|d| d.insert_temp(id, open));
}

fn popup_frame(palette: ThemePalette) -> egui::Frame {
    egui::Frame::default()
        .fill(redesign_shell_bg(palette))
        .stroke(egui::Stroke::new(
            REDESIGN_BORDER_WIDTH_PX,
            redesign_border_strong(palette),
        ))
        .corner_radius(egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8))
        .inner_margin(egui::Margin::same(6))
}

fn section_label(ui: &mut egui::Ui, palette: ThemePalette, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(12.0)
            .family(egui::FontFamily::Name("poppins_medium".into()))
            .color(redesign_text_muted(palette)),
    );
    ui.add_space(6.0);
}

fn field_label_font() -> egui::FontId {
    egui::FontId::new(12.0, egui::FontFamily::Name("poppins_light".into()))
}

fn field_label(ui: &mut egui::Ui, palette: ThemePalette, text: &str) -> egui::Id {
    let label = ui.label(
        egui::RichText::new(text)
            .font(field_label_font())
            .color(redesign_text_muted(palette)),
    );
    ui.add_space(FIELD_LABEL_GAP);
    label.id
}

fn field_label_row_height(ui: &egui::Ui, palette: ThemePalette, text: &str) -> f32 {
    let galley_h = ui
        .painter()
        .layout_no_wrap(
            text.to_string(),
            field_label_font(),
            redesign_text_muted(palette),
        )
        .size()
        .y;
    galley_h + ui.spacing().item_spacing.y + FIELD_LABEL_GAP
}

fn chip_button(ui: &mut egui::Ui, palette: ThemePalette, label: &str, selected: bool) -> bool {
    redesign_btn(
        ui,
        palette,
        label,
        BtnOpts {
            small: true,
            primary: selected,
            ..Default::default()
        },
    )
    .clicked()
        && !selected
}

fn follow_pill(ui: &mut egui::Ui, palette: ThemePalette, label: &str, selected: bool) -> bool {
    let font = egui::FontId::new(12.0, egui::FontFamily::Name("poppins_light".into()));
    let color = if selected {
        redesign_pill_text(palette)
    } else {
        redesign_text_primary(palette)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), color);
    let size = egui::vec2(
        11.0_f32.mul_add(2.0, galley.size().x),
        5.0_f32.mul_add(2.0, galley.size().y),
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if selected {
            redesign_accent(palette)
        } else {
            redesign_shell_bg(palette)
        };
        painter.rect_filled(rect, egui::CornerRadius::same(12), fill);
        if !selected {
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same(12),
                egui::Stroke::new(1.5_f32, redesign_border_strong(palette)),
                egui::StrokeKind::Inside,
            );
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font,
            color,
        );
    }
    response.clicked()
}

fn menu_check_item(ui: &mut egui::Ui, palette: ThemePalette, label: &str, selected: bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(
                rect,
                egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8),
                redesign_hover_overlay(palette),
            );
        }
        if selected {
            versions_icons::paint_check(
                painter,
                egui::pos2(rect.left() + 14.0, rect.center().y),
                redesign_accent(palette),
            );
        }
        let text_font = egui::FontId::new(13.0, egui::FontFamily::Name("poppins_light".into()));
        let text = versions_icons::elide(painter, label, &text_font, rect.width() - 36.0);
        painter.text(
            egui::pos2(rect.left() + 28.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            text_font,
            redesign_text_primary(palette),
        );
    }
    response.clicked()
}

fn dropdown_button(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    width: f32,
    label: &str,
    open: bool,
    monospace: bool,
) -> (egui::Rect, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, FIELD_H), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let border = if open || response.hovered() {
            redesign_accent(palette)
        } else {
            redesign_border_strong(palette)
        };
        painter.rect_filled(
            rect,
            egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8),
            redesign_input_bg(palette),
        );
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8),
            egui::Stroke::new(REDESIGN_BORDER_WIDTH_PX, border),
            egui::StrokeKind::Inside,
        );
        let caret_center = egui::pos2(rect.right() - 14.0, rect.center().y);
        versions_icons::paint_caret_down(painter, caret_center, redesign_text_faint(palette));
        let font = if monospace {
            egui::FontId::new(13.0, egui::FontFamily::Monospace)
        } else {
            egui::FontId::new(13.0, egui::FontFamily::Name("poppins_light".into()))
        };
        let max_w = (caret_center.x - 8.0 - (rect.left() + 10.0)).max(10.0);
        let text = versions_icons::elide(painter, label, &font, max_w);
        painter.text(
            egui::pos2(rect.left() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            font,
            redesign_text_primary(palette),
        );
    }
    (rect, response)
}

pub(super) fn text_field(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    value: &mut String,
    placeholder: &str,
    monospace: bool,
    width: f32,
) -> egui::Response {
    let font = if monospace {
        egui::FontId::new(13.0, egui::FontFamily::Name("firacode_nerd".into()))
    } else {
        egui::FontId::new(13.0, egui::FontFamily::Name("poppins_light".into()))
    };
    redesign_text_input(
        ui,
        palette,
        InputOpts {
            edit: egui::TextEdit::singleline(value)
                .hint_text(egui::RichText::new(placeholder).color(redesign_text_faint(palette)))
                .text_color(redesign_text_primary(palette))
                .background_color(redesign_input_bg(palette))
                .margin(FIELD_MARGIN)
                .font(font)
                .align(egui::Align2::LEFT_CENTER),
            margin: FIELD_MARGIN,
            size: egui::vec2(width, FIELD_H),
            border: None,
        },
    )
}

fn labeled_text_row(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    label: &str,
    value: &mut String,
    placeholder: &str,
) {
    field_label(ui, palette, label);
    let width = ui.available_width();
    text_field(ui, palette, value, placeholder, true, width);
}

fn labeled_text_field_inline(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    label: &str,
    value: &mut String,
    placeholder: &str,
    width: f32,
) {
    ui.vertical(|ui| {
        ui.set_width(width);
        let label_id = field_label(ui, palette, label);
        let field = text_field(ui, palette, value, placeholder, true, width);
        if placeholder.is_empty() {
            field.labelled_by(label_id);
        }
    });
}

fn render_mod_name_row(ui: &mut egui::Ui, palette: ThemePalette, form: &mut SourceForm) {
    field_label(ui, palette, "Mod (TP2 name)");
    let width = ui.available_width();
    if text_field(ui, palette, &mut form.tp2, "e.g. cdtweaks", true, width).changed() {
        form.error = None;
    }
}

fn render_save_to(ui: &mut egui::Ui, palette: ThemePalette, form: &mut SourceForm) {
    section_label(ui, palette, "Save to");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if chip_button(
            ui,
            palette,
            "This modlist",
            form.save_to == ModSourceEditDestination::ThisModlist,
        ) {
            form.save_to = ModSourceEditDestination::ThisModlist;
        }
        if chip_button(
            ui,
            palette,
            "My default",
            form.save_to == ModSourceEditDestination::GlobalDefault,
        ) {
            form.save_to = ModSourceEditDestination::GlobalDefault;
        }
    });
}

const fn source_kind_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::GitHub => "GitHub",
        SourceKind::GitLab => "GitLab",
        SourceKind::WeaselMods => "Weasel Mods",
        SourceKind::MorpheusMart => "Morpheus Mart",
        SourceKind::DirectLink => "Direct link",
    }
}

const SOURCE_KINDS: [SourceKind; 5] = [
    SourceKind::GitHub,
    SourceKind::GitLab,
    SourceKind::WeaselMods,
    SourceKind::MorpheusMart,
    SourceKind::DirectLink,
];

fn render_source_kind_dropdown(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
) {
    let id = menu_id(&form.card_key, "kind");
    let open = is_menu_open(ctx, id);
    let (rect, response) = dropdown_button(
        ui,
        palette,
        SOURCE_KIND_W,
        source_kind_label(form.kind),
        open,
        false,
    );
    if response.clicked() {
        set_menu_open(ctx, id, !open);
    }
    if !open {
        return;
    }
    let pos = egui::pos2(rect.left(), rect.bottom() + 2.0);
    let area = egui::Area::new(id.with("popup"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            popup_frame(palette).show(ui, |ui| {
                ui.set_width(SOURCE_KIND_W);
                for kind in SOURCE_KINDS {
                    if menu_check_item(ui, palette, source_kind_label(kind), form.kind == kind) {
                        form.kind = kind;
                        set_menu_open(ctx, id, false);
                    }
                }
            });
        });
    ui.ctx().set_sublayer(ui.layer_id(), area.response.layer_id);
    let should_close = ctx.input(|i| i.key_pressed(egui::Key::Escape))
        || (response.clicked_elsewhere() && area.response.clicked_elsewhere());
    if should_close {
        set_menu_open(ctx, id, false);
    }
}

fn render_source_row(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.vertical(|ui| {
            ui.set_width(SOURCE_KIND_W);
            field_label(ui, palette, "Source");
            render_source_kind_dropdown(ctx, ui, palette, form);
        });
        let width = (ui.available_width() - 12.0).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(width);
            match form.kind {
                SourceKind::GitHub | SourceKind::GitLab => {
                    field_label(ui, palette, "Repository");
                    let placeholder = if form.kind == SourceKind::GitLab {
                        "group/subgroup/project"
                    } else {
                        "owner/repository"
                    };
                    if text_field(ui, palette, &mut form.repo, placeholder, true, width).changed() {
                        form.error = None;
                    }
                }
                SourceKind::WeaselMods | SourceKind::MorpheusMart | SourceKind::DirectLink => {
                    field_label(ui, palette, "Link");
                    if text_field(ui, palette, &mut form.link, "https://\u{2026}", true, width)
                        .changed()
                    {
                        form.error = None;
                    }
                }
            }
        });
    });
}

const FOLLOWS: [(Follow, &str); 4] = [
    (Follow::Commit, "Commit"),
    (Follow::Tag, "Tag"),
    (Follow::Branch, "Branch"),
    (Follow::Release, "Release"),
];

fn render_follow_pills(ui: &mut egui::Ui, palette: ThemePalette, form: &mut SourceForm) {
    field_label(ui, palette, "Follow");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        for (follow, label) in FOLLOWS {
            if follow_pill(ui, palette, label, form.follow == follow) {
                form.follow = follow;
                form.notice = None;
            }
        }
    });
}

fn render_follow_body(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    env: &FormEnv<'_>,
    outcome: &mut FormOutcome,
) {
    match form.follow {
        Follow::Commit => labeled_text_row(ui, palette, "Commit", &mut form.commit, "commit hash"),
        Follow::Tag => labeled_text_row(ui, palette, "Tag", &mut form.tag, "tag name"),
        Follow::Branch => {
            labeled_text_row(ui, palette, "Branch", &mut form.branch, "default branch");
        }
        Follow::Release => render_release_body(ctx, ui, palette, form, env, outcome),
    }
}

fn release_control_label(form: &SourceForm) -> String {
    if form.release.trim().is_empty() {
        if form.allow_pre {
            "Newest (pre-releases included)".to_string()
        } else {
            "Newest".to_string()
        }
    } else {
        form.release.clone()
    }
}

fn maybe_request_release_list(
    form: &SourceForm,
    env: &FormEnv<'_>,
    outcome: &mut FormOutcome,
    retry_on_reopen: bool,
) {
    if !env.logged_in && form.kind != SourceKind::GitLab {
        return;
    }
    let repo = form.repo.trim();
    if repo.is_empty() {
        return;
    }
    let same_repo = env.release_list.repo == repo
        && crate::app::github_release_list::source_form_provider(form)
            == Some(env.release_list.key().provider);
    let needs_request = !same_repo
        || matches!(env.release_list.status, ReleaseListStatus::Idle)
        || (retry_on_reopen && matches!(env.release_list.status, ReleaseListStatus::Failed(_)));
    if needs_request {
        outcome.request_release_list = Some(repo.to_string());
    }
}

fn render_release_body(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    env: &FormEnv<'_>,
    outcome: &mut FormOutcome,
) {
    let toggle_offset =
        field_label_row_height(ui, palette, "Release") + (FIELD_H - TOGGLE_TRACK_H) / 2.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let toggle_w = 190.0;
        let width = (ui.available_width() - toggle_w).max(160.0);
        ui.vertical(|ui| {
            ui.set_width(width);
            field_label(ui, palette, "Release");
            if env.logged_in || form.kind == SourceKind::GitLab {
                render_release_control(ctx, ui, palette, form, env, outcome, width);
            } else {
                text_field(ui, palette, &mut form.release, "e.g. v35.17", true, width);
            }
        });
        ui.vertical(|ui| {
            ui.add_space(toggle_offset);
            if form.kind == SourceKind::GitHub {
                render_toggle_track(ui, palette, &mut form.allow_pre, "Allow pre-releases");
            }
        });
    });
    ui.add_space(ROW_GAP);
    if form.release.trim().is_empty() {
        render_packages_row(ui, palette, form);
    } else {
        render_asset_control(ctx, ui, palette, form, env);
    }
}

fn render_release_control(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    env: &FormEnv<'_>,
    outcome: &mut FormOutcome,
    width: f32,
) {
    let id = menu_id(&form.card_key, "release");
    let open = is_menu_open(ctx, id);
    let label = release_control_label(form);
    let monospace = !form.release.trim().is_empty();
    let (rect, response) = dropdown_button(ui, palette, width, &label, open, monospace);
    if response.clicked() {
        set_menu_open(ctx, id, !open);
    }
    let just_reopened = response.clicked() && !open;
    maybe_request_release_list(form, env, outcome, just_reopened);
    if !open {
        return;
    }
    let pos = egui::pos2(rect.left(), rect.bottom() + 2.0);
    let popup_w = width.max(280.0);
    let area = egui::Area::new(id.with("popup"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            popup_frame(palette)
                .show(ui, |ui| {
                    ui.set_width(popup_w);
                    render_release_list_body(ui, palette, form, env)
                })
                .inner
        });
    ui.ctx().set_sublayer(ui.layer_id(), area.response.layer_id);
    let selected = area.inner;
    let should_close = selected
        || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        || (response.clicked_elsewhere() && area.response.clicked_elsewhere());
    if should_close {
        set_menu_open(ctx, id, false);
    }
}

fn render_release_search_box(ui: &mut egui::Ui, palette: ThemePalette, query: &mut String) {
    let width = ui.available_width();
    redesign_text_input(
        ui,
        palette,
        InputOpts {
            edit: egui::TextEdit::singleline(query)
                .hint_text(
                    egui::RichText::new("Search releases").color(redesign_text_faint(palette)),
                )
                .text_color(redesign_text_primary(palette))
                .background_color(redesign_input_bg(palette))
                .margin(egui::Margin::symmetric(8, 4))
                .font(egui::FontId::new(
                    13.0,
                    egui::FontFamily::Name("poppins_light".into()),
                )),
            margin: egui::Margin::symmetric(8, 4),
            size: egui::vec2(width, 30.0),
            border: None,
        },
    );
}

fn release_status_label(ui: &mut egui::Ui, palette: ThemePalette, text: &str) {
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(12.0)
                .family(egui::FontFamily::Name("poppins_light".into()))
                .color(redesign_text_muted(palette)),
        )
        .truncate(),
    );
    ui.add_space(4.0);
}

fn render_release_list_body(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    env: &FormEnv<'_>,
) -> bool {
    render_release_search_box(ui, palette, &mut form.release_query);
    ui.add_space(4.0);
    let mut selected = false;
    egui::ScrollArea::vertical()
        .max_height(240.0)
        .show(ui, |ui| {
            if menu_check_item(ui, palette, "Newest", form.release.trim().is_empty()) {
                form.release.clear();
                selected = true;
            }
            match &env.release_list.status {
                ReleaseListStatus::Loading => {
                    release_status_label(ui, palette, "Loading releases\u{2026}");
                }
                ReleaseListStatus::Failed(message) => {
                    release_status_label(
                        ui,
                        palette,
                        &format!("Could not load releases \u{b7} {message}"),
                    );
                }
                ReleaseListStatus::Ready(releases)
                    if form.kind == SourceKind::GitHub
                        && env.release_list.repo == form.repo.trim() =>
                {
                    let query = form.release_query.trim().to_ascii_lowercase();
                    for release in releases
                        .iter()
                        .filter(|release| form.allow_pre || !release.prerelease)
                        .filter(|release| {
                            query.is_empty() || release.tag.to_ascii_lowercase().contains(&query)
                        })
                    {
                        if render_release_row(ui, palette, release, form.release == release.tag) {
                            form.release.clone_from(&release.tag);
                            form.asset = AssetPick::BestForOs;
                            selected = true;
                        }
                    }
                }
                ReleaseListStatus::RepositoryReady(releases)
                    if form.kind == SourceKind::GitLab
                        && env.release_list.repo == form.repo.trim() =>
                {
                    let query = form.release_query.trim().to_ascii_lowercase();
                    for release in releases.iter().filter(|release| {
                        query.is_empty()
                            || release.tag.to_ascii_lowercase().contains(&query)
                            || release.title.to_ascii_lowercase().contains(&query)
                    }) {
                        let label = if release.title.is_empty() {
                            release.tag.clone()
                        } else {
                            format!("{} · {}", release.tag, release.title)
                        };
                        let label = release.published_at.as_ref().map_or_else(
                            || label.clone(),
                            |date| format!("{label} · {}", date.split('T').next().unwrap_or(date)),
                        );
                        if menu_check_item(ui, palette, &label, form.release == release.tag) {
                            form.release.clone_from(&release.tag);
                            form.asset = AssetPick::BestForOs;
                            selected = true;
                        }
                    }
                }
                ReleaseListStatus::Ready(_)
                | ReleaseListStatus::RepositoryReady(_)
                | ReleaseListStatus::Idle => {}
            }
        });
    selected
}

fn render_release_row(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    release: &CachedRelease,
    selected: bool,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(
                rect,
                egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8),
                redesign_hover_overlay(palette),
            );
        }
        let mut x = rect.left() + 8.0;
        if selected {
            versions_icons::paint_check(
                painter,
                egui::pos2(x + 6.0, rect.center().y),
                redesign_accent(palette),
            );
        }
        x += 20.0;
        let tag_x = x;
        let tag_font = egui::FontId::new(13.0, egui::FontFamily::Monospace);
        let pre_font = egui::FontId::new(11.0, egui::FontFamily::Name("poppins_light".into()));
        let date = release
            .published_at
            .split('T')
            .next()
            .unwrap_or(&release.published_at);
        let date_font = egui::FontId::new(12.0, egui::FontFamily::Name("poppins_light".into()));
        let date_w = painter
            .layout_no_wrap(
                date.to_string(),
                date_font.clone(),
                redesign_text_faint(palette),
            )
            .size()
            .x;
        let badge_reserve = if release.prerelease {
            let badge_w = painter
                .layout_no_wrap(
                    "pre-release".to_string(),
                    pre_font.clone(),
                    redesign_text_faint(palette),
                )
                .size()
                .x;
            badge_w + 8.0
        } else {
            0.0
        };
        let available = (rect.right() - 16.0 - date_w - badge_reserve - tag_x).max(0.0);
        let tag_text = versions_icons::elide(painter, &release.tag, &tag_font, available);
        let tag_w = painter
            .layout_no_wrap(
                tag_text.clone(),
                tag_font.clone(),
                redesign_text_primary(palette),
            )
            .size()
            .x;
        painter.text(
            egui::pos2(tag_x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            &tag_text,
            tag_font,
            redesign_text_primary(palette),
        );
        if release.prerelease {
            painter.text(
                egui::pos2(tag_x + tag_w + 8.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                "pre-release",
                pre_font,
                redesign_text_faint(palette),
            );
        }
        painter.text(
            egui::pos2(rect.right() - 8.0 - date_w, rect.center().y),
            egui::Align2::LEFT_CENTER,
            date,
            date_font,
            redesign_text_faint(palette),
        );
    }
    response.clicked()
}

fn render_toggle_track(ui: &mut egui::Ui, palette: ThemePalette, on: &mut bool, label: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(TOGGLE_TRACK_W, TOGGLE_TRACK_H),
            egui::Sense::click(),
        );
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let radius = egui::CornerRadius::same(9);
            let fill = if *on {
                redesign_accent(palette)
            } else {
                redesign_chrome_bg(palette)
            };
            painter.rect_filled(rect, radius, fill);
            painter.rect_stroke(
                rect,
                radius,
                egui::Stroke::new(REDESIGN_BORDER_WIDTH_PX, redesign_border_strong(palette)),
                egui::StrokeKind::Inside,
            );
            let knob_x = if *on {
                rect.right() - 9.0
            } else {
                rect.left() + 9.0
            };
            painter.circle_filled(
                egui::pos2(knob_x, rect.center().y),
                7.0,
                redesign_text_primary(palette),
            );
        }
        if response.clicked() {
            *on = !*on;
        }
        ui.add(
            egui::Label::new(
                egui::RichText::new(label)
                    .size(13.0)
                    .family(egui::FontFamily::Name("poppins_light".into()))
                    .color(redesign_text_primary(palette)),
            )
            .truncate(),
        );
    });
}

fn render_packages_row(ui: &mut egui::Ui, palette: ThemePalette, form: &mut SourceForm) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            egui::RichText::new("Packages")
                .size(12.0)
                .family(egui::FontFamily::Name("poppins_light".into()))
                .color(redesign_text_muted(palette)),
        );
        ui.label(
            egui::RichText::new("\u{b7} first match wins")
                .size(11.0)
                .family(egui::FontFamily::Name("poppins_light".into()))
                .color(redesign_text_faint(palette)),
        );
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let width = ((ui.available_width() - 24.0) / 3.0).max(80.0);
        labeled_text_field_inline(ui, palette, "Windows", &mut form.pkg_windows, "", width);
        labeled_text_field_inline(ui, palette, "Linux", &mut form.pkg_linux, "", width);
        labeled_text_field_inline(ui, palette, "macOS", &mut form.pkg_macos, "", width);
    });
}

fn asset_label(asset: &AssetPick) -> String {
    match asset {
        AssetPick::SourceZip => "Source code (zip)".to_string(),
        AssetPick::BestForOs => "Best for this OS".to_string(),
        AssetPick::Named(name) => name.clone(),
    }
}

fn current_release_assets(
    form: &SourceForm,
    env: &FormEnv<'_>,
) -> Vec<crate::app::gitlab_release_list::RepositoryAssetChoice> {
    if env.release_list.repo != form.repo.trim()
        || crate::app::github_release_list::source_form_provider(form)
            != Some(env.release_list.key().provider)
    {
        return Vec::new();
    }
    match &env.release_list.status {
        ReleaseListStatus::Ready(releases) => releases
            .iter()
            .find(|release| release.tag == form.release)
            .map_or_else(Vec::new, |release| {
                release
                    .assets
                    .iter()
                    .map(
                        |asset| crate::app::gitlab_release_list::RepositoryAssetChoice {
                            name: asset.name.clone(),
                            download_url: asset.download_url.clone(),
                            size: Some(asset.size),
                            content_type: None,
                            source_archive: false,
                        },
                    )
                    .collect()
            }),
        ReleaseListStatus::RepositoryReady(releases) => releases
            .iter()
            .find(|release| release.tag == form.release)
            .map_or_else(Vec::new, |release| release.assets.clone()),
        _ => Vec::new(),
    }
}

fn render_asset_control(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    env: &FormEnv<'_>,
) {
    field_label(ui, palette, "Asset");
    if env.logged_in || form.kind == SourceKind::GitLab {
        render_asset_dropdown(ctx, ui, palette, form, env);
    } else {
        render_asset_logged_out(ui, palette, form);
    }
}

fn render_asset_dropdown(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    palette: ThemePalette,
    form: &mut SourceForm,
    env: &FormEnv<'_>,
) {
    let id = menu_id(&form.card_key, "asset");
    let open = is_menu_open(ctx, id);
    let label = asset_label(&form.asset);
    let width = ui.available_width();
    let monospace = !matches!(form.asset, AssetPick::SourceZip | AssetPick::BestForOs);
    let (rect, response) = dropdown_button(ui, palette, width, &label, open, monospace);
    if response.clicked() {
        set_menu_open(ctx, id, !open);
    }
    if !open {
        return;
    }
    let assets = current_release_assets(form, env);
    let pos = egui::pos2(rect.left(), rect.bottom() + 2.0);
    let area = egui::Area::new(id.with("popup"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            popup_frame(palette).show(ui, |ui| {
                ui.set_width(width);
                if menu_check_item(
                    ui,
                    palette,
                    "Best for this OS",
                    matches!(form.asset, AssetPick::BestForOs),
                ) {
                    form.asset = AssetPick::BestForOs;
                    set_menu_open(ctx, id, false);
                }
                for asset in &assets {
                    let selected =
                        matches!(&form.asset, AssetPick::Named(name) if name == &asset.name);
                    if menu_check_item(ui, palette, &asset.name, selected) {
                        form.asset = if asset.source_archive {
                            AssetPick::SourceZip
                        } else {
                            AssetPick::Named(asset.name.clone())
                        };
                        set_menu_open(ctx, id, false);
                    }
                }
                if menu_check_item(
                    ui,
                    palette,
                    "Source code (zip)",
                    matches!(form.asset, AssetPick::SourceZip),
                ) {
                    form.asset = AssetPick::SourceZip;
                    set_menu_open(ctx, id, false);
                }
            });
        });
    ui.ctx().set_sublayer(ui.layer_id(), area.response.layer_id);
    let should_close = ctx.input(|i| i.key_pressed(egui::Key::Escape))
        || (response.clicked_elsewhere() && area.response.clicked_elsewhere());
    if should_close {
        set_menu_open(ctx, id, false);
    }
}

fn render_asset_logged_out(ui: &mut egui::Ui, palette: ThemePalette, form: &mut SourceForm) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if follow_pill(
            ui,
            palette,
            "Source code (zip)",
            matches!(form.asset, AssetPick::SourceZip),
        ) {
            form.asset = AssetPick::SourceZip;
        }
        if follow_pill(
            ui,
            palette,
            "Best for this OS",
            matches!(form.asset, AssetPick::BestForOs),
        ) {
            form.asset = AssetPick::BestForOs;
        }
    });
    ui.add_space(8.0);
    field_label(ui, palette, "File name");
    let width = ui.available_width();
    let mut name = if let AssetPick::Named(name) = &form.asset {
        name.clone()
    } else {
        String::new()
    };
    if text_field(ui, palette, &mut name, "exact file name", true, width).changed() {
        form.asset = if name.trim().is_empty() {
            AssetPick::SourceZip
        } else {
            AssetPick::Named(name)
        };
    }
}

fn render_note_row(ui: &mut egui::Ui, palette: ThemePalette, form: &mut SourceForm) {
    field_label(ui, palette, "Note");
    let width = ui.available_width();
    text_field(
        ui,
        palette,
        &mut form.note,
        "optional, shown on hover",
        false,
        width,
    );
}

fn render_notice(ui: &mut egui::Ui, palette: ThemePalette, notice: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(notice)
                .size(12.0)
                .family(egui::FontFamily::Name("poppins_light".into()))
                .color(redesign_warning(palette)),
        )
        .truncate(),
    );
}

fn advanced_header(ui: &mut egui::Ui, palette: ThemePalette, open: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.hline(
            rect.x_range(),
            rect.top(),
            egui::Stroke::new(1.0_f32, redesign_border_soft(palette)),
        );
        painter.hline(
            rect.x_range(),
            rect.bottom(),
            egui::Stroke::new(1.0_f32, redesign_border_soft(palette)),
        );
        let chevron_center = egui::pos2(rect.left() + 8.0, rect.center().y);
        if open {
            versions_icons::paint_caret_down(
                painter,
                chevron_center,
                redesign_text_primary(palette),
            );
        } else {
            versions_icons::paint_chevron_right(
                painter,
                chevron_center,
                redesign_text_primary(palette),
            );
        }
        painter.text(
            egui::pos2(rect.left() + 22.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            "Advanced",
            egui::FontId::new(13.0, egui::FontFamily::Name("poppins_medium".into())),
            redesign_text_primary(palette),
        );
    }
    response
}

fn render_advanced(ui: &mut egui::Ui, palette: ThemePalette, form: &mut SourceForm) {
    let response = advanced_header(ui, palette, form.advanced_open);
    if response.clicked() {
        form.advanced_open = !form.advanced_open;
    }
    if !form.advanced_open {
        return;
    }
    ui.add_space(12.0);
    labeled_text_row(ui, palette, "Display name", &mut form.name, "mod name");
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let width = ((ui.available_width() - 12.0) / 2.0).max(120.0);
        labeled_text_field_inline(
            ui,
            palette,
            "Other TP2 or folder names",
            &mut form.aliases_text,
            "none",
            width,
        );
        labeled_text_field_inline(
            ui,
            palette,
            "Required subfolder",
            &mut form.subdir_require,
            "none",
            width,
        );
    });
    ui.add_space(8.0);
    field_label(ui, palette, "Config files");
    render_config_files_rows(ui, palette, form);
    if redesign_btn(
        ui,
        palette,
        "Add file",
        BtnOpts {
            small: true,
            ..Default::default()
        },
    )
    .clicked()
    {
        form.config_files.push(String::new());
        form.config_files_focus_pending = Some(form.config_files.len() - 1);
    }
}

const CONFIG_FILE_REMOVE_SIZE: f32 = 20.0;
const CONFIG_FILE_ROW_RESERVE: f32 = 44.0;

fn render_config_files_rows(ui: &mut egui::Ui, palette: ThemePalette, form: &mut SourceForm) {
    let mut remove: Option<usize> = None;
    for index in 0..form.config_files.len() {
        ui.push_id(("config_file_row", index), |ui| {
            ui.horizontal(|ui| {
                let width = ui.available_width() - CONFIG_FILE_ROW_RESERVE;
                let response = text_field(
                    ui,
                    palette,
                    &mut form.config_files[index],
                    "path inside the mod folder",
                    true,
                    width,
                );
                if form.config_files_focus_pending == Some(index) {
                    response.request_focus();
                    form.config_files_focus_pending = None;
                }
                if config_file_remove_button(ui, palette).clicked() {
                    remove = Some(index);
                }
            });
        });
        ui.add_space(6.0);
    }
    if let Some(index) = remove {
        form.config_files.remove(index);
    }
}

fn config_file_remove_button(ui: &mut egui::Ui, palette: ThemePalette) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(CONFIG_FILE_REMOVE_SIZE, CONFIG_FILE_REMOVE_SIZE),
        egui::Sense::hover(),
    );
    let response = ui
        .interact(
            rect,
            ui.scope_id().with("config_file_remove"),
            egui::Sense::click(),
        )
        .on_hover_text("Remove");
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(
                rect,
                egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8),
                redesign_hover_overlay(palette),
            );
        }
        let stroke = egui::Stroke::new(1.4_f32, redesign_text_muted(palette));
        let center = rect.center();
        let half = 4.0_f32;
        painter.line_segment(
            [
                center + egui::vec2(-half, -half),
                center + egui::vec2(half, half),
            ],
            stroke,
        );
        painter.line_segment(
            [
                center + egui::vec2(-half, half),
                center + egui::vec2(half, -half),
            ],
            stroke,
        );
    }
    response
}

fn render_will_fetch(ui: &mut egui::Ui, palette: ThemePalette, form: &SourceForm) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            egui::RichText::new("WILL FETCH")
                .size(11.0)
                .family(egui::FontFamily::Name("poppins_medium".into()))
                .color(redesign_text_faint(palette)),
        );
        let sentence = source_form::will_fetch(form);
        ui.add(
            egui::Label::new(
                egui::RichText::new(sentence)
                    .size(13.0)
                    .family(egui::FontFamily::Name("poppins_light".into()))
                    .color(redesign_text_muted(palette)),
            )
            .truncate(),
        );
    });
}

#[cfg(test)]
mod gitlab_gl4_tests {
    use super::*;

    fn text(shape: &egui::Shape, output: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(value) => output.push(value.galley.text().to_string()),
            egui::Shape::Vec(values) => {
                for value in values {
                    text(value, output);
                }
            }
            _ => {}
        }
    }
    #[test]
    fn gitlab_actual_form_renders_and_requests_public_releases_without_github_login() {
        for palette in [ThemePalette::Dark, ThemePalette::Light] {
            let ctx = egui::Context::default();
            crate::ui::shared::redesign_fonts::install_redesign_fonts(&ctx);
            let source = crate::app::mod_downloads::ModDownloadSource {
                tp2: "mod".to_string(),
                gitlab: Some("Group/Sub/Mod".to_string()),
                ..Default::default()
            };
            let mut form = source_form::from_source(
                &source,
                source_form::SourceFormIdentity::default(),
                ModSourceEditDestination::GlobalDefault,
                "gitlab-gl4-form",
            );
            form.follow = Follow::Release;
            let list = ReleaseListState::default();
            let env = FormEnv {
                has_modlist_destination: true,
                logged_in: false,
                release_list: &list,
                category_options: &[],
            };
            let mut outcome = FormOutcome::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 1300.0),
                    )),
                    ..Default::default()
                },
                |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        outcome = render(ctx, ui, palette, &mut form, &env);
                    });
                },
            );
            output.textures_delta.clear();
            assert_eq!(
                outcome.request_release_list.as_deref(),
                Some("Group/Sub/Mod")
            );
            assert_eq!(form.kind, SourceKind::GitLab);
            let mut labels = Vec::new();
            for shape in output.shapes {
                text(&shape.shape, &mut labels);
            }
            assert!(
                !labels
                    .iter()
                    .any(|label| label.contains("Allow pre-releases"))
            );
            assert!(labels.iter().any(|label| label.contains("GitLab")));
        }
    }
}

#[cfg(test)]
mod gitlab_gl6_tests {
    use super::*;
    use crate::app::gitlab_release_list::{RepositoryAssetChoice, RepositoryReleaseChoice};
    use crate::app::mod_downloads::RepositoryProvider;

    fn collect(shape: &egui::Shape, labels: &mut String) {
        match shape {
            egui::Shape::Text(text) => labels.push_str(text.galley.text()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, labels);
                }
            }
            _ => {}
        }
    }
    use egui_kittest::Harness;

    struct Scene {
        form: SourceForm,
        list: ReleaseListState,
    }

    fn bounds(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| bounds(shape, label)),
            _ => None,
        }
    }

    fn click(harness: &mut Harness<'_, Scene>, label: &str) {
        let pos = harness
            .output()
            .shapes
            .iter()
            .find_map(|shape| bounds(&shape.shape, label))
            .unwrap_or_else(|| panic!("missing click target {label}"))
            .center();
        harness.input_mut().events.extend([
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        harness.run_steps(4);
    }

    fn capture_release_asset_scene(harness: &mut Harness<'_, Scene>, theme: &str, width: &str) {
        if let Some(directory) = std::env::var_os("BIO_TEST_SCREENSHOT_DIR") {
            let path = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&path).unwrap();
            let image = harness.render().unwrap();
            std::fs::create_dir_all(&path).unwrap();
            let destination = path.join(format!("gitlab-versions-{theme}-{width}.png"));
            eprintln!(
                "GL6 snapshot parent exists={} destination={}",
                path.is_dir(),
                destination.display()
            );
            image.save(&destination).unwrap();
        }
    }

    #[test]
    fn gitlab_gl6_versions_actual_release_asset_menus_and_scenes() {
        for (theme, palette) in [("dark", ThemePalette::Dark), ("light", ThemePalette::Light)] {
            for (width, size) in [
                ("normal", egui::vec2(900.0, 1300.0)),
                ("narrow", egui::vec2(620.0, 1300.0)),
            ] {
                let source = crate::app::mod_downloads::ModDownloadSource {
                    tp2: "gl6mod".to_string(),
                    name: "GitLab release fixture".to_string(),
                    gitlab: Some("Group/Sub/Mod".to_string()),
                    ..Default::default()
                };
                let mut form = source_form::from_source(
                    &source,
                    source_form::SourceFormIdentity::default(),
                    ModSourceEditDestination::ThisModlist,
                    "gl6-versions",
                );
                form.follow = Follow::Release;
                form.release.clear();
                form.asset = AssetPick::BestForOs;
                let list = ReleaseListState {
                    provider: Some(RepositoryProvider::GitLab),
                    repo: "Group/Sub/Mod".to_string(),
                    status: ReleaseListStatus::RepositoryReady(vec![RepositoryReleaseChoice {
                        provider: RepositoryProvider::GitLab,
                        tag: "v2/Case".to_string(),
                        title: "Chosen release".to_string(),
                        published_at: None,
                        prerelease: None,
                        assets: vec![RepositoryAssetChoice {
                            name: "fixture.zip".to_string(),
                            download_url: "https://example.invalid/fixture.zip".to_string(),
                            size: Some(4),
                            content_type: None,
                            source_archive: false,
                        }],
                    }]),
                    ..Default::default()
                };
                let mut fonts = false;
                let mut harness = Harness::builder().with_size(size).build_ui_state(
                    move |root_ui, scene: &mut Scene| {
                        let ctx = &root_ui.ctx().clone();
                        if !fonts {
                            crate::ui::shared::redesign_fonts::install_redesign_fonts(ctx);
                            fonts = true;
                            ctx.request_repaint();
                            return;
                        }
                        ctx.set_visuals(crate::ui::shared::redesign_visuals::build_for(palette));
                        root_ui.set_style(ctx.global_style());
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE.fill(redesign_shell_bg(palette)))
                            .show(root_ui, |_| {});
                        egui::Area::new(egui::Id::unique("gl6-versions-sheet"))
                            .order(egui::Order::Tooltip)
                            .fixed_pos(egui::Pos2::ZERO)
                            .show(ctx, |ui| {
                                ui.set_width(size.x - 32.0);
                                let env = FormEnv {
                                    has_modlist_destination: true,
                                    logged_in: false,
                                    release_list: &scene.list,
                                    category_options: &[],
                                };
                                render(ctx, ui, palette, &mut scene.form, &env);
                            });
                    },
                    Scene { form, list },
                );
                harness.run_steps(4);
                click(&mut harness, "Newest");
                click(&mut harness, "v2/Case · Chosen release");
                assert_eq!(harness.state().form.release, "v2/Case");
                click(&mut harness, "Best for this OS");
                click(&mut harness, "fixture.zip");
                assert_eq!(
                    harness.state().form.asset,
                    AssetPick::Named("fixture.zip".to_string())
                );
                assert_eq!(harness.state().form.kind, SourceKind::GitLab);
                let mut labels = String::new();
                for shape in &harness.output().shapes {
                    collect(&shape.shape, &mut labels);
                }
                assert!(!labels.contains("Allow pre-releases"));
                assert!(!labels.contains("Connect GitHub"));
                capture_release_asset_scene(&mut harness, theme, width);
            }
        }
    }
}
