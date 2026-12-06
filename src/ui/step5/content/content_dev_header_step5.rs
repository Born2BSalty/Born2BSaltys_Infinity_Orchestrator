// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::app::game_authority::{self, GameSlot};
use crate::app::state::WizardState;
use crate::app::terminal::EmbeddedTerminal;

const STEP5_TITLE: &str = "Step 5: Install, Logs, Diagnostics";

pub(crate) fn render_dev_header(
    ui: &mut egui::Ui,
    state: &WizardState,
    terminal: Option<&EmbeddedTerminal>,
) {
    ui.heading(step5_title(state, terminal));
    ui.label("Final execution view.");
    ui.add_space(crate::ui::shared::layout_tokens_global::SPACE_LG);
}

fn step5_title(state: &WizardState, terminal: Option<&EmbeddedTerminal>) -> String {
    if !state.step5.install_running {
        return STEP5_TITLE.to_string();
    }
    let Some((slot, index, total)) = terminal.and_then(EmbeddedTerminal::install_mod_progress)
    else {
        return STEP5_TITLE.to_string();
    };
    let game = match slot {
        GameSlot::First => game_authority::first_slot_tab(&state.step1.game_install),
        GameSlot::Second => game_authority::TAB_BG2EE,
    };
    format!("{STEP5_TITLE} — Installing {game} mod {index}/{total}")
}
