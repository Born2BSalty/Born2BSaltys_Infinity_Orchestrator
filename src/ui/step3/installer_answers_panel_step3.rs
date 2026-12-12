// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::app::language_names::display_language_name;
use crate::app::state::{
    InstallerAnswerDraft, InstallerAnswerTarget, InstallerAnswersEditor, WizardState,
};
use crate::ui::orchestrator::widgets::btn::{BtnOpts, redesign_btn};
use crate::ui::orchestrator::widgets::drawer::{self, DrawerSpec, DrawerWidth};
use crate::ui::orchestrator::widgets::tab_strip::{TabItem, render_tab_strip};
use crate::ui::prompt_planned_path::{planned_eet_bgee_path, render_eet_planned_paths};
use crate::ui::shared::redesign_tokens::{ThemePalette, redesign_text_muted};
use crate::ui::step3::installer_answers_step3::{
    answer_languages, current_target_available, editing_locked, save_current, select_language,
    shows_language_tabs,
};

const SINGLE_LANGUAGE_HINT: &str =
    "Save closes this window. With no answers, it clears this component's saved inputs.";
const LANGUAGE_TAB_HINT: &str = "Save closes this window and saves only this tab. With no answers, it clears this language's answers.";

pub(crate) fn render(ctx: &egui::Context, state: &mut WizardState, palette: ThemePalette) -> bool {
    if editing_locked(state) || !current_target_available(state) {
        state.step3.installer_answers = None;
        return false;
    }
    let planned_bgee_path = planned_eet_bgee_path(&state.step1);
    let Some(mut editor) = state.step3.installer_answers.take() else {
        return false;
    };
    let Some(target) = editor.targets.get(editor.active) else {
        return false;
    };
    let subtitle = format!("{} · {}", target.game_tab, target.title);
    let spec = DrawerSpec {
        id_salt: "step3_installer_answers",
        title: "Installer answers",
        subtitle: &subtitle,
        width: DrawerWidth::Wide,
        header_button: None,
        suppress_escape: false,
    };
    let mut requested_language = None;
    let response = drawer::render(
        ctx,
        palette,
        &spec,
        |ui| requested_language = render_body(ui, &mut editor, palette, planned_bgee_path),
        |ui| {
            let save = redesign_btn(
                ui,
                palette,
                "Save answers",
                BtnOpts {
                    primary: true,
                    ..Default::default()
                },
            )
            .clicked();
            ui.add_space(8.0);
            let defer = redesign_btn(ui, palette, "Close", BtnOpts::default()).clicked();
            (save, defer)
        },
    );
    if response.close_requested || response.footer.1 {
        return false;
    }
    state
        .step3
        .active_game_tab
        .clone_from(&editor.targets[editor.active].game_tab);
    state.step3.installer_answers = Some(editor);
    if let Some(language) = requested_language {
        select_language(state, &language);
        ctx.request_repaint();
    }
    if response.footer.0 {
        match save_current(state) {
            Ok(()) => return true,
            Err(error) => {
                if let Some(editor) = state.step3.installer_answers.as_mut() {
                    editor.status = Some(error);
                }
            }
        }
    }
    false
}

fn render_body(
    ui: &mut egui::Ui,
    editor: &mut InstallerAnswersEditor,
    palette: ThemePalette,
    planned_bgee_path: Option<&str>,
) -> Option<String> {
    if editor.review_missing {
        ui.strong(format!(
            "{} components need installer answers",
            editor
                .targets
                .iter()
                .filter(
                    |target| !crate::ui::step3::installer_answers_step3::has_saved_answers(
                        &target.original_line
                    )
                )
                .count()
        ));
        ui.add_space(12.0);
    }
    if editor.targets.len() > 1 {
        let active = &editor.targets[editor.active];
        let active_title = format!("{} · {}", active.game_tab, active.title);
        let response = egui::ComboBox::from_id_salt("installer_answers_component")
            .selected_text(format!(
                "{} / {} — {}",
                editor.active + 1,
                editor.targets.len(),
                active_title
            ))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (index, target) in editor.targets.iter().enumerate() {
                    if ui
                        .selectable_value(
                            &mut editor.active,
                            index,
                            format!("{} · {}", target.game_tab, target.title),
                        )
                        .changed()
                    {
                        editor.status = None;
                    }
                }
            })
            .response;
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_label("Component");
        });
        ui.add_space(16.0);
    }
    let target = &mut editor.targets[editor.active];
    let questions = render_eet_planned_paths(&target.questions, &target.tp_file, planned_bgee_path);
    ui.label(
        egui::RichText::new(&target.title).family(egui::FontFamily::Name("poppins_medium".into())),
    );
    ui.add_space(10.0);
    let tabs_shown = shows_language_tabs(target);
    let requested_language = if tabs_shown {
        render_language_tabs(ui, target, palette)
    } else {
        None
    };
    ui.label("Enter the answers BIO should send when the installer asks for input. Answers are sent in order. Some questions depend on your game or earlier choices.");
    ui.add_space(18.0);
    let hint = if tabs_shown {
        LANGUAGE_TAB_HINT
    } else {
        SINGLE_LANGUAGE_HINT
    };
    if ui.available_width() >= 900.0 {
        let item_spacing = ui.spacing().item_spacing.x;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 40.0;
            ui.columns(2, |columns| {
                for column in columns.iter_mut() {
                    column.spacing_mut().item_spacing.x = item_spacing;
                }
                render_questions(&mut columns[0], &questions);
                render_answer_section(
                    &mut columns[1],
                    &mut target.answers,
                    &mut editor.status,
                    hint,
                    palette,
                );
            });
        });
    } else {
        render_answer_section(ui, &mut target.answers, &mut editor.status, hint, palette);
        ui.add_space(20.0);
        ui.separator();
        ui.add_space(12.0);
        render_questions(ui, &questions);
    }
    requested_language
}

fn render_language_tabs(
    ui: &mut egui::Ui,
    target: &InstallerAnswerTarget,
    palette: ThemePalette,
) -> Option<String> {
    let languages = answer_languages(target);
    let labels = languages
        .iter()
        .map(|language| display_language_name(language))
        .collect::<Vec<_>>();
    let tabs = languages
        .iter()
        .zip(&labels)
        .map(|(language, label)| TabItem {
            label,
            sub: (*language == target.install_language).then_some("installs"),
        })
        .collect::<Vec<_>>();
    let selected = languages
        .iter()
        .position(|language| *language == target.answer_language)
        .unwrap_or(0);
    let mut active = selected;
    render_tab_strip(ui, palette, &tabs, &mut active);
    let clip = ui.clip_rect();
    let pointer = ui.input(|input| input.pointer.interact_pos());
    if !pointer.is_some_and(|pos| clip.contains(pos)) {
        active = selected;
    }
    ui.add_space(8.0);
    if target.answer_language != target.install_language {
        ui.label(
            egui::RichText::new(format!(
                "{install} is the language this mod installs in. These {lang} answers are kept for sharing and for installs in {lang}.",
                install = display_language_name(&target.install_language),
                lang = display_language_name(&target.answer_language),
            ))
            .color(redesign_text_muted(palette)),
        );
        ui.add_space(10.0);
    }
    (active != selected).then(|| languages[active].clone())
}

fn render_questions(ui: &mut egui::Ui, questions: &str) {
    ui.strong("Possible installer questions");
    ui.add_space(8.0);
    ui.add(egui::Label::new(questions).wrap());
}

fn render_answer_section(
    ui: &mut egui::Ui,
    answers: &mut Vec<InstallerAnswerDraft>,
    status: &mut Option<String>,
    hint: &str,
    palette: ThemePalette,
) {
    ui.strong("Answers to send, in order");
    ui.add_space(8.0);
    if render_answers(ui, answers) {
        *status = None;
    }
    if redesign_btn(ui, palette, "Add answer", BtnOpts::default()).clicked() {
        answers.push(InstallerAnswerDraft::default());
        *status = None;
    }
    ui.add_space(14.0);
    ui.label(egui::RichText::new(hint).color(redesign_text_muted(palette)));
    if let Some(status) = status {
        ui.add_space(12.0);
        ui.label(status.as_str());
    }
}

fn render_answers(ui: &mut egui::Ui, answers: &mut Vec<InstallerAnswerDraft>) -> bool {
    let mut changed = false;
    let mut remove = None;
    for (index, answer) in answers.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("{}.", index + 1));
                let width = (ui.available_width() - 100.0).max(80.0);
                changed |= ui
                    .add_enabled(
                        !answer.blank_enter,
                        egui::TextEdit::singleline(&mut answer.text)
                            .desired_width(width)
                            .hint_text("Answer"),
                    )
                    .changed();
                if ui.button("Remove").clicked() {
                    remove = Some(index);
                }
            });
            changed |= ui
                .checkbox(&mut answer.blank_enter, "Send Enter without text")
                .changed();
            ui.add_space(8.0);
        });
    }
    if let Some(index) = remove {
        answers.remove(index);
        changed = true;
    }
    changed
}

#[cfg(test)]
#[path = "installer_answers_panel_step3_tests.rs"]
mod tests;
