// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::ui::orchestrator::widgets::kebab::show_anchored_popup;

use crate::app::game_authority::{self, GameSlot};
use crate::app::state::WizardState;
use crate::app::step3_toolbar::Step3ToolbarSummary;
use crate::ui::orchestrator::widgets::{BtnOpts, redesign_btn};
use crate::ui::shared::redesign_tokens::{
    ThemePalette, redesign_pill_danger, redesign_pill_text, redesign_pill_warn,
};
use crate::ui::step2::prompt_popup_step2::open_toolbar_prompt_popup;
use crate::ui::step3::toolbar_support_step3;
use crate::ui::workspace::step4::workspace_step4;
use crate::ui::workspace::widgets::game_tab::game_tab;

const TAB_GAP: f32 = 4.0;
const ITEM_GAP: f32 = 8.0;
const ACTION_LEFT_PAD: f32 = 12.0;
const BTN_GAP: f32 = 6.0;
const SEPARATORS_MENU_ID: &str = "step3_separators_menu";

pub(crate) fn render(
    ui: &mut egui::Ui,
    state: &mut WizardState,
    palette: ThemePalette,
    summary: &Step3ToolbarSummary,
    rect: egui::Rect,
) -> Option<egui::Rect> {
    let row = Step3RowState::from_state(state, summary);
    let mut pending: Option<Step3RowIntent> = None;
    let mut active_tab_rect: Option<egui::Rect> = None;

    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.horizontal(|ui| {
            active_tab_rect = render_tabs(ui, state, palette, row.dual_game);
            if render_conflict_pill(ui, state, palette, &row).is_some_and(|r| r.clicked()) {
                pending = Some(Step3RowIntent::OpenConflict);
            }
            if render_prompt_pill(ui, palette, row.prompt_count).is_some_and(|r| r.clicked()) {
                pending = Some(Step3RowIntent::OpenPrompt);
            }
            render_actions(ui, palette, &row, &mut pending);
        });
    });

    if let Some(intent) = pending {
        match intent {
            Step3RowIntent::OpenConflict => {
                if let Some(target) = row.conflict_target.as_ref() {
                    toolbar_support_step3::open_toolbar_issue_popup(state, target);
                }
            }
            Step3RowIntent::OpenPrompt => {
                open_toolbar_prompt_popup(
                    state,
                    &format!("Prompt Components ({})", state.step3.active_game_tab),
                );
            }
            Step3RowIntent::Undo => toolbar_support_step3::undo_active(state),
            Step3RowIntent::Redo => toolbar_support_step3::redo_active(state),
            Step3RowIntent::CollapseAll => toolbar_support_step3::collapse_all_active(state),
            Step3RowIntent::ExpandAll => toolbar_support_step3::expand_all_active(state),
            Step3RowIntent::AddSeparator => {
                toolbar_support_step3::add_separator_from_toolbar(state);
            }
            Step3RowIntent::CollapseSections => {
                toolbar_support_step3::collapse_sections_active(state);
            }
            Step3RowIntent::ExpandSections => toolbar_support_step3::expand_sections_active(state),
        }
    }

    active_tab_rect
}

struct Step3RowState {
    conflict_count: usize,
    conflict_target: Option<crate::app::step3_toolbar::Step3ToolbarIssueTarget>,
    prompt_count: usize,
    can_undo: bool,
    can_redo: bool,
    component_count: usize,
    dual_game: bool,
}

impl Step3RowState {
    fn from_state(state: &WizardState, summary: &Step3ToolbarSummary) -> Self {
        let active_is_bgee =
            game_authority::slot_for_tab(&state.step3.active_game_tab) == GameSlot::First;
        let (conflict_count, conflict_target) = if active_is_bgee {
            (summary.bgee_summary.0, summary.bgee_target.clone())
        } else {
            (summary.bg2ee_summary.0, summary.bg2ee_target.clone())
        };
        Self {
            conflict_count,
            conflict_target,
            prompt_count: if active_is_bgee {
                summary.bgee_prompt_count
            } else {
                summary.bg2ee_prompt_count
            },
            can_undo: if active_is_bgee {
                !state.step3.bgee_undo_stack.is_empty()
            } else {
                !state.step3.bg2ee_undo_stack.is_empty()
            },
            can_redo: if active_is_bgee {
                !state.step3.bgee_redo_stack.is_empty()
            } else {
                !state.step3.bg2ee_redo_stack.is_empty()
            },
            component_count: if active_is_bgee {
                &state.step3.bgee_items
            } else {
                &state.step3.bg2ee_items
            }
            .iter()
            .filter(|item| !item.is_parent)
            .count(),
            dual_game: workspace_step4::is_dual_game(state),
        }
    }
}

fn render_tabs(
    ui: &mut egui::Ui,
    state: &mut WizardState,
    palette: ThemePalette,
    dual_game: bool,
) -> Option<egui::Rect> {
    ui.spacing_mut().item_spacing.x = TAB_GAP;
    let active_tab_rect = if dual_game {
        let first = game_tab(ui, palette, "BGEE", &mut state.step3.active_game_tab);
        let second = game_tab(ui, palette, "BG2EE", &mut state.step3.active_game_tab);
        ui.add_space(ACTION_LEFT_PAD - TAB_GAP);
        first.or(second)
    } else {
        None
    };
    ui.spacing_mut().item_spacing.x = ITEM_GAP;
    active_tab_rect
}

fn render_conflict_pill(
    ui: &mut egui::Ui,
    state: &WizardState,
    palette: ThemePalette,
    row: &Step3RowState,
) -> Option<egui::Response> {
    (row.conflict_count > 0).then(|| {
        let word = if row.conflict_count == 1 {
            "conflict"
        } else {
            "conflicts"
        };
        let issue_word = if row.conflict_count == 1 {
            "issue"
        } else {
            "issues"
        };
        clickable_pill(
            ui,
            palette,
            &format!("{} {}", row.conflict_count, word),
            redesign_pill_danger(palette),
            &format!(
                "{} compatibility {} in the {} Step 3 tab.",
                row.conflict_count, issue_word, state.step3.active_game_tab
            ),
        )
    })
}

fn render_prompt_pill(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    prompt_count: usize,
) -> Option<egui::Response> {
    (prompt_count > 0).then(|| {
        let word = if prompt_count == 1 {
            "prompt"
        } else {
            "prompts"
        };
        clickable_pill(
            ui,
            palette,
            &format!("{prompt_count} {word}"),
            redesign_pill_warn(palette),
            crate::ui::shared::tooltip_global::SHOW_PARSED_PROMPTS,
        )
    })
}

fn render_actions(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    row: &Step3RowState,
    pending: &mut Option<Step3RowIntent>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = BTN_GAP;
        if step3_button(
            ui,
            palette,
            "Expand All",
            true,
            crate::ui::shared::tooltip_global::STEP3_EXPAND_ALL,
        ) {
            *pending = Some(Step3RowIntent::ExpandAll);
        }
        if step3_button(
            ui,
            palette,
            "Collapse All",
            true,
            crate::ui::shared::tooltip_global::STEP3_COLLAPSE_ALL,
        ) {
            *pending = Some(Step3RowIntent::CollapseAll);
        }
        render_separators_menu(ui, palette, row.component_count > 0, pending);
        if step3_button(
            ui,
            palette,
            "Redo",
            row.can_redo,
            crate::ui::shared::tooltip_global::STEP3_REDO,
        ) {
            *pending = Some(Step3RowIntent::Redo);
        }
        if step3_button(
            ui,
            palette,
            "Undo",
            row.can_undo,
            crate::ui::shared::tooltip_global::STEP3_UNDO,
        ) {
            *pending = Some(Step3RowIntent::Undo);
        }
    });
}

fn render_separators_menu(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    can_add: bool,
    pending: &mut Option<Step3RowIntent>,
) {
    let popup_id = egui::Id::unique(SEPARATORS_MENU_ID);
    let response = redesign_btn(
        ui,
        palette,
        "Separators",
        BtnOpts {
            small: true,
            ..Default::default()
        },
    )
    .on_hover_text(crate::ui::shared::tooltip_global::STEP3_SEPARATORS_MENU);
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    show_anchored_popup(
        ui,
        popup_id,
        &response,
        egui::RectAlign::BOTTOM_START,
        |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let entries = [
                ("Add separator", can_add, Step3RowIntent::AddSeparator),
                (
                    "Collapse all sections",
                    true,
                    Step3RowIntent::CollapseSections,
                ),
                ("Expand all sections", true, Step3RowIntent::ExpandSections),
            ];
            for (label, enabled, intent) in entries {
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    *pending = Some(intent);
                    egui::Popup::close_id(ui.ctx(), popup_id);
                }
            }
        },
    );
}

fn step3_button(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    label: &str,
    enabled: bool,
    tooltip: &str,
) -> bool {
    redesign_btn(
        ui,
        palette,
        label,
        BtnOpts {
            small: true,
            disabled: !enabled,
            ..Default::default()
        },
    )
    .on_hover_text(tooltip)
    .clicked()
        && enabled
}

#[derive(Clone, Copy)]
enum Step3RowIntent {
    OpenConflict,
    OpenPrompt,
    Undo,
    Redo,
    CollapseAll,
    ExpandAll,
    AddSeparator,
    CollapseSections,
    ExpandSections,
}

fn clickable_pill(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    label: &str,
    fill: egui::Color32,
    tooltip: &str,
) -> egui::Response {
    let pad_x = 6.0;
    let pad_y = 1.0;
    let text_color = redesign_pill_text(palette);
    let font = egui::FontId::new(10.0, egui::FontFamily::Name("poppins_medium".into()));
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), text_color);
    let size = egui::vec2(
        f32::mul_add(pad_x, 2.0, galley.size().x),
        f32::mul_add(pad_y, 2.0, galley.size().y),
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, egui::CornerRadius::same(7), fill);
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font,
            text_color,
        );
    }
    response.on_hover_text(tooltip.to_owned())
}
