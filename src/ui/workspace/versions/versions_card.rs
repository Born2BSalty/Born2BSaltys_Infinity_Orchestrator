// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::app::mod_display_name::{catalog_human_name, mod_display_label_with_name};
use crate::app::step2_action::Step2Action;
use crate::app::versions_view::{CardDot, FetchOffer, FetchPhase, SourceRowKind, VersionCard};
use crate::ui::shared::redesign_tokens::{
    REDESIGN_BORDER_RADIUS_U8, REDESIGN_BORDER_WIDTH_PX, ThemePalette, redesign_accent,
    redesign_border_soft, redesign_border_strong, redesign_chrome_bg, redesign_error,
    redesign_hover_overlay, redesign_shell_bg, redesign_text_faint, redesign_text_muted,
    redesign_text_primary, redesign_warning,
};

use super::versions_icons;

const CARD_RADIUS: u8 = 4;
const CARD_ROW_H: f32 = 32.0;
const ICON_SIZE: f32 = 30.0;
const ICON_GAP: f32 = 2.0;
const COLUMN_GAP: f32 = 16.0;
const DOT_SIZE: f32 = 8.0;
const FETCH_BAR_H: f32 = 3.0;
const FETCH_BAR_GAP: f32 = 3.0;
const FETCH_ROW_EXTRA_H: f32 = 10.0;
const SELECTOR_TEXT_GAP: f32 = 8.0;
const FETCH_BAR_RADIUS: u8 = 2;
const NOTE_SLOT_W: f32 = 16.0;
const NAME_FONT_SIZE: f32 = 14.0;
const STATUS_FONT_SIZE: f32 = 12.0;
const STACK_GAP: f32 = 1.0;

pub(crate) struct CardEvent {
    pub(crate) rect: egui::Rect,
    pub(crate) action: Option<Step2Action>,
    pub(crate) selector_rect: egui::Rect,
    pub(crate) selector_response: egui::Response,
    pub(crate) kebab_rect: egui::Rect,
    pub(crate) kebab_response: egui::Response,
}

struct CardRow {
    action: Option<Step2Action>,
    selector_rect: egui::Rect,
    selector_response: egui::Response,
    kebab_rect: egui::Rect,
    kebab_response: egui::Response,
}

pub(crate) fn render(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    card: &VersionCard,
    selector_width: f32,
    busy: bool,
    focused: bool,
) -> CardEvent {
    let stroke_color = if focused {
        redesign_accent(palette)
    } else {
        redesign_border_soft(palette)
    };
    let frame = egui::Frame::default()
        .fill(redesign_chrome_bg(palette))
        .stroke(egui::Stroke::new(1.0_f32, stroke_color))
        .corner_radius(egui::CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::symmetric(16, 9))
        .show(ui, |ui| render_row(ui, palette, card, selector_width, busy));
    let row = frame.inner;

    CardEvent {
        rect: frame.response.rect,
        action: row.action,
        selector_rect: row.selector_rect,
        selector_response: row.selector_response,
        kebab_rect: row.kebab_rect,
        kebab_response: row.kebab_response,
    }
}

fn render_row(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    card: &VersionCard,
    selector_width: f32,
    busy: bool,
) -> CardRow {
    let row_width = ui.available_width();
    let icons_w = 4.0_f32.mul_add(ICON_SIZE, 3.0 * ICON_GAP);
    let note = current_note(card);
    let note_w = if note.is_some() { NOTE_SLOT_W } else { 0.0 };
    let name_w = 3.0_f32
        .mul_add(
            -COLUMN_GAP,
            row_width - icons_w - selector_width - note_w - DOT_SIZE,
        )
        .max(0.0);
    let text = CardText::new(card);
    let row_h = text.stack_height(ui, name_w).max(CARD_ROW_H);
    let allocated_h = if card.fetching.is_some() {
        row_h + FETCH_ROW_EXTRA_H
    } else {
        row_h
    };
    let (allocated_rect, _) =
        ui.allocate_exact_size(egui::vec2(row_width, allocated_h), egui::Sense::hover());
    let row_rect = egui::Rect::from_min_size(allocated_rect.min, egui::vec2(row_width, row_h));
    let band_rect = egui::Rect::from_min_size(
        egui::pos2(row_rect.left(), row_rect.center().y - CARD_ROW_H / 2.0),
        egui::vec2(row_width, CARD_ROW_H),
    );

    let icons_left = band_rect.right() - icons_w;
    let fetch_rect = icon_slot_rect(icons_left, band_rect, 0);
    let lock_rect = icon_slot_rect(icons_left, band_rect, 1);
    let open_rect = icon_slot_rect(icons_left, band_rect, 2);
    let kebab_rect = icon_slot_rect(icons_left, band_rect, 3);

    let selector_right = icons_left - COLUMN_GAP;
    let selector_rect = egui::Rect::from_min_size(
        egui::pos2(selector_right - selector_width, band_rect.top()),
        egui::vec2(selector_width, CARD_ROW_H),
    );

    let dot_rect = egui::Rect::from_min_size(
        band_rect.left_top(),
        egui::vec2(DOT_SIZE, band_rect.height()),
    );
    let name_rect = egui::Rect::from_min_size(
        egui::pos2(dot_rect.right() + COLUMN_GAP, row_rect.top()),
        egui::vec2(name_w, row_rect.height()),
    );

    render_dot(ui, palette, dot_rect, card.dot);
    let anchor_rect = render_main(ui, palette, name_rect, &text);
    if let Some(phase) = card.fetching {
        let bar_rect = egui::Rect::from_min_size(
            egui::pos2(name_rect.left(), anchor_rect.bottom() + FETCH_BAR_GAP),
            egui::vec2(name_rect.width(), FETCH_BAR_H),
        );
        paint_fetch_bar(ui, palette, bar_rect, phase);
    }
    if let Some((text, who)) = note {
        let slot_rect = egui::Rect::from_min_size(
            egui::pos2(selector_rect.left() - NOTE_SLOT_W, band_rect.top()),
            egui::vec2(NOTE_SLOT_W, band_rect.height()),
        );
        render_note_slot(ui, palette, slot_rect, card, text, who);
    }
    let selector_response = render_selector(ui, palette, selector_rect, card);

    let (action, kebab_response) = render_icons(
        ui,
        palette,
        card,
        busy,
        [fetch_rect, lock_rect, open_rect, kebab_rect],
    );

    CardRow {
        action,
        selector_rect,
        selector_response,
        kebab_rect,
        kebab_response,
    }
}

fn current_note(card: &VersionCard) -> Option<(&str, &str)> {
    card.sources
        .iter()
        .find(|option| option.kind == SourceRowKind::Current)
        .and_then(|option| option.note.as_ref())
        .map(|(text, who)| (text.as_str(), who.as_str()))
}

fn render_note_slot(
    ui: &egui::Ui,
    palette: ThemePalette,
    slot_rect: egui::Rect,
    card: &VersionCard,
    text: &str,
    who: &str,
) {
    if ui.is_rect_visible(slot_rect) {
        versions_icons::paint_note(
            ui.painter(),
            slot_rect.center(),
            redesign_text_muted(palette),
        );
    }
    ui.interact(
        slot_rect,
        ui.scope_id().with(("versions_card_note", &card.tp2)),
        egui::Sense::hover(),
    )
    .on_hover_text(format!("{text}\n\u{2014} {who}"));
}

fn render_icons(
    ui: &egui::Ui,
    palette: ThemePalette,
    card: &VersionCard,
    busy: bool,
    [fetch_rect, lock_rect, open_rect, kebab_rect]: [egui::Rect; 4],
) -> (Option<Step2Action>, egui::Response) {
    let mut action = None;

    if card.offer != FetchOffer::None && card.fetching.is_none() {
        let response = render_fetch_icon(ui, palette, fetch_rect, card);
        if response.clicked() {
            action = Some(Step2Action::DownloadUpdateFor {
                tp2: card.tp2.clone(),
            });
        }
    }

    let lock_response =
        render_lock_icon(ui, palette, lock_rect, card.tp2.as_str(), card.locked, busy);
    if lock_response.clicked() && !busy {
        action = Some(Step2Action::SetModUpdateLocked {
            tp2: card.tp2.clone(),
            locked: !card.locked,
        });
    }

    if let Some(url) = card.open_url.as_ref() {
        let response = render_open_icon(ui, palette, open_rect, card.tp2.as_str());
        if response.clicked() {
            action = Some(Step2Action::OpenSelectedWeb(url.clone()));
        }
    }

    let kebab_response = icon_button_at(
        ui,
        palette,
        kebab_rect,
        card.tp2.as_str(),
        "kebab",
        versions_icons::paint_kebab,
        None,
    );

    (action, kebab_response)
}

fn icon_slot_rect(icons_left: f32, row_rect: egui::Rect, index: u8) -> egui::Rect {
    let offset = f32::from(index).mul_add(ICON_SIZE + ICON_GAP, icons_left);
    egui::Rect::from_min_size(
        egui::pos2(offset, row_rect.top()),
        egui::vec2(ICON_SIZE, row_rect.height()),
    )
}

fn render_dot(ui: &egui::Ui, palette: ThemePalette, rect: egui::Rect, dot: CardDot) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let color = match dot {
        CardDot::Update => redesign_accent(palette),
        CardDot::Warn => redesign_warning(palette),
        CardDot::Bad => redesign_error(palette),
        CardDot::Neutral => redesign_text_faint(palette),
    };
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

struct CardText {
    title: String,
    status: String,
    name_font: egui::FontId,
    status_font: egui::FontId,
}

impl CardText {
    fn new(card: &VersionCard) -> Self {
        Self {
            title: card_title(card),
            status: status_text(card),
            name_font: egui::FontId::new(
                NAME_FONT_SIZE,
                egui::FontFamily::Name("poppins_medium".into()),
            ),
            status_font: egui::FontId::new(
                STATUS_FONT_SIZE,
                egui::FontFamily::Name("poppins_light".into()),
            ),
        }
    }

    fn stack_height(&self, ui: &egui::Ui, width: f32) -> f32 {
        let name_h = ui
            .painter()
            .layout(
                self.title.clone(),
                self.name_font.clone(),
                egui::Color32::WHITE,
                width,
            )
            .size()
            .y;
        if self.status.is_empty() {
            name_h
        } else {
            name_h + STACK_GAP + text_height(ui, &self.status, &self.status_font)
        }
    }
}

fn render_main(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    rect: egui::Rect,
    text: &CardText,
) -> egui::Rect {
    let stack_h = text.stack_height(ui, rect.width());
    let offset = (rect.height() - stack_h) / 2.0;
    let stack_rect = egui::Rect::from_min_size(
        rect.min + egui::vec2(0.0, offset),
        egui::vec2(rect.width(), stack_h),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(stack_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.spacing_mut().item_spacing.y = STACK_GAP;
    let name_rect = child
        .add(
            egui::Label::new(
                egui::RichText::new(&text.title)
                    .font(text.name_font.clone())
                    .color(redesign_text_primary(palette)),
            )
            .wrap(),
        )
        .rect;
    if text.status.is_empty() {
        return name_rect;
    }
    child
        .add(
            egui::Label::new(
                egui::RichText::new(&text.status)
                    .font(text.status_font.clone())
                    .color(redesign_text_muted(palette)),
            )
            .truncate(),
        )
        .rect
}

pub(super) fn card_title(card: &VersionCard) -> String {
    card_title_with(catalog_human_name(&card.tp2).as_deref(), card)
}

fn card_title_with(human_name: Option<&str>, card: &VersionCard) -> String {
    mod_display_label_with_name(human_name, &card.tp2)
}

fn text_height(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE)
        .size()
        .y
}

fn status_text(card: &VersionCard) -> String {
    match card.fetching {
        Some(FetchPhase::Downloading(Some(fraction))) => {
            format!("Fetching\u{2026} {}%", percent_floor(fraction))
        }
        Some(FetchPhase::Downloading(None)) => "Fetching\u{2026}".to_string(),
        Some(FetchPhase::ExtractQueued) => "Queued to extract".to_string(),
        Some(FetchPhase::Extracting) => "Extracting\u{2026}".to_string(),
        Some(FetchPhase::Extracted) => "Extracted".to_string(),
        Some(FetchPhase::Rescanning) => "Rescanning\u{2026}".to_string(),
        None if card.queued => "Queued for fetch".to_string(),
        None => card.status_line.clone(),
    }
}

fn percent_floor(fraction: f32) -> u8 {
    (0_u8..=100)
        .rev()
        .find(|pct| f32::from(*pct) <= fraction.clamp(0.0, 1.0) * 100.0)
        .unwrap_or(0)
}

fn paint_fetch_bar(ui: &egui::Ui, palette: ThemePalette, rect: egui::Rect, phase: FetchPhase) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let radius = egui::CornerRadius::same(FETCH_BAR_RADIUS);
    ui.painter()
        .rect_filled(rect, radius, redesign_border_soft(palette));
    if let Some(fraction) = fetch_bar_fraction(phase) {
        let fill = egui::Rect::from_min_size(
            rect.min,
            egui::vec2(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
        );
        ui.painter()
            .rect_filled(fill, radius, redesign_accent(palette));
    }
}

const fn fetch_bar_fraction(phase: FetchPhase) -> Option<f32> {
    match phase {
        FetchPhase::Downloading(fraction) => fraction,
        FetchPhase::ExtractQueued | FetchPhase::Extracting | FetchPhase::Extracted => Some(1.0),
        FetchPhase::Rescanning => None,
    }
}

fn render_selector(
    ui: &egui::Ui,
    palette: ThemePalette,
    rect: egui::Rect,
    card: &VersionCard,
) -> egui::Response {
    let id = ui.scope_id().with((card.tp2.as_str(), "versions_selector"));
    let response = ui.interact(rect, id, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let border_color = if response.hovered() {
            redesign_accent(palette)
        } else {
            redesign_border_strong(palette)
        };
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8),
            redesign_shell_bg(palette),
        );
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8),
            egui::Stroke::new(REDESIGN_BORDER_WIDTH_PX, border_color),
            egui::StrokeKind::Inside,
        );
        let caret_center = egui::pos2(rect.right() - 14.0, rect.center().y);
        versions_icons::paint_caret_down(ui.painter(), caret_center, redesign_text_faint(palette));

        let text_rect = egui::Rect::from_min_max(
            rect.min + egui::vec2(10.0, 0.0),
            egui::pos2(caret_center.x - 8.0, rect.max.y),
        );
        paint_selector_texts(ui, palette, text_rect, card);
    }
    if card.source_id.is_some() {
        response.on_hover_text(card.selector_hover.clone())
    } else {
        response
    }
}

fn paint_selector_texts(
    ui: &egui::Ui,
    palette: ThemePalette,
    text_rect: egui::Rect,
    card: &VersionCard,
) {
    let light = egui::FontFamily::Name("poppins_light".into());
    let texts = if card.source_id.is_some() {
        vec![
            egui::RichText::new(card.layer)
                .size(10.0)
                .family(light.clone())
                .color(redesign_text_faint(palette)),
            egui::RichText::new(&card.rule_words)
                .size(13.0)
                .family(light)
                .color(redesign_text_primary(palette)),
        ]
    } else {
        vec![
            egui::RichText::new("Click to add a source")
                .size(13.0)
                .family(light)
                .color(redesign_text_muted(palette)),
        ]
    };
    let mut x = text_rect.left();
    for text in texts {
        let galley = egui::WidgetText::from(text).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            (text_rect.right() - x).max(0.0),
            egui::FontSelection::Default,
        );
        let size = galley.size();
        let pos = egui::pos2(x, size.y.mul_add(-0.5, text_rect.center().y));
        ui.painter()
            .galley(pos, galley, redesign_text_primary(palette));
        x += size.x + SELECTOR_TEXT_GAP;
    }
}

fn icon_button_at(
    ui: &egui::Ui,
    palette: ThemePalette,
    rect: egui::Rect,
    tp2: &str,
    salt: &str,
    paint: impl FnOnce(&egui::Painter, egui::Pos2, egui::Color32),
    active_color: Option<egui::Color32>,
) -> egui::Response {
    let id = ui.scope_id().with((tp2, salt));
    let response = ui.interact(rect, id, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(
                rect,
                egui::CornerRadius::same(REDESIGN_BORDER_RADIUS_U8),
                redesign_hover_overlay(palette),
            );
        }
        let color = active_color.unwrap_or_else(|| redesign_text_muted(palette));
        paint(painter, rect.center(), color);
    }
    response
}

fn render_fetch_icon(
    ui: &egui::Ui,
    palette: ThemePalette,
    rect: egui::Rect,
    card: &VersionCard,
) -> egui::Response {
    icon_button_at(
        ui,
        palette,
        rect,
        card.tp2.as_str(),
        "fetch",
        versions_icons::paint_down_arrow,
        fetch_arrow_color(palette, card),
    )
    .on_hover_text(fetch_label(card))
}

fn fetch_arrow_color(palette: ThemePalette, card: &VersionCard) -> Option<egui::Color32> {
    card.offer.can_fetch().then(|| redesign_accent(palette))
}

pub(super) fn fetch_label(card: &VersionCard) -> String {
    let verb = if card.offer.can_fetch() {
        "Fetch"
    } else {
        "Fetch again"
    };
    card.target
        .as_deref()
        .map_or_else(|| verb.to_string(), |target| format!("{verb} {target}"))
}

fn render_lock_icon(
    ui: &egui::Ui,
    palette: ThemePalette,
    rect: egui::Rect,
    tp2: &str,
    locked: bool,
    busy: bool,
) -> egui::Response {
    let tip = if locked {
        "Locked \u{00B7} Fetch skips this mod"
    } else {
        "Lock this version"
    };
    let color = if busy {
        Some(redesign_text_faint(palette).gamma_multiply(0.6))
    } else {
        locked.then(|| redesign_accent(palette))
    };
    icon_button_at(
        ui,
        palette,
        rect,
        tp2,
        "lock",
        move |painter, center, resolved_color| {
            versions_icons::paint_glyph(
                painter,
                center,
                if locked {
                    versions_icons::GLYPH_LOCK
                } else {
                    versions_icons::GLYPH_UNLOCK
                },
                resolved_color,
            );
        },
        color,
    )
    .on_hover_text(tip)
}

fn render_open_icon(
    ui: &egui::Ui,
    palette: ThemePalette,
    rect: egui::Rect,
    tp2: &str,
) -> egui::Response {
    icon_button_at(
        ui,
        palette,
        rect,
        tp2,
        "open",
        |painter, center, color| {
            versions_icons::paint_glyph(
                painter,
                center,
                versions_icons::GLYPH_EXTERNAL_LINK,
                color,
            );
        },
        None,
    )
    .on_hover_text("Open source in browser")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::versions_view::CardStatus;

    fn card_in(phase: Option<FetchPhase>) -> VersionCard {
        VersionCard {
            provider: None,
            tp2: "a".to_string(),
            name: "A".to_string(),
            status: CardStatus::Fetch,
            dot: CardDot::Update,
            status_line: "1.0 \u{2192} 2.0".to_string(),
            target: Some("2.0".to_string()),
            locked: false,
            offer: FetchOffer::Fetch,
            layer: "BIO default",
            rule_words: String::new(),
            selector_hover: String::new(),
            open_url: None,
            repo: None,
            source_id: None,
            sources: Vec::new(),
            fetching: phase,
            queued: false,
        }
    }

    struct CardConfigRoot(std::path::PathBuf);

    impl CardConfigRoot {
        fn new() -> Self {
            Self::with_setup(|_| Ok(())).unwrap()
        }

        fn with_setup(
            setup: impl FnOnce(&std::path::Path) -> std::io::Result<()>,
        ) -> std::io::Result<Self> {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "bio_versions_card_test_{}_{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&root)?;
            let guard = Self(root);
            crate::platform_defaults::set_config_dir_override(Some(guard.0.clone()));
            setup(&guard.0)?;
            Ok(guard)
        }
    }

    impl Drop for CardConfigRoot {
        fn drop(&mut self) {
            crate::platform_defaults::clear_config_dir_override_if(&self.0);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn card_fixture_cleans_partial_setup_and_unwind() {
        let failed_path = std::cell::RefCell::new(std::path::PathBuf::new());
        let result = CardConfigRoot::with_setup(|path| {
            failed_path.replace(path.to_path_buf());
            std::fs::write(path.join("partial"), "fixture")?;
            Err(std::io::Error::other("controlled setup failure"))
        });
        assert!(result.is_err());
        assert!(!failed_path.borrow().exists());
        let unwind_path = std::cell::RefCell::new(std::path::PathBuf::new());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = CardConfigRoot::with_setup(|path| {
                unwind_path.replace(path.to_path_buf());
                std::fs::write(path.join("partial"), "fixture")?;
                panic!("controlled setup unwind")
            });
        }));
        assert!(result.is_err());
        assert!(!unwind_path.borrow().exists());
        let path = {
            let root = CardConfigRoot::new();
            root.0.clone()
        };
        assert!(!path.exists());
    }

    fn rendered_card(tp2: &str) -> (f32, String) {
        let card = VersionCard {
            provider: None,
            tp2: tp2.to_string(),
            ..card_in(None)
        };
        let mut fonts_ready = false;
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1000.0, 300.0))
            .build_ui_state(
                move |root_ui, height: &mut f32| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts_ready {
                        crate::ui::shared::redesign_fonts::install_redesign_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        *height = render(ui, ThemePalette::Dark, &card, 430.0, false, false)
                            .rect
                            .height();
                    });
                },
                0.0_f32,
            );
        harness.run_steps(3);
        let title = card_title(&VersionCard {
            provider: None,
            tp2: tp2.to_string(),
            ..card_in(None)
        });
        let painted = harness
            .output()
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_string()),
                _ => None,
            })
            .find(|text| title.starts_with(text.as_str()) && !text.is_empty())
            .unwrap_or_default();
        (*harness.state(), painted)
    }

    #[test]
    fn a_long_card_title_wraps_in_full_and_the_card_grows() {
        let _root = CardConfigRoot::new();
        let (short_h, _) = rendered_card("short");
        let long_tp2 = "a very long mod name that cannot fit in one line of the versions card";
        let (long_h, painted) = rendered_card(long_tp2);
        assert_eq!(
            painted,
            card_title(&VersionCard {
                provider: None,
                tp2: long_tp2.to_string(),
                ..card_in(None)
            })
        );
        assert!(
            long_h > short_h,
            "long title card {long_h} is not taller than short {short_h}"
        );
    }

    #[test]
    fn versions_card_title_follows_the_display_format() {
        use crate::app::mod_display_name::{NamesShownForTest, set_display_mod_names};

        let card = VersionCard {
            provider: None,
            tp2: "biocardtweaks".to_string(),
            name: "biocardtweaks-folder".to_string(),
            ..card_in(None)
        };
        let _names = NamesShownForTest::new(false);
        for (show_names, expected) in [(true, "Tweaks Anthology"), (false, "biocardtweaks")] {
            set_display_mod_names(show_names);
            assert_eq!(card_title_with(Some("Tweaks Anthology"), &card), expected);
            assert_eq!(card_title_with(None, &card), "biocardtweaks");
        }
    }

    #[test]
    fn status_text_names_the_three_unpack_states() {
        assert_eq!(
            status_text(&card_in(Some(FetchPhase::ExtractQueued))),
            "Queued to extract"
        );
        assert_eq!(
            status_text(&card_in(Some(FetchPhase::Extracting))),
            "Extracting\u{2026}"
        );
        assert_eq!(
            status_text(&card_in(Some(FetchPhase::Extracted))),
            "Extracted"
        );
        assert_eq!(status_text(&card_in(None)), "1.0 \u{2192} 2.0");
    }

    #[test]
    fn fetch_bar_fill_is_full_for_every_unpack_state() {
        for phase in [
            FetchPhase::ExtractQueued,
            FetchPhase::Extracting,
            FetchPhase::Extracted,
        ] {
            assert_eq!(fetch_bar_fraction(phase), Some(1.0));
        }
        assert_eq!(
            fetch_bar_fraction(FetchPhase::Downloading(Some(0.25))),
            Some(0.25)
        );
        assert_eq!(fetch_bar_fraction(FetchPhase::Downloading(None)), None);
        assert_eq!(fetch_bar_fraction(FetchPhase::Rescanning), None);
    }

    #[test]
    fn refetch_only_card_uses_the_muted_arrow_colour() {
        let palette = ThemePalette::Dark;
        let fetch = card_in(None);
        assert_eq!(
            fetch_arrow_color(palette, &fetch),
            Some(redesign_accent(palette))
        );
        assert_eq!(fetch_label(&fetch), "Fetch 2.0");
        let refetch = VersionCard {
            status: CardStatus::InSync,
            offer: FetchOffer::Refetch,
            ..card_in(None)
        };
        assert_eq!(fetch_arrow_color(palette, &refetch), None);
        assert_eq!(fetch_label(&refetch), "Fetch again 2.0");
        let untargeted = VersionCard {
            target: None,
            ..refetch
        };
        assert_eq!(fetch_label(&untargeted), "Fetch again");
    }
}
