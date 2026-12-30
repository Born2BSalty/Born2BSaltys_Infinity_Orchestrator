// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use crate::app::app_nav::step2_selection_signature;
use crate::app::game_authority::{self, GameSlot};
use crate::app::state::{Step2ModState, Step3ItemState, WizardState};

pub(crate) fn apply_component_unchecks(
    state: &mut WizardState,
    tab_id: &str,
    requests: &[(String, String)],
) {
    let before = step2_selection_signature(state);
    let pending = state.step3.pending_component_uncheck_signature.take();
    let can_preserve_order = !state.step2.is_scanning
        && !state.step1.installs_exactly_from_weidu_logs()
        && state.step3.pending_log_placements.is_empty()
        && state.last_step2_sync_signature.is_some()
        && (state.last_step2_sync_signature.as_ref() == Some(&before)
            || pending.as_ref() == Some(&before));
    let (mods, items, selected) = match game_authority::slot_for_tab(tab_id) {
        GameSlot::First => (
            &mut state.step2.bgee_mods,
            &mut state.step3.bgee_items,
            &mut state.step3.bgee_selected,
        ),
        GameSlot::Second => (
            &mut state.step2.bg2ee_mods,
            &mut state.step3.bg2ee_items,
            &mut state.step3.bg2ee_selected,
        ),
    };
    let mut mirrored = true;
    for (tp_file, component_id) in requests {
        let unchecked = uncheck_component_in_step2(mods, tp_file, component_id);
        let removed = remove_component_from_step3_items(items, selected, tp_file, component_id);
        mirrored &= unchecked == removed;
    }

    if can_preserve_order && mirrored {
        let after = step2_selection_signature(state);
        if after != before || pending.as_ref() == Some(&before) {
            state.step3.pending_component_uncheck_signature = Some(after);
        }
    }
}

fn uncheck_component_in_step2(
    mods: &mut [Step2ModState],
    tp_file: &str,
    component_id: &str,
) -> bool {
    let target_tp = tp_file.trim();
    let target_comp = component_id.trim();
    for mod_state in mods {
        if mod_state.tp_file.trim().eq_ignore_ascii_case(target_tp) {
            let mut unchecked = false;
            for component in &mut mod_state.components {
                if component.component_id.trim() == target_comp {
                    unchecked |= component.checked;
                    component.checked = false;
                    component.selected_order = None;
                }
            }
            mod_state.checked = mod_state.components.iter().any(|c| c.checked);
            return unchecked;
        }
    }
    false
}

fn remove_component_from_step3_items(
    items: &mut Vec<Step3ItemState>,
    selected: &mut Vec<usize>,
    tp_file: &str,
    component_id: &str,
) -> bool {
    let target_tp = tp_file.trim();
    let target_comp = component_id.trim();
    let Some(component_idx) = items.iter().position(|it| {
        !it.is_parent
            && it.tp_file.trim().eq_ignore_ascii_case(target_tp)
            && it.component_id.trim() == target_comp
    }) else {
        return false;
    };
    let block_id = items[component_idx].block_id.clone();
    remove_row_at(items, selected, component_idx);

    let block_has_children = items
        .iter()
        .any(|it| !it.is_parent && it.block_id == block_id);
    if !block_has_children
        && let Some(parent_idx) = items
            .iter()
            .position(|it| it.is_parent && it.block_id == block_id)
    {
        remove_row_at(items, selected, parent_idx);
    }
    true
}

fn remove_row_at(items: &mut Vec<Step3ItemState>, selected: &mut Vec<usize>, idx: usize) {
    let _ = items.remove(idx);
    selected.retain(|v| *v != idx);
    for s in selected.iter_mut() {
        if *s > idx {
            *s -= 1;
        }
    }
}
