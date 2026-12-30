// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use crate::app::answer_sets::{AnswerBook, AnswerSide, outgoing_for_line, tree_with_answers};
use crate::app::app_step3_sync_flow::rebuild_with_separators;
use crate::app::controller::step3_sync;
use crate::app::game_authority::{self, GameSlot};
use crate::app::state::{
    Step1State, Step2ModState, Step2State, Step3ItemState, Step3State, WizardState,
};
use crate::app::step3_separators::{
    DEFAULT_SEPARATOR_NAME, SEPARATOR_BLOCK_PREFIX, SeparatorAnchor, resolve_separator_block_ids,
    sanitize_separator_name,
};
use crate::registry::model::{Game, ModlistEntry};
use crate::registry::workspace_model::{
    ComponentRef, ModlistWorkspaceState, ModsSource, SelectionRecovery, SeparatorBefore,
    SeparatorRef,
};
use crate::settings::store::SettingsStore;

const PARENT_PLACEHOLDER_ID: &str = "__PARENT__";

fn restore_parser_rules(
    workspace: &ModlistWorkspaceState,
    entry: &ModlistEntry,
    wizard_state: &mut WizardState,
) -> Option<String> {
    let code = workspace
        .last_share_code
        .as_deref()
        .or(entry.latest_share_code.as_deref())
        .unwrap_or_default();
    let (rules, dropped, failure) =
        match crate::registry::share_export::checked_workspace_recognition_rules(code, workspace) {
            Ok((rules, dropped)) => (rules, dropped, None),
            Err(err) => {
                let stored = crate::app::mod_installer_parser::merge_recognition_rules(&[
                    &workspace
                        .parser_recognition_rules
                        .clone()
                        .unwrap_or_default(),
                    &crate::app::mod_installer_parser::legacy_choice_rules(
                        workspace
                            .parser_choice_phrases
                            .as_deref()
                            .unwrap_or_default(),
                    ),
                ]);
                let (rules, dropped) =
                    crate::app::mod_installer_parser::sanitize_recognition_rules(&stored);
                (rules, dropped, Some(err))
            }
        };
    crate::app::mod_installer_parser::log_dropped_recognition_rules(&dropped);
    wizard_state.parser_choice_phrases = rules.get("choice_phrase").cloned().unwrap_or_default();
    wizard_state.parser_recognition_rules = rules;
    failure
}

fn sweep_workspace_staging_root(step1: &Step1State, valid: bool) {
    if let Some(root) = validated_workspace_staging_root(step1, valid) {
        crate::mods::sweep_roots_in_background(vec![root]);
    }
}

pub fn populate_wizard_state_from_workspace(
    workspace: &ModlistWorkspaceState,
    entry: &ModlistEntry,
    settings_store: &SettingsStore,
    wizard_state: &mut WizardState,
) -> Option<String> {
    let phrase_failure = restore_parser_rules(workspace, entry, wizard_state);
    if wizard_state
        .pending_install_choice_modlist_id
        .as_deref()
        .is_some_and(|id| id != entry.id)
    {
        wizard_state.pending_install_choice = None;
        wizard_state.pending_install_source = None;
        wizard_state.pending_install_choice_modlist_id = None;
    }
    wizard_state.step2.update_selected_popup_open = false;
    wizard_state.step2.versions_ui = crate::app::state::VersionsDrawerUi::default();
    wizard_state.step2.pending_log_ticks.clear();
    wizard_state.step3.pending_log_placements.clear();
    wizard_state.step3.pending_component_uncheck_signature = None;
    wizard_state.step1.game_install = entry.game.to_legacy_string().to_string();
    wizard_state.step2.active_game_tab = game_authority::normalized_tab(
        &wizard_state.step1.game_install,
        &wizard_state.step2.active_game_tab,
    )
    .to_string();
    wizard_state.step3.active_game_tab = game_authority::normalized_tab(
        &wizard_state.step1.game_install,
        &wizard_state.step3.active_game_tab,
    )
    .to_string();

    crate::install_runtime::per_install_dirs::clear_per_install_fields(&mut wizard_state.step1);
    let settings = settings_store.load().ok().map(|settings| settings.step1);
    if let Some(settings) = settings.as_ref() {
        copy_settings_paths(settings.clone().into(), wizard_state);
    }
    let dirs =
        crate::install_runtime::per_install_dirs::resolve(&entry.destination_folder, entry.game);
    let mut proposed = wizard_state.step1.clone();
    proposed.mods_folder = dirs.mods_folder.to_string_lossy().into_owned();
    select_mods_source(workspace, settings.as_ref(), &mut proposed);
    let validation =
        crate::install_runtime::start_hooks::validate_proposed_destination_working_folders(
            &proposed,
            &entry.destination_folder,
            entry.game,
        )
        .and_then(|()| crate::app::state_validation::validate_working_folders(&proposed));
    let derive_failure = validation
        .and_then(|()| {
            crate::install_runtime::per_install_dirs::derive_per_install_dirs(
                &mut wizard_state.step1,
                &entry.destination_folder,
                entry.game,
            )
            .map(|_| ())
        })
        .err();
    if let Some(err) = derive_failure.as_deref() {
        crate::install_runtime::per_install_dirs::clear_per_install_fields(&mut wizard_state.step1);
        tracing::warn!(
            target = "orchestrator",
            "workspace cold-load re-derive failed: {err}"
        );
    }
    select_mods_source(workspace, settings.as_ref(), &mut wizard_state.step1);
    sweep_workspace_staging_root(&wizard_state.step1, derive_failure.is_none());

    reset_scanned_step2_set(wizard_state);
    wizard_state.step3.answer_book.clear();
    wizard_state.shared_answers.clear();

    let (mods, side) = tree_with_answers(wizard_state, GameSlot::First);
    apply_order_to_mods(&workspace.order_bgee, mods, side);
    let (mods, side) = tree_with_answers(wizard_state, GameSlot::Second);
    apply_order_to_mods(&workspace.order_bg2ee, mods, side);
    if entry.game == Game::IWDEE {
        let (mods, side) = tree_with_answers(wizard_state, GameSlot::First);
        apply_order_to_mods(&workspace.order_iwdee, mods, side);
    }
    recompute_mod_checked(&mut wizard_state.step2.bgee_mods);
    recompute_mod_checked(&mut wizard_state.step2.bg2ee_mods);

    let max_order = max_selected_order(&wizard_state.step2.bgee_mods)
        .max(max_selected_order(&wizard_state.step2.bg2ee_mods));
    wizard_state.step2.next_selection_order = max_order + 1;

    wizard_state.step3.bgee_items = step3_sync::build_step3_items(&wizard_state.step2.bgee_mods);
    wizard_state.step3.bg2ee_items = step3_sync::build_step3_items(&wizard_state.step2.bg2ee_mods);

    let first_tab_key = game_authority::first_slot_tab(&wizard_state.step1.game_install);
    let mut first_collapsed = collapsed_blocks_for_tab(workspace, first_tab_key);
    if first_collapsed.is_empty() && first_tab_key != "BGEE" {
        first_collapsed = collapsed_blocks_for_tab(workspace, "BGEE");
    }
    wizard_state.step3.bgee_collapsed_blocks = first_collapsed;
    wizard_state.step3.bg2ee_collapsed_blocks = collapsed_blocks_for_tab(workspace, "BG2EE");
    restore_workspace_separators(workspace, entry.game, &mut wizard_state.step3);

    wizard_state.step3.bgee_undo_stack.clear();
    wizard_state.step3.bg2ee_undo_stack.clear();
    wizard_state.step3.bgee_redo_stack.clear();
    wizard_state.step3.bg2ee_redo_stack.clear();
    wizard_state.step3.bgee_selected.clear();
    wizard_state.step3.bg2ee_selected.clear();
    wizard_state.step3.bgee_anchor = None;
    wizard_state.step3.bg2ee_anchor = None;

    wizard_state.step5 = crate::app::state::Step5State::default();
    derive_failure.or(phrase_failure)
}

fn reset_scanned_step2_set(wizard_state: &mut WizardState) {
    wizard_state.step2.bgee_mods.clear();
    wizard_state.step2.bg2ee_mods.clear();
    wizard_state.step2.bgee_mod_languages.clear();
    wizard_state.step2.bg2ee_mod_languages.clear();
    wizard_state.step3.bgee_items.clear();
    wizard_state.step3.bg2ee_items.clear();
    wizard_state.step2.selected = None;
    wizard_state.step2.next_selection_order = 1;
    wizard_state.step2.selected_count = 0;
    wizard_state.step2.scan_status.clear();
    wizard_state.step2.last_scan_report = None;
    wizard_state.step2.is_scanning = false;
}

fn apply_order_to_mods(
    order: &[ComponentRef],
    mods: &mut [Step2ModState],
    mut side: AnswerSide<'_>,
) {
    for mod_state in mods.iter_mut() {
        for component in &mut mod_state.components {
            component.checked = false;
            component.selected_order = None;
        }
    }
    for (position, item) in order.iter().enumerate() {
        let want_tp2 = crate::app::mod_downloads::normalize_mod_download_tp2(&item.tp2);
        let want_id = item.id.to_string();
        let sets = item.answer_sets();
        for mod_state in mods.iter_mut() {
            if crate::app::mod_downloads::normalize_mod_download_tp2(&mod_state.tp_file) != want_tp2
            {
                continue;
            }
            for component in &mut mod_state.components {
                if component.component_id == want_id && component.selected_order.is_none() {
                    component.checked = true;
                    component.selected_order = Some(position + 1);
                    side.intake_component(component, &sets);
                }
            }
        }
    }
    side.settle(mods);
}

fn recompute_mod_checked(mods: &mut [Step2ModState]) {
    for mod_state in mods.iter_mut() {
        mod_state.checked = mod_state.components.iter().any(|c| c.checked);
    }
}

fn max_selected_order(mods: &[Step2ModState]) -> usize {
    mods.iter()
        .flat_map(|m| m.components.iter())
        .filter_map(|c| c.selected_order)
        .max()
        .unwrap_or(0)
}

fn collapsed_blocks_for_tab(workspace: &ModlistWorkspaceState, tab: &str) -> Vec<String> {
    let prefix = format!("{tab}::");
    let mut out: Vec<String> = workspace
        .step3_group_collapse
        .iter()
        .filter(|(_, collapsed)| **collapsed)
        .filter_map(|(key, _)| key.strip_prefix(&prefix).map(ToString::to_string))
        .collect();
    out.sort();
    out
}

fn restore_workspace_separators(
    workspace: &ModlistWorkspaceState,
    game: Game,
    step3: &mut Step3State,
) {
    step3.pending_separators.clear();
    step3.separator_rename = None;
    let (first_refs, first_order) = if game == Game::IWDEE {
        (&workspace.separators_iwdee, &workspace.order_iwdee)
    } else {
        (&workspace.separators_bgee, &workspace.order_bgee)
    };
    restore_separators(
        step3,
        GameSlot::First,
        anchors_from_refs(first_refs, first_order),
    );
    restore_separators(
        step3,
        GameSlot::Second,
        anchors_from_refs(&workspace.separators_bg2ee, &workspace.order_bg2ee),
    );
}

fn is_separator_before(entry: &ComponentRef, before: &SeparatorBefore) -> bool {
    entry.id == before.id && entry.tp2.eq_ignore_ascii_case(&before.tp2)
}

fn anchors_from_refs(refs: &[SeparatorRef], order: &[ComponentRef]) -> Vec<SeparatorAnchor> {
    refs.iter()
        .map(|separator| SeparatorAnchor {
            name: sanitize_separator_name(&separator.name)
                .unwrap_or_else(|| DEFAULT_SEPARATOR_NAME.to_string()),
            block_id: None,
            collapsed: separator.collapsed,
            following: separator
                .before
                .as_ref()
                .map_or_else(Vec::new, |before| following_from_order(before, order)),
        })
        .collect()
}

fn following_from_order(before: &SeparatorBefore, order: &[ComponentRef]) -> Vec<(String, String)> {
    order
        .iter()
        .position(|entry| is_separator_before(entry, before))
        .map_or_else(
            || vec![(before.tp2.to_ascii_uppercase(), before.id.to_string())],
            |start| {
                order[start..]
                    .iter()
                    .map(|entry| (entry.tp2.to_ascii_uppercase(), entry.id.to_string()))
                    .collect()
            },
        )
}

pub(crate) fn restore_separators(
    step3: &mut Step3State,
    tree: GameSlot,
    anchors: Vec<SeparatorAnchor>,
) {
    step3
        .pending_separators
        .retain(|(pending_tree, _)| *pending_tree != tree);
    if anchors.is_empty() {
        return;
    }
    let (items, collapsed) = match tree {
        GameSlot::First => (&mut step3.bgee_items, &mut step3.bgee_collapsed_blocks),
        GameSlot::Second => (&mut step3.bg2ee_items, &mut step3.bg2ee_collapsed_blocks),
    };
    if items.iter().all(|item| item.is_parent) {
        step3.pending_separators.push((tree, anchors));
        return;
    }
    let anchors = resolve_separator_block_ids(items, &anchors);
    *items = rebuild_with_separators(std::mem::take(items), &anchors);
    collapsed.retain(|block_id| !block_id.starts_with(SEPARATOR_BLOCK_PREFIX));
    collapsed.extend(
        anchors
            .iter()
            .filter(|anchor| anchor.collapsed)
            .filter_map(|anchor| anchor.block_id.clone()),
    );
}

pub fn sync_step3_from_step2_if_changed(wizard_state: &mut WizardState) {
    use crate::app::app_nav::{step2_selection_signature, step3_has_no_real_items};
    use crate::app::app_step3_sync_flow::reconcile_step3_from_step2;

    let uncheck_signature = wizard_state
        .step3
        .pending_component_uncheck_signature
        .take();
    if wizard_state.step2.is_scanning || wizard_state.step1.installs_exactly_from_weidu_logs() {
        return;
    }
    let signature = step2_selection_signature(wizard_state);
    let changed = wizard_state
        .last_step2_sync_signature
        .as_deref()
        .is_none_or(|existing| existing != signature);
    if step3_has_no_real_items(wizard_state) || changed {
        let preserve_current_order = wizard_state.last_step2_sync_signature.is_some()
            && wizard_state.step3.pending_log_placements.is_empty()
            && uncheck_signature.as_ref() == Some(&signature);
        reconcile_step3_from_step2(wizard_state, preserve_current_order);
        wizard_state.set_last_step2_sync_signature(signature);
    }
}

#[must_use]
pub fn extract_workspace_state_from_wizard(
    wizard_state: &WizardState,
    prior: &ModlistWorkspaceState,
) -> ModlistWorkspaceState {
    let first_tab = game_authority::first_slot_tab(&wizard_state.step1.game_install);
    let (prior_first, prior_first_separators) = if first_tab == "IWDEE" {
        (&prior.order_iwdee, &prior.separators_iwdee)
    } else {
        (&prior.order_bgee, &prior.separators_bgee)
    };

    let mut selection_recovery = prior.selection_recovery.clone();
    let first = saved_tab(
        wizard_state,
        GameSlot::First,
        prior_first,
        prior_first_separators,
        selection_recovery.get_mut(first_tab),
    );
    let second = saved_tab(
        wizard_state,
        GameSlot::Second,
        &prior.order_bg2ee,
        &prior.separators_bg2ee,
        selection_recovery.get_mut("BG2EE"),
    );
    selection_recovery.retain(|_, recovery| !recovery.is_empty());
    let (order_iwdee, separators_iwdee) = if wizard_state.step1.game_install == "IWDEE" {
        (first.order.clone(), first.separators.clone())
    } else {
        (prior.order_iwdee.clone(), prior.separators_iwdee.clone())
    };
    let (order_bgee, separators_bgee) = if first_tab == "IWDEE" {
        (prior.order_bgee.clone(), prior.separators_bgee.clone())
    } else {
        (first.order, first.separators)
    };

    let mut step3_group_collapse = prior.step3_group_collapse.clone();
    let first_tab_key = game_authority::first_slot_tab(&wizard_state.step1.game_install);
    if first_tab_key != game_authority::TAB_BGEE {
        write_collapsed_blocks(&mut step3_group_collapse, game_authority::TAB_BGEE, &[]);
    }
    write_collapsed_blocks(
        &mut step3_group_collapse,
        first_tab_key,
        &wizard_state.step3.bgee_collapsed_blocks,
    );
    write_collapsed_blocks(
        &mut step3_group_collapse,
        "BG2EE",
        &wizard_state.step3.bg2ee_collapsed_blocks,
    );

    ModlistWorkspaceState {
        selection_recovery,
        order_bgee,
        order_bg2ee: second.order,
        order_iwdee,
        separators_bgee,
        separators_bg2ee: second.separators,
        separators_iwdee,
        expand_state: prior.expand_state.clone(),
        step3_group_collapse,
        prompt_overrides: prior.prompt_overrides.clone(),
        last_share_code: prior.last_share_code.clone(),
        parser_choice_phrases: Some(wizard_state.parser_choice_phrases.clone()),
        parser_recognition_rules: Some(workspace_rules_from_wizard(wizard_state)),
        scratch_mods_folder: prior.scratch_mods_folder.clone(),
        dev_scanned_mods_folder: prior.dev_scanned_mods_folder.clone(),
        pending_destination_prep: prior.pending_destination_prep,
        mods_source: prior.mods_source,
        last_rescanned_mods_source: prior.last_rescanned_mods_source,
    }
}

fn workspace_rules_from_wizard(
    wizard: &WizardState,
) -> crate::app::mod_installer_parser::ParserRecognitionRules {
    let mut rules = wizard.parser_recognition_rules.clone();
    if !wizard.parser_choice_phrases.is_empty() {
        let phrases = rules.entry("choice_phrase".to_string()).or_default();
        for phrase in &wizard.parser_choice_phrases {
            if !phrases.contains(phrase) {
                phrases.push(phrase.clone());
            }
        }
    }
    rules
}

pub(crate) fn same_component(a: &ComponentRef, b: &ComponentRef) -> bool {
    a.tp2.eq_ignore_ascii_case(&b.tp2) && a.id == b.id
}

pub(crate) fn merge_unresolved_order(
    mut order: Vec<ComponentRef>,
    recovery: Option<&mut crate::registry::workspace_model::SelectionRecovery>,
) -> Vec<ComponentRef> {
    let Some(recovery) = recovery else {
        return order;
    };
    recovery.unresolved.sort_by_key(|entry| entry.position);
    let mut previous_position = None;
    for entry in &recovery.unresolved {
        if order
            .iter()
            .any(|active| same_component(active, &entry.original))
        {
            continue;
        }
        let position = entry
            .position
            .max(previous_position.map_or(0, |value| value + 1))
            .min(order.len());
        order.insert(position, entry.original.clone());
        previous_position = Some(position);
    }
    for entry in &mut recovery.unresolved {
        if let Some(position) = order
            .iter()
            .position(|active| same_component(active, &entry.original))
        {
            entry.position = position;
        }
    }
    order
}

fn order_from_items(
    items: &[Step3ItemState],
    slot: GameSlot,
    step2: &Step2State,
    book: &AnswerBook,
) -> Vec<ComponentRef> {
    items
        .iter()
        .filter(|item| !item.is_parent && item.component_id != PARENT_PLACEHOLDER_ID)
        .filter_map(|item| {
            let id = item.component_id.trim().parse::<i64>().ok()?;
            let sets = outgoing_for_line(&item.raw_line, &item.tp_file, slot, step2, book);
            Some(
                ComponentRef {
                    tp2: item.tp_file.clone(),
                    id,
                    ..ComponentRef::default()
                }
                .with_answer_sets(sets),
            )
        })
        .collect()
}

const fn keeps_prior_order(
    new_order: &[ComponentRef],
    prior_order: &[ComponentRef],
    scanned_empty: bool,
) -> bool {
    new_order.is_empty() && !prior_order.is_empty() && scanned_empty
}

struct SavedTab {
    order: Vec<ComponentRef>,
    separators: Vec<SeparatorRef>,
}

fn saved_tab(
    wizard_state: &WizardState,
    slot: GameSlot,
    prior_order: &[ComponentRef],
    prior_separators: &[SeparatorRef],
    recovery: Option<&mut SelectionRecovery>,
) -> SavedTab {
    let step3 = &wizard_state.step3;
    let (items, collapsed, mods) = match slot {
        GameSlot::First => (
            &step3.bgee_items,
            &step3.bgee_collapsed_blocks,
            &wizard_state.step2.bgee_mods,
        ),
        GameSlot::Second => (
            &step3.bg2ee_items,
            &step3.bg2ee_collapsed_blocks,
            &wizard_state.step2.bg2ee_mods,
        ),
    };
    let new_order = order_from_items(items, slot, &wizard_state.step2, &step3.answer_book);
    let kept_prior = keeps_prior_order(&new_order, prior_order, mods.is_empty());
    let order = merge_unresolved_order(
        if kept_prior {
            prior_order.to_vec()
        } else {
            new_order
        },
        recovery,
    );
    let pending = step3
        .pending_separators
        .iter()
        .find(|(tree, _)| *tree == slot)
        .map(|(_, anchors)| anchors.as_slice());
    let separators = if items.iter().any(|item| !item.is_parent) {
        separator_refs_from_items(items, collapsed)
    } else if let Some(anchors) = pending {
        separator_refs_from_anchors(anchors, &order)
    } else if kept_prior {
        prior_separators.to_vec()
    } else {
        separator_refs_from_items(items, collapsed)
    };
    SavedTab { order, separators }
}

fn separator_before_row(item: &Step3ItemState) -> Option<SeparatorBefore> {
    if item.is_parent || item.component_id == PARENT_PLACEHOLDER_ID {
        return None;
    }
    let id = item.component_id.trim().parse::<i64>().ok()?;
    Some(SeparatorBefore {
        tp2: item.tp_file.clone(),
        id,
    })
}

fn separator_refs_from_items(items: &[Step3ItemState], collapsed: &[String]) -> Vec<SeparatorRef> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.is_separator())
        .map(|(idx, item)| SeparatorRef {
            name: item.mod_name.clone(),
            collapsed: collapsed.contains(&item.block_id),
            before: items[idx + 1..].iter().find_map(separator_before_row),
        })
        .collect()
}

fn separator_refs_from_anchors(
    anchors: &[SeparatorAnchor],
    order: &[ComponentRef],
) -> Vec<SeparatorRef> {
    anchors
        .iter()
        .map(|anchor| SeparatorRef {
            name: anchor.name.clone(),
            collapsed: anchor.collapsed,
            before: anchor.following.iter().find_map(|(tp2, id)| {
                let id = id.trim().parse::<i64>().ok()?;
                let tp2 = order
                    .iter()
                    .find(|entry| entry.id == id && entry.tp2.eq_ignore_ascii_case(tp2))
                    .map_or_else(|| tp2.clone(), |entry| entry.tp2.clone());
                Some(SeparatorBefore { tp2, id })
            }),
        })
        .collect()
}

fn write_collapsed_blocks(
    map: &mut std::collections::HashMap<String, bool>,
    tab: &str,
    collapsed: &[String],
) {
    let prefix = format!("{tab}::");
    map.retain(|key, _| !key.starts_with(&prefix));
    for block_id in collapsed
        .iter()
        .filter(|block_id| !block_id.starts_with(SEPARATOR_BLOCK_PREFIX))
    {
        map.insert(format!("{prefix}{block_id}"), true);
    }
}

pub fn sync_paths_from_settings(settings_store: &SettingsStore, wizard_state: &mut WizardState) {
    let Ok(settings) = settings_store.load() else {
        return;
    };
    copy_settings_paths(settings.step1.into(), wizard_state);
}

fn copy_settings_paths(from: Step1State, wizard_state: &mut WizardState) {
    let dst = &mut wizard_state.step1;

    dst.bgee_game_folder = from.bgee_game_folder;
    dst.bg2ee_game_folder = from.bg2ee_game_folder;
    dst.iwdee_game_folder = from.iwdee_game_folder;
    dst.global_mods_folder = from.global_mods_folder;
    dst.mods_archive_folder = from.mods_archive_folder;
    dst.mods_backup_folder = from.mods_backup_folder;

    dst.weidu_binary = from.weidu_binary;
    dst.mod_installer_binary = from.mod_installer_binary;
}

#[cfg(test)]
fn apply_mods_source(
    workspace: &ModlistWorkspaceState,
    settings_store: &SettingsStore,
    wizard_state: &mut WizardState,
) {
    let settings = settings_store.load().ok().map(|settings| settings.step1);
    select_mods_source(workspace, settings.as_ref(), &mut wizard_state.step1);
}

fn select_mods_source(
    workspace: &ModlistWorkspaceState,
    settings: Option<&crate::settings::model::Step1Settings>,
    step1: &mut Step1State,
) {
    step1.install_mode = Step1State::INSTALL_MODE_BUILD_FROM_SCANNED_MODS.to_string();
    step1.sync_install_mode_flags();
    if workspace.mods_source == ModsSource::GlobalModsFolder
        && let Some(settings) = settings
    {
        let folder = settings.effective_global_mods_folder();
        if !folder.trim().is_empty() {
            step1.mods_folder = folder.to_string();
            return;
        }
    }
    if let Some(folder) = workspace
        .scratch_mods_folder
        .as_deref()
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
    {
        step1.mods_folder = folder.to_string();
    }
}

#[cfg(test)]
mod working_folder_cold_load_tests {
    use super::*;
    use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
    use crate::registry::model::Game;

    #[test]
    fn working_folders_workspace_cold_load_refuses_before_derivation_and_recovers_sources() {
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for source in 0..3 {
            for conflict in 0..3 {
                let root = CallerRoot::new("cold-load");
                let store = SettingsStore::new_with_path(root.root.join("settings.json"));
                let mut settings = crate::settings::model::AppSettings {
                    step1: root.step1().into(),
                    ..Default::default()
                };
                if source == 2 {
                    settings.step1.global_mods_folder.clear();
                }
                let workspace = ModlistWorkspaceState {
                    mods_source: if source == 0 {
                        ModsSource::InstallationFolder
                    } else {
                        ModsSource::GlobalModsFolder
                    },
                    scratch_mods_folder: Some(
                        root.root.join("scratch").to_string_lossy().into_owned(),
                    ),
                    ..Default::default()
                };
                let entry = ModlistEntry {
                    id: "WFCOLD000001".to_string(),
                    game: Game::BGEE,
                    destination_folder: root.root.to_string_lossy().into_owned(),
                    ..Default::default()
                };
                let valid = settings.clone();
                match conflict {
                    0 => settings
                        .step1
                        .mods_archive_folder
                        .clone_from(&settings.step1.mods_backup_folder),
                    1 => {
                        settings.step1.mods_archive_folder =
                            root.root.join("mods/inside").to_string_lossy().into_owned();
                    }
                    _ => {
                        settings.step1.mods_backup_folder = if source == 1 {
                            settings.step1.global_mods_folder.clone()
                        } else {
                            root.root
                                .join("scratch/inside")
                                .to_string_lossy()
                                .into_owned()
                        };
                    }
                }
                std::fs::write(
                    store.path(),
                    serde_json::to_vec(&settings).expect("settings"),
                )
                .expect("persist permissive settings fixture");
                std::fs::write(root.root.join("sentinel"), b"unchanged cold-load fixture")
                    .expect("sentinel");
                let files = root.snapshot();
                let mut state = WizardState::default();
                state.step1.mods_folder = "stale source".to_string();
                let failure =
                    populate_wizard_state_from_workspace(&workspace, &entry, &store, &mut state);
                assert!(
                    failure
                        .expect("surfaced refusal")
                        .contains("must be separate")
                );
                assert_eq!(
                    state.step1.mods_archive_folder,
                    settings.step1.mods_archive_folder
                );
                assert_eq!(
                    state.step1.mods_backup_folder,
                    settings.step1.mods_backup_folder
                );
                assert_eq!(state.step1.weidu_log_folder, "");
                assert_eq!(root.snapshot(), files);
                store.save(&valid).expect("correct to siblings");
                let failure =
                    populate_wizard_state_from_workspace(&workspace, &entry, &store, &mut state);
                assert!(failure.is_none(), "{failure:?}");
                let expected = if source == 1 {
                    valid.step1.global_mods_folder
                } else {
                    workspace.scratch_mods_folder.expect("scratch source")
                };
                assert_eq!(state.step1.mods_folder, expected);
                assert!(root.root.join("mods").is_dir());
                assert_eq!(
                    std::fs::read(root.root.join("sentinel")).expect("sentinel"),
                    b"unchanged cold-load fixture"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::{Step2ComponentState, Step2ModState};
    use crate::registry::model::{Game, ModlistEntry, ModlistState};

    fn comp(id: &str, label: &str) -> Step2ComponentState {
        Step2ComponentState {
            component_id: id.to_string(),
            label: label.to_string(),
            weidu_group: None,
            collapsible_group: None,
            collapsible_group_is_umbrella: false,
            collapsible_group_combinable: false,
            raw_line: format!("~MOD/MOD.TP2~ #0 #{id} // {label}"),
            prompt_summary: None,
            prompt_events: Vec::new(),
            is_meta_mode_component: false,
            disabled: false,
            compat_kind: None,
            compat_source: None,
            compat_related_mod: None,
            compat_related_component: None,
            compat_graph: None,
            compat_evidence: None,
            disabled_reason: None,
            checked: false,
            selected_order: None,
        }
    }

    fn mod_state(name: &str, tp_file: &str, comps: Vec<Step2ComponentState>) -> Step2ModState {
        Step2ModState {
            name: name.to_string(),
            tp_file: tp_file.to_string(),
            tp2_path: format!("/mods/{tp_file}"),
            readme_path: None,
            ini_path: None,
            web_url: None,
            package_marker: None,
            latest_checked_version: None,
            update_locked: false,
            mod_prompt_summary: None,
            mod_prompt_events: Vec::new(),
            checked: false,
            hidden_components: Vec::new(),
            components: comps,
        }
    }

    fn apply_plain(order: &[ComponentRef], mods: &mut [Step2ModState]) {
        let languages = std::collections::BTreeMap::new();
        let mut book = AnswerBook::default();
        apply_order_to_mods(
            order,
            mods,
            AnswerSide {
                slot: GameSlot::First,
                languages: &languages,
                book: &mut book,
            },
        );
    }

    fn entry(game: Game) -> ModlistEntry {
        ModlistEntry {
            id: "ABCDEFGHIJKL".to_string(),
            name: "Test".to_string(),
            game,
            state: ModlistState::InProgress,
            ..Default::default()
        }
    }

    #[test]
    fn populate_reconstructs_step2_and_step3_from_order() {
        let mut ws = WizardState::default();

        let workspace = ModlistWorkspaceState {
            order_bgee: vec![
                ComponentRef {
                    tp2: "BG1UB/SETUP-BG1UB.TP2".to_string(),
                    id: 0,
                    ..ComponentRef::default()
                },
                ComponentRef {
                    tp2: "EEFIXPACK/EEFIXPACK.TP2".to_string(),
                    id: 2,
                    ..ComponentRef::default()
                },
            ],
            ..Default::default()
        };

        populate_wizard_state_from_workspace(
            &workspace,
            &entry(Game::BGEE),
            &SettingsStore::new_default(),
            &mut ws,
        );

        assert!(
            ws.step2.bgee_mods.is_empty(),
            "Bug B: populate resets the scanned set (re-scan repopulates)"
        );

        ws.step2.bgee_mods = vec![
            mod_state(
                "EEFixPack",
                "EEFIXPACK/EEFIXPACK.TP2",
                vec![comp("0", "Core Fixes"), comp("2", "Game Text Update")],
            ),
            mod_state(
                "BG1UB",
                "BG1UB/SETUP-BG1UB.TP2",
                vec![comp("0", "Restored")],
            ),
        ];
        apply_plain(&workspace.order_bgee, &mut ws.step2.bgee_mods);
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        let max_order =
            max_selected_order(&ws.step2.bgee_mods).max(max_selected_order(&ws.step2.bg2ee_mods));
        ws.step2.next_selection_order = max_order + 1;
        ws.step3.bgee_items = step3_sync::build_step3_items(&ws.step2.bgee_mods);

        assert_eq!(ws.step1.game_install, "BGEE");

        let eefix = &ws.step2.bgee_mods[0];
        let bg1ub = &ws.step2.bgee_mods[1];
        assert!(!eefix.components[0].checked, "EEFixPack #0 must stay off");
        assert!(eefix.components[1].checked, "EEFixPack #2 must be on");
        assert_eq!(eefix.components[1].selected_order, Some(2));
        assert!(bg1ub.components[0].checked, "BG1UB #0 must be on");
        assert_eq!(bg1ub.components[0].selected_order, Some(1));
        assert!(eefix.checked);
        assert!(bg1ub.checked);

        let leaves: Vec<&Step3ItemState> = ws
            .step3
            .bgee_items
            .iter()
            .filter(|i| !i.is_parent)
            .collect();
        assert_eq!(leaves.len(), 2, "two component rows expected");
        assert_eq!(leaves[0].tp_file, "BG1UB/SETUP-BG1UB.TP2");
        assert_eq!(leaves[0].component_id, "0");
        assert_eq!(leaves[1].tp_file, "EEFIXPACK/EEFIXPACK.TP2");
        assert_eq!(leaves[1].component_id, "2");
        assert!(ws.step3.bgee_items.iter().any(|i| i.is_parent));
        assert_eq!(ws.step2.next_selection_order, 3);
    }

    #[test]
    fn extract_is_inverse_of_populate_for_order() {
        let mut ws = WizardState::default();
        let workspace = ModlistWorkspaceState {
            order_bgee: vec![
                ComponentRef {
                    tp2: "EEFIXPACK/EEFIXPACK.TP2".to_string(),
                    id: 0,
                    ..ComponentRef::default()
                },
                ComponentRef {
                    tp2: "EEFIXPACK/EEFIXPACK.TP2".to_string(),
                    id: 2,
                    ..ComponentRef::default()
                },
            ],
            ..Default::default()
        };
        populate_wizard_state_from_workspace(
            &workspace,
            &entry(Game::BGEE),
            &SettingsStore::new_default(),
            &mut ws,
        );
        ws.step2.bgee_mods = vec![mod_state(
            "EEFixPack",
            "EEFIXPACK/EEFIXPACK.TP2",
            vec![comp("0", "Core"), comp("2", "GTU")],
        )];
        apply_plain(&workspace.order_bgee, &mut ws.step2.bgee_mods);
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        ws.step3.bgee_items = step3_sync::build_step3_items(&ws.step2.bgee_mods);

        let extracted = extract_workspace_state_from_wizard(&ws, &workspace);
        assert_eq!(extracted.order_bgee, workspace.order_bgee);
    }

    #[test]
    fn cold_restore_keeps_the_first_copy_of_a_duplicated_component() {
        let order = vec![
            ComponentRef {
                tp2: "MOD/MOD.TP2".to_string(),
                id: 3,
                ..ComponentRef::default()
            },
            ComponentRef {
                tp2: "OTHER/OTHER.TP2".to_string(),
                id: 1,
                ..ComponentRef::default()
            },
            ComponentRef {
                tp2: "mod/mod.tp2".to_string(),
                id: 3,
                ..ComponentRef::default()
            },
        ];
        let mut mods = vec![
            mod_state("Mod", "MOD/MOD.TP2", vec![comp("3", "Three")]),
            mod_state("Other", "OTHER/OTHER.TP2", vec![comp("1", "One")]),
        ];
        apply_plain(&order, &mut mods);

        assert!(mods[0].components[0].checked);
        assert_eq!(mods[0].components[0].selected_order, Some(1));
        assert_eq!(mods[1].components[0].selected_order, Some(2));
    }

    #[test]
    fn extract_carries_dev_scan_folder_through() {
        let ws = WizardState::default();
        let prior = ModlistWorkspaceState {
            dev_scanned_mods_folder: Some(r"D:\corpus".to_string()),
            ..Default::default()
        };
        let extracted = extract_workspace_state_from_wizard(&ws, &prior);
        assert_eq!(
            extracted.dev_scanned_mods_folder.as_deref(),
            Some(r"D:\corpus")
        );
    }

    #[test]
    fn extract_carries_mods_source_fields_through() {
        use crate::registry::workspace_model::ModsSource;
        let ws = WizardState::default();
        let prior = ModlistWorkspaceState {
            mods_source: ModsSource::GlobalModsFolder,
            last_rescanned_mods_source: ModsSource::GlobalModsFolder,
            ..Default::default()
        };
        let extracted = extract_workspace_state_from_wizard(&ws, &prior);
        assert_eq!(extracted.mods_source, ModsSource::GlobalModsFolder);
        assert_eq!(
            extracted.last_rescanned_mods_source,
            ModsSource::GlobalModsFolder
        );
    }

    #[test]
    fn apply_mods_source_installation_uses_scratch_folder() {
        use crate::registry::workspace_model::ModsSource;
        let workspace = ModlistWorkspaceState {
            mods_source: ModsSource::InstallationFolder,
            scratch_mods_folder: Some(r"D:\scratch\mods".to_string()),
            ..Default::default()
        };
        let mut ws = WizardState::default();
        apply_mods_source(&workspace, &SettingsStore::new_default(), &mut ws);
        assert_eq!(ws.step1.mods_folder, r"D:\scratch\mods");
    }

    #[test]
    fn apply_mods_source_default_behaves_as_installation_folder() {
        use crate::registry::workspace_model::ModsSource;
        let workspace = ModlistWorkspaceState {
            scratch_mods_folder: Some(r"D:\scratch\mods".to_string()),
            ..Default::default()
        };
        assert_eq!(
            workspace.mods_source,
            ModsSource::InstallationFolder,
            "default mods_source must be InstallationFolder"
        );
        let mut ws = WizardState::default();
        apply_mods_source(&workspace, &SettingsStore::new_default(), &mut ws);
        assert_eq!(
            ws.step1.mods_folder, r"D:\scratch\mods",
            "default source (InstallationFolder) must use scratch folder"
        );
    }

    #[test]
    fn apply_mods_source_always_resets_a_leaked_install_mode() {
        use crate::registry::workspace_model::ModsSource;
        let workspace = ModlistWorkspaceState {
            mods_source: ModsSource::InstallationFolder,
            scratch_mods_folder: None,
            ..Default::default()
        };
        let mut ws = WizardState::default();
        ws.step1.install_mode = Step1State::INSTALL_MODE_EXACT_WEIDU_LOGS.to_string();
        ws.step1.mods_folder = "C:\\keep".to_string();
        apply_mods_source(&workspace, &SettingsStore::new_default(), &mut ws);
        assert_eq!(
            ws.step1.install_mode,
            Step1State::INSTALL_MODE_BUILD_FROM_SCANNED_MODS
        );
        assert!(!ws.step1.installs_exactly_from_weidu_logs());
        assert_eq!(ws.step1.mods_folder, "C:\\keep");
    }

    #[test]
    fn step3_collapse_round_trips() {
        let mut ws = WizardState::default();
        ws.step3.bgee_collapsed_blocks = vec!["BLOCK_A".to_string(), "BLOCK_B".to_string()];
        ws.step3.bg2ee_collapsed_blocks = vec!["BLOCK_C".to_string()];

        let extracted = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());
        assert_eq!(
            extracted.step3_group_collapse.get("BGEE::BLOCK_A"),
            Some(&true)
        );
        assert_eq!(
            extracted.step3_group_collapse.get("BG2EE::BLOCK_C"),
            Some(&true)
        );

        let mut ws2 = WizardState::default();
        populate_wizard_state_from_workspace(
            &extracted,
            &entry(Game::EET),
            &SettingsStore::new_default(),
            &mut ws2,
        );
        assert!(
            ws2.step3
                .bgee_collapsed_blocks
                .contains(&"BLOCK_A".to_string())
        );
        assert!(
            ws2.step3
                .bgee_collapsed_blocks
                .contains(&"BLOCK_B".to_string())
        );
        assert!(
            ws2.step3
                .bg2ee_collapsed_blocks
                .contains(&"BLOCK_C".to_string())
        );
    }

    #[test]
    fn swap_clears_prior_selection() {
        let mut ws = WizardState::default();
        ws.step2.bgee_mods = vec![mod_state(
            "EEFixPack",
            "EEFIXPACK/EEFIXPACK.TP2",
            vec![comp("0", "Core")],
        )];
        let a = ModlistWorkspaceState {
            order_bgee: vec![ComponentRef {
                tp2: "EEFIXPACK/EEFIXPACK.TP2".to_string(),
                id: 0,
                ..ComponentRef::default()
            }],
            ..Default::default()
        };
        populate_wizard_state_from_workspace(
            &a,
            &entry(Game::BGEE),
            &SettingsStore::new_default(),
            &mut ws,
        );
        assert_eq!(ws.step2.bgee_mods.len(), 0);

        ws.step2.bgee_mods = vec![mod_state(
            "EEFixPack",
            "EEFIXPACK/EEFIXPACK.TP2",
            vec![comp("0", "Core")],
        )];
        ws.step2.bgee_mods[0].components[0].checked = true;

        let b = ModlistWorkspaceState::default();
        populate_wizard_state_from_workspace(
            &b,
            &entry(Game::BGEE),
            &SettingsStore::new_default(),
            &mut ws,
        );
        assert!(
            ws.step2.bgee_mods.is_empty(),
            "Bug B: a swapped-in fresh modlist must NOT inherit the prior \
             modlist's scanned mod set (it must be fully reset, not just \
             unchecked-in-place)"
        );
        assert_eq!(ws.step3.bgee_items.len(), 0);
    }

    #[test]
    fn save_sync_rebuilds_step3_to_empty_when_nothing_is_ticked() {
        let mut ws = WizardState::default();
        ws.step1.game_install = "BGEE".to_string();
        ws.step2.bgee_mods = vec![
            mod_state(
                "EEFixPack",
                "EEFIXPACK/EEFIXPACK.TP2",
                vec![comp("0", "Core Fixes")],
            ),
            mod_state("Tweaks", "TWEAKS/TWEAKS.TP2", vec![comp("1", "Tweak")]),
        ];
        for (order, scanned) in ws.step2.bgee_mods.iter_mut().enumerate() {
            scanned.checked = true;
            scanned.components[0].checked = true;
            scanned.components[0].selected_order = Some(order + 1);
        }

        sync_step3_from_step2_if_changed(&mut ws);
        let leaves = ws.step3.bgee_items.iter().filter(|i| !i.is_parent).count();
        assert_eq!(leaves, 2);

        for scanned in &mut ws.step2.bgee_mods {
            scanned.checked = false;
            scanned.components[0].checked = false;
            scanned.components[0].selected_order = None;
        }

        sync_step3_from_step2_if_changed(&mut ws);
        assert!(ws.step3.bgee_items.iter().all(|i| i.is_parent));
        let empty_signature = crate::app::app_nav::step2_selection_signature(&ws);
        assert_eq!(
            ws.last_step2_sync_signature.as_deref(),
            Some(empty_signature.as_str())
        );
    }

    #[test]
    fn save_sync_never_rebuilds_step3_while_a_scan_runs() {
        let mut ws = WizardState::default();
        ws.step1.game_install = "BGEE".to_string();
        ws.step2.bgee_mods = vec![mod_state(
            "EEFixPack",
            "EEFIXPACK/EEFIXPACK.TP2",
            vec![comp("0", "Core Fixes")],
        )];
        ws.step2.bgee_mods[0].checked = true;
        ws.step2.bgee_mods[0].components[0].checked = true;
        ws.step2.bgee_mods[0].components[0].selected_order = Some(1);
        sync_step3_from_step2_if_changed(&mut ws);
        assert_eq!(
            ws.step3.bgee_items.iter().filter(|i| !i.is_parent).count(),
            1
        );

        ws.step2.is_scanning = true;
        ws.step2.bgee_mods.clear();
        sync_step3_from_step2_if_changed(&mut ws);

        assert_eq!(
            ws.step3.bgee_items.iter().filter(|i| !i.is_parent).count(),
            1
        );

        ws.step2.is_scanning = false;
        ws.step1.install_mode =
            crate::app::state::Step1State::INSTALL_MODE_EXACT_WEIDU_LOGS.to_string();
        sync_step3_from_step2_if_changed(&mut ws);

        assert_eq!(
            ws.step3.bgee_items.iter().filter(|i| !i.is_parent).count(),
            1
        );
    }

    use crate::registry::store_workspace::WorkspaceStore;

    fn scanned_eefix() -> Vec<Step2ModState> {
        vec![mod_state(
            "EEFixPack",
            "EEFIXPACK/EEFIXPACK.TP2",
            vec![comp("0", "Core Fixes"), comp("2", "Game Text Update")],
        )]
    }

    #[test]
    fn bug_a_step2_toggle_round_trips_through_nav_away_write() {
        use crate::install_runtime::start_hooks::working_folder_test_support::CallerRoot;
        let _lock = crate::app::mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = CallerRoot::new("workspace-bug-a");
        let store = WorkspaceStore::new_with_path(root.root.join("workspace.json"));
        let a_entry = entry(Game::BGEE);

        let mut ws = WizardState::default();
        let empty_ws = ModlistWorkspaceState::default();
        populate_wizard_state_from_workspace(
            &empty_ws,
            &a_entry,
            &SettingsStore::new_default(),
            &mut ws,
        );
        ws.step2.bgee_mods = scanned_eefix();

        ws.step2.bgee_mods[0].components[1].checked = true;
        ws.step2.bgee_mods[0].components[1].selected_order = Some(1);
        ws.step2.bgee_mods[0].checked = true;
        assert!(
            ws.step3.bgee_items.is_empty(),
            "the bare toggle must not have synced Step 3 (this is why a \
             Step-3-only extract dropped it pre-fix)"
        );

        let prior = empty_ws.clone();
        sync_step3_from_step2_if_changed(&mut ws);
        let extracted = extract_workspace_state_from_wizard(&ws, &prior);
        store.save(&extracted).expect("temp workspace save");

        assert_eq!(
            extracted.order_bgee,
            vec![ComponentRef {
                tp2: "EEFIXPACK/EEFIXPACK.TP2".to_string(),
                id: 2,
                ..ComponentRef::default()
            }],
            "Bug A: the Step-2 toggle must reach the persisted order"
        );

        let reloaded = store.load().expect("temp workspace load");
        let mut ws2 = WizardState::default();
        populate_wizard_state_from_workspace(
            &reloaded,
            &a_entry,
            &SettingsStore::new_default(),
            &mut ws2,
        );
        ws2.step2.bgee_mods = scanned_eefix();
        apply_plain(&reloaded.order_bgee, &mut ws2.step2.bgee_mods);
        recompute_mod_checked(&mut ws2.step2.bgee_mods);
        ws2.step3.bgee_items = step3_sync::build_step3_items(&ws2.step2.bgee_mods);

        assert!(
            ws2.step2.bgee_mods[0].components[1].checked,
            "Bug A: the toggled component must be checked after resume"
        );
        assert!(
            !ws2.step2.bgee_mods[0].components[0].checked,
            "the untoggled component must stay off"
        );
        let leaves: Vec<&Step3ItemState> = ws2
            .step3
            .bgee_items
            .iter()
            .filter(|i| !i.is_parent)
            .collect();
        assert_eq!(leaves.len(), 1, "exactly the toggled component in Step 3");
        assert_eq!(leaves[0].component_id, "2");
    }

    #[test]
    fn bug_b_scanned_set_does_not_leak_across_modlists() {
        let a_entry = entry(Game::BGEE);
        let b_entry = ModlistEntry {
            id: "BBBBBBBBBBBB".to_string(),
            name: "Fresh".to_string(),
            game: Game::BGEE,
            state: ModlistState::InProgress,
            ..Default::default()
        };

        let a_ws = ModlistWorkspaceState {
            order_bgee: vec![ComponentRef {
                tp2: "EEFIXPACK/EEFIXPACK.TP2".to_string(),
                id: 0,
                ..ComponentRef::default()
            }],
            ..Default::default()
        };

        let mut ws = WizardState::default();
        populate_wizard_state_from_workspace(
            &a_ws,
            &a_entry,
            &SettingsStore::new_default(),
            &mut ws,
        );
        ws.step2.bgee_mods = scanned_eefix();
        apply_plain(&a_ws.order_bgee, &mut ws.step2.bgee_mods);
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        ws.step3.bgee_items = step3_sync::build_step3_items(&ws.step2.bgee_mods);
        assert!(
            ws.step2.bgee_mods[0].components[0].checked,
            "A's selection is live"
        );

        let b_ws = ModlistWorkspaceState::default();
        populate_wizard_state_from_workspace(
            &b_ws,
            &b_entry,
            &SettingsStore::new_default(),
            &mut ws,
        );
        assert!(
            ws.step2.bgee_mods.is_empty(),
            "Bug B: fresh modlist B must start with NO scanned mods (A's \
             scanned set must not leak across the swap)"
        );
        assert_eq!(ws.step3.bgee_items.len(), 0, "Bug B: B's Step 3 empty");
        assert!(
            ws.step2.selected.is_none() && ws.step2.next_selection_order == 1,
            "Bug B: B's Step-2 selection transients reset"
        );

        populate_wizard_state_from_workspace(
            &a_ws,
            &a_entry,
            &SettingsStore::new_default(),
            &mut ws,
        );
        ws.step2.bgee_mods = scanned_eefix();
        apply_plain(&a_ws.order_bgee, &mut ws.step2.bgee_mods);
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        ws.step3.bgee_items = step3_sync::build_step3_items(&ws.step2.bgee_mods);
        assert!(
            ws.step2.bgee_mods[0].components[0].checked,
            "Bug B: swapping back to A restores A's OWN scan + selection"
        );
        assert_eq!(
            ws.step3.bgee_items.iter().filter(|i| !i.is_parent).count(),
            1,
            "Bug B: A's Step 3 restored on the re-swap"
        );
    }

    #[test]
    fn fixrun3_open_then_save_gap_preserves_prior_order_not_wipes_it() {
        let prior = ModlistWorkspaceState {
            order_bgee: vec![
                ComponentRef {
                    tp2: "BG1UB/SETUP-BG1UB.TP2".to_string(),
                    id: 0,
                    ..ComponentRef::default()
                },
                ComponentRef {
                    tp2: "EEFIXPACK/EEFIXPACK.TP2".to_string(),
                    id: 2,
                    ..ComponentRef::default()
                },
            ],
            ..Default::default()
        };

        let mut ws = WizardState::default();
        populate_wizard_state_from_workspace(
            &prior,
            &entry(Game::BGEE),
            &SettingsStore::new_default(),
            &mut ws,
        );
        assert!(
            ws.step2.bgee_mods.is_empty() && ws.step3.bgee_items.is_empty(),
            "populate must have reset the scanned set + Step-3 items"
        );

        let extracted = extract_workspace_state_from_wizard(&ws, &prior);
        assert_eq!(
            extracted.order_bgee, prior.order_bgee,
            "Fix-Run 3: the open-path reset must NOT wipe the persisted order \
             (the reported data-loss regression)"
        );
    }

    #[test]
    fn fixrun3_genuine_deselect_all_still_persists_empty_order() {
        let prior = ModlistWorkspaceState {
            order_bgee: vec![ComponentRef {
                tp2: "EEFIXPACK/EEFIXPACK.TP2".to_string(),
                id: 0,
                ..ComponentRef::default()
            }],
            ..Default::default()
        };

        let mut ws = WizardState::default();
        ws.step2.bgee_mods = scanned_eefix();
        for c in &mut ws.step2.bgee_mods[0].components {
            c.checked = false;
            c.selected_order = None;
        }
        ws.step2.bgee_mods[0].checked = false;
        assert!(
            !ws.step2.bgee_mods.is_empty(),
            "scanned set must be non-empty so the guard does NOT fire"
        );
        assert_eq!(ws.step3.bgee_items.len(), 0, "Step 3 deselected → empty");

        let extracted = extract_workspace_state_from_wizard(&ws, &prior);
        assert!(
            extracted.order_bgee.is_empty(),
            "Fix-Run 3: a genuine deselect-everything edit must persist the \
             empty order (guard must not over-block a non-empty scanned set)"
        );
    }

    #[test]
    fn fixrun3_create_like_empty_prior_still_writes_empty_order() {
        let prior = ModlistWorkspaceState::default();
        let ws = WizardState::default();
        assert!(
            prior.order_bgee.is_empty()
                && ws.step2.bgee_mods.is_empty()
                && ws.step3.bgee_items.is_empty(),
            "from-scratch precondition: prior + scanned + Step 3 all empty"
        );

        let extracted = extract_workspace_state_from_wizard(&ws, &prior);
        assert!(
            extracted.order_bgee.is_empty(),
            "Fix-Run 3: an empty prior must not block an empty save \
             (Create-like first write is allowed)"
        );
    }

    #[test]
    fn cold_load_rederives_per_install_dirs_from_entry_destination_not_settings() {
        let root = TempRoot::named("bio_workspace_loader_fix2");
        let dest = root.0.join("dest");
        let mut fork_entry = entry(Game::EET);
        fork_entry.destination_folder = dest.to_string_lossy().into_owned();

        let mut ws = WizardState::default();
        ws.step1.mods_folder = "GLOBAL_SETTINGS_MODS".to_string();
        ws.step1.bg2ee_log_folder = "GLOBAL_SETTINGS_BG2EE_LOG".to_string();

        let failure = populate_wizard_state_from_workspace(
            &ModlistWorkspaceState::default(),
            &fork_entry,
            &SettingsStore::new_with_path(root.0.join("bio_settings.json")),
            &mut ws,
        );

        assert_eq!(failure, None);
        assert_eq!(
            ws.step1.mods_folder,
            dest.join("mods").to_string_lossy(),
            "mods_folder is rooted at the list's destination"
        );
        assert_eq!(
            ws.step1.bg2ee_log_folder,
            dest.join("weidu_log_source")
                .join("bg2ee")
                .to_string_lossy(),
            "bg2ee_log_folder is <dest>/weidu_log_source/bg2ee"
        );
    }

    #[test]
    fn a_failed_derive_leaves_no_per_list_folder_live() {
        let root = TempRoot::named("bio_loader_derive_fail");
        let blocker = root.0.join("not_a_folder");
        std::fs::write(&blocker, b"x").expect("write blocker file");
        let mut list = entry(Game::BGEE);
        list.name = "Unplugged".to_string();
        list.destination_folder = blocker.join("dest").to_string_lossy().into_owned();

        let mut ws = WizardState::default();
        ws.step1.bgee_log_folder = r"D:\Games\BGEE Modded".to_string();
        ws.step1.bg2ee_log_folder = r"D:\Games\BG2EE Modded".to_string();
        ws.step1.eet_bgee_log_folder = r"D:\Games\EET pre".to_string();
        ws.step1.eet_bg2ee_log_folder = r"D:\Games\EET new".to_string();
        ws.step1.generate_directory = r"D:\Games\BGEE Modded".to_string();
        ws.step1.eet_pre_dir = r"D:\Games\EET pre".to_string();
        ws.step1.eet_new_dir = r"D:\Games\EET new".to_string();
        ws.step1.prepare_target_dirs_before_install = true;
        ws.step1.backup_targets_before_eet_copy = true;

        let failure = populate_wizard_state_from_workspace(
            &ModlistWorkspaceState::default(),
            &list,
            &SettingsStore::new_with_path(root.0.join("bio_settings.json")),
            &mut ws,
        );

        assert!(failure.is_some(), "the derive failure is reported");
        assert_eq!(ws.step1.bgee_log_folder, "");
        assert_eq!(ws.step1.bg2ee_log_folder, "");
        assert_eq!(ws.step1.eet_bgee_log_folder, "");
        assert_eq!(ws.step1.eet_bg2ee_log_folder, "");
        assert_eq!(ws.step1.generate_directory, "");
        assert_eq!(ws.step1.eet_pre_dir, "");
        assert_eq!(ws.step1.eet_new_dir, "");
        assert!(!ws.step1.prepare_target_dirs_before_install);
        assert!(!ws.step1.backup_targets_before_eet_copy);
        assert_eq!(ws.step1.game_install, "BGEE");
    }

    #[test]
    fn opening_a_list_copies_only_global_settings() {
        use crate::settings::model::{AppSettings, Step1Settings};
        let root = TempRoot::named("bio_loader_globals_only");
        let store = SettingsStore::new_with_path(root.0.join("bio_settings.json"));
        let settings = AppSettings {
            step1: Step1Settings {
                bgee_game_folder: root.path_of("src_bgee"),
                mods_archive_folder: root.path_of("archive"),
                ..Step1Settings::default()
            },
            ..AppSettings::default()
        };
        store.save(&settings).expect("save temp settings");
        let mut list = entry(Game::BGEE);
        list.destination_folder = root.path_of("dest");
        let mut ws = WizardState::default();
        ws.step1.eet_bgee_game_folder = r"D:\old\eet bgee".to_string();
        ws.step1.eet_bg2ee_game_folder = r"D:\old\eet bg2ee".to_string();

        let failure = populate_wizard_state_from_workspace(
            &ModlistWorkspaceState::default(),
            &list,
            &store,
            &mut ws,
        );

        assert_eq!(failure, None);
        assert_eq!(ws.step1.bgee_game_folder, root.path_of("src_bgee"));
        assert_eq!(ws.step1.mods_archive_folder, root.path_of("archive"));
        assert_eq!(ws.step1.global_mods_folder, "");
        assert_eq!(ws.step1.eet_bgee_game_folder, "");
        assert_eq!(ws.step1.eet_bg2ee_game_folder, "");
    }

    #[test]
    fn iwdee_collapsed_groups_fall_back_to_the_bgee_key() {
        let mut step3_group_collapse = std::collections::HashMap::new();
        step3_group_collapse.insert("BGEE::BLOCK_A".to_string(), true);
        let workspace = ModlistWorkspaceState {
            step3_group_collapse,
            ..Default::default()
        };

        let mut ws = WizardState::default();
        populate_wizard_state_from_workspace(
            &workspace,
            &entry(Game::IWDEE),
            &SettingsStore::new_default(),
            &mut ws,
        );
        assert!(
            ws.step3
                .bgee_collapsed_blocks
                .contains(&"BLOCK_A".to_string()),
            "an IWDEE list with no IWDEE key falls back to the BGEE key"
        );

        let mut step3_group_collapse = std::collections::HashMap::new();
        step3_group_collapse.insert("IWDEE::BLOCK_B".to_string(), true);
        step3_group_collapse.insert("BGEE::BLOCK_A".to_string(), true);
        let workspace = ModlistWorkspaceState {
            step3_group_collapse,
            ..Default::default()
        };
        let mut ws2 = WizardState::default();
        populate_wizard_state_from_workspace(
            &workspace,
            &entry(Game::IWDEE),
            &SettingsStore::new_default(),
            &mut ws2,
        );
        assert_eq!(ws2.step3.bgee_collapsed_blocks, vec!["BLOCK_B".to_string()]);
    }

    #[test]
    fn saving_an_iwdee_list_retires_its_old_bgee_collapse_keys() {
        let mut step3_group_collapse = std::collections::HashMap::new();
        step3_group_collapse.insert("BGEE::BLOCK_A".to_string(), true);
        step3_group_collapse.insert("BG2EE::BLOCK_Z".to_string(), true);
        let prior = ModlistWorkspaceState {
            step3_group_collapse,
            ..Default::default()
        };

        let mut expanded = WizardState::default();
        expanded.step1.game_install = "IWDEE".to_string();
        let saved = extract_workspace_state_from_wizard(&expanded, &prior);
        assert!(
            !saved
                .step3_group_collapse
                .keys()
                .any(|key| key.starts_with("BGEE::")),
            "an expanded group must not come back collapsed through the old key"
        );

        let mut bgee_list = WizardState::default();
        bgee_list.step1.game_install = "BGEE".to_string();
        bgee_list.step3.bgee_collapsed_blocks = vec!["BLOCK_A".to_string()];
        let kept = extract_workspace_state_from_wizard(&bgee_list, &prior);
        assert!(kept.step3_group_collapse.contains_key("BGEE::BLOCK_A"));
    }

    #[test]
    fn opening_an_iwdee_list_starts_on_the_iwdee_tab() {
        let mut ws = WizardState::default();
        ws.step2.active_game_tab = "BGEE".to_string();
        ws.step3.active_game_tab = "BG2EE".to_string();
        populate_wizard_state_from_workspace(
            &ModlistWorkspaceState::default(),
            &entry(Game::IWDEE),
            &SettingsStore::new_default(),
            &mut ws,
        );
        assert_eq!(ws.step2.active_game_tab, "IWDEE");
        assert_eq!(ws.step3.active_game_tab, "IWDEE");
    }

    #[test]
    fn wlb_inputs_extract_captures_marker() {
        use crate::app::state::Step3ItemState;

        let raw = r"~MOD/MOD.TP2~ #0 #5 // Label // @wlb-inputs: y,D:\test1";

        let mut ws: WizardState = WizardState::default();
        ws.step3.bgee_items = vec![
            Step3ItemState {
                tp_file: "MOD/MOD.TP2".to_string(),
                component_id: "__PARENT__".to_string(),
                mod_name: "MOD".to_string(),
                component_label: "MOD".to_string(),
                raw_line: String::new(),
                prompt_summary: None,
                prompt_events: Vec::new(),
                selected_order: 1,
                block_id: "MOD/MOD.TP2::MOD::segment1".to_string(),
                is_parent: true,
                parent_placeholder: false,
            },
            Step3ItemState {
                tp_file: "MOD/MOD.TP2".to_string(),
                component_id: "5".to_string(),
                mod_name: "MOD".to_string(),
                component_label: "Label".to_string(),
                raw_line: raw.to_string(),
                prompt_summary: None,
                prompt_events: Vec::new(),
                selected_order: 1,
                block_id: "MOD/MOD.TP2::MOD::segment1".to_string(),
                is_parent: false,
                parent_placeholder: false,
            },
        ];

        let extracted = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());

        assert_eq!(extracted.order_bgee.len(), 1, "one leaf in the order");
        assert_eq!(
            extracted.order_bgee[0].wlb_inputs.as_deref(),
            Some(r"y,D:\test1"),
            "wlb_inputs must be captured during extract"
        );
    }

    #[test]
    fn wlb_inputs_restore_reattaches_marker_to_step3() {
        use crate::app::state::Step3ItemState;

        let order = vec![ComponentRef {
            tp2: "MOD/MOD.TP2".to_string(),
            id: 5,
            wlb_inputs: Some(r"y,D:\test1".to_string()),
            ..ComponentRef::default()
        }];

        let mut ws: WizardState = WizardState::default();
        ws.step2.bgee_mods = vec![mod_state(
            "MOD",
            "MOD/MOD.TP2",
            vec![Step2ComponentState {
                component_id: "5".to_string(),
                label: "Label".to_string(),
                weidu_group: None,
                collapsible_group: None,
                collapsible_group_is_umbrella: false,
                collapsible_group_combinable: false,
                raw_line: "~MOD/MOD.TP2~ #0 #5 // Label".to_string(),
                prompt_summary: None,
                prompt_events: Vec::new(),
                is_meta_mode_component: false,
                disabled: false,
                compat_kind: None,
                compat_source: None,
                compat_related_mod: None,
                compat_related_component: None,
                compat_graph: None,
                compat_evidence: None,
                disabled_reason: None,
                checked: false,
                selected_order: None,
            }],
        )];
        let (mods, side) = tree_with_answers(&mut ws, GameSlot::First);
        apply_order_to_mods(&order, mods, side);
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        ws.step3.bgee_items = step3_sync::build_step3_items(&ws.step2.bgee_mods);

        let leaves: Vec<&Step3ItemState> = ws
            .step3
            .bgee_items
            .iter()
            .filter(|i| !i.is_parent)
            .collect();
        assert_eq!(leaves.len(), 1, "restored component present in step3");
        assert!(
            leaves[0].raw_line.contains(r"@wlb-inputs: y,D:\test1"),
            "restored step3 item raw_line must carry the wlb_inputs marker; \
             got: {}",
            leaves[0].raw_line
        );
    }

    #[test]
    fn edit_on_polish_line_saves_both_languages() {
        use crate::app::answer_sets::{AnswerKey, AnswerSets};

        let mut ws = WizardState::default();
        ws.step1.game_install = "BGEE".to_string();
        ws.step2
            .bgee_mod_languages
            .insert("mod".to_string(), "polish".to_string());
        let mut row = comp("5", "Label");
        row.raw_line = "~MOD/MOD.TP2~ #1 #5 // Label".to_string();
        ws.step2.bgee_mods = vec![mod_state("MOD", "MOD/MOD.TP2", vec![row])];
        let order = vec![ComponentRef {
            tp2: "MOD/MOD.TP2".to_string(),
            id: 5,
            wlb_inputs: Some("y".to_string()),
            ..ComponentRef::default()
        }];
        let (mods, side) = tree_with_answers(&mut ws, GameSlot::First);
        apply_order_to_mods(&order, mods, side);
        assert!(
            !ws.step2.bgee_mods[0].components[0]
                .raw_line
                .contains("@wlb-inputs")
        );
        assert_eq!(
            ws.step3
                .answer_book
                .others(&AnswerKey::new(GameSlot::First, "MOD/MOD.TP2", 5)),
            Some(&AnswerSets::from_legacy(Some("y")))
        );
        ws.step3.bgee_items = step3_sync::build_step3_items(&ws.step2.bgee_mods);
        let item = ws
            .step3
            .bgee_items
            .iter_mut()
            .find(|item| !item.is_parent)
            .expect("leaf");
        item.raw_line = crate::app::wlb_inputs::replace_marker(&item.raw_line, "t").unwrap();

        let extracted = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());
        let mut expected = AnswerSets::from_legacy(Some("y"));
        expected.set("polish", "t");
        assert_eq!(extracted.order_bgee[0].answer_sets(), expected);
        assert_eq!(extracted.order_bgee[0].answers, expected);
        assert_eq!(extracted.order_bgee[0].wlb_inputs.as_deref(), Some("y"));
    }

    #[test]
    fn book_cleared_on_list_switch() {
        use crate::app::answer_sets::{AnswerKey, AnswerSets};

        let root = TempRoot::named("bio_loader_book");
        let store = SettingsStore::new_with_path(root.0.join("bio_settings.json"));
        let mut ws = WizardState::default();
        ws.step3.answer_book.set_others(
            AnswerKey::new(GameSlot::First, "MOD/MOD.TP2", 5),
            AnswerSets::from_legacy(Some("y")),
        );
        let mut list = entry(Game::BGEE);
        list.destination_folder = root.path_of("dest");
        populate_wizard_state_from_workspace(
            &ModlistWorkspaceState::default(),
            &list,
            &store,
            &mut ws,
        );
        assert!(ws.step3.answer_book.is_empty());
    }

    #[test]
    fn shared_answers_cleared_by_workspace_open_and_reset() {
        use crate::app::answer_sets::{AnswerKey, AnswerSets};

        let shared = || {
            let mut ws = WizardState::default();
            ws.shared_answers.set_others(
                AnswerKey::new(GameSlot::First, "MOD/MOD.TP2", 5),
                AnswerSets::from_legacy(Some("y")),
            );
            ws
        };

        let root = TempRoot::named("bio_loader_shared_answers");
        let store = SettingsStore::new_with_path(root.0.join("bio_settings.json"));
        let mut opened = shared();
        let mut list = entry(Game::BGEE);
        list.destination_folder = root.path_of("dest");
        populate_wizard_state_from_workspace(
            &ModlistWorkspaceState::default(),
            &list,
            &store,
            &mut opened,
        );
        assert!(opened.shared_answers.is_empty());

        let mut reset = shared();
        reset.reset_workflow_keep_step1();
        assert!(reset.shared_answers.is_empty());
    }

    struct TempRoot(std::path::PathBuf);

    impl TempRoot {
        fn new() -> Self {
            Self::named("bio_loader_global")
        }

        fn named(prefix: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static N: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "{prefix}_{}_{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).expect("create exclusive temp root");
            Self(path)
        }

        fn path_of(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open_list(root: &TempRoot, mods_source: ModsSource, global_folder: &str) -> WizardState {
        use crate::settings::model::{AppSettings, Step1Settings};
        let store = SettingsStore::new_with_path(root.0.join("bio_settings.json"));
        let settings = AppSettings {
            step1: Step1Settings {
                global_mods_folder: global_folder.to_string(),
                ..Step1Settings::default()
            },
            ..AppSettings::default()
        };
        store.save(&settings).expect("save temp settings");
        let workspace = ModlistWorkspaceState {
            mods_source,
            scratch_mods_folder: Some(root.path_of("scratch")),
            ..Default::default()
        };
        let mut list = entry(Game::BGEE);
        list.destination_folder = root.path_of("dest");
        let mut ws = WizardState::default();
        populate_wizard_state_from_workspace(&workspace, &list, &store, &mut ws);
        ws
    }

    #[test]
    fn open_global_list_uses_the_settings_global_folder() {
        let root = TempRoot::new();
        let ws = open_list(&root, ModsSource::GlobalModsFolder, &root.path_of("global"));
        assert_eq!(ws.step1.mods_folder, root.path_of("global"));
        assert!(
            std::path::Path::new(&ws.step1.weidu_log_folder).starts_with(root.0.join("dest")),
            "the per-install derive still runs: {}",
            ws.step1.weidu_log_folder
        );
    }

    #[test]
    fn open_global_list_without_a_global_folder_falls_back_to_the_scratch_folder() {
        let root = TempRoot::new();
        let ws = open_list(&root, ModsSource::GlobalModsFolder, "");
        assert_eq!(ws.step1.mods_folder, root.path_of("scratch"));
    }

    #[test]
    fn opening_a_list_drops_pending_log_ticks() {
        let root = TempRoot::named("bio_loader_logimport");
        let store = SettingsStore::new_with_path(root.0.join("bio_settings.json"));
        let mut list = entry(Game::EET);
        list.destination_folder = root.path_of("dest");
        let mut ws = WizardState::default();
        ws.step2.pending_log_ticks = std::collections::BTreeSet::from(["x".to_string()]);

        populate_wizard_state_from_workspace(
            &ModlistWorkspaceState::default(),
            &list,
            &store,
            &mut ws,
        );

        assert!(ws.step2.pending_log_ticks.is_empty());
    }

    fn lettered_mods(names: &[&str]) -> Vec<Step2ModState> {
        names
            .iter()
            .map(|name| {
                mod_state(
                    name,
                    &format!("{name}/Setup-{name}.tp2"),
                    vec![comp("0", "Main")],
                )
            })
            .collect()
    }

    fn lettered_order(names: &[&str]) -> Vec<ComponentRef> {
        names
            .iter()
            .map(|name| ComponentRef {
                tp2: format!("{name}/Setup-{name}.tp2"),
                id: 0,
                ..ComponentRef::default()
            })
            .collect()
    }

    fn separator_ref(name: &str, collapsed: bool, before: Option<&str>) -> SeparatorRef {
        SeparatorRef {
            name: name.to_string(),
            collapsed,
            before: before.map(|letter| SeparatorBefore {
                tp2: format!("{letter}/Setup-{letter}.tp2"),
                id: 0,
            }),
        }
    }

    fn shape(items: &[Step3ItemState]) -> Vec<String> {
        items
            .iter()
            .map(|item| {
                if item.is_separator() {
                    format!("[{}]", item.mod_name)
                } else if item.is_parent {
                    format!("{}:", item.mod_name)
                } else {
                    format!("{}{}", item.mod_name, item.component_id)
                }
            })
            .collect()
    }

    fn separator_block_id(items: &[Step3ItemState], name: &str) -> String {
        items
            .iter()
            .find(|item| item.is_separator() && item.mod_name == name)
            .map(|item| item.block_id.clone())
            .expect("separator present")
    }

    fn open_workspace(workspace: &ModlistWorkspaceState, game: Game, ws: &mut WizardState) {
        let root = TempRoot::named("bio_loader_separators");
        let store = SettingsStore::new_with_path(root.0.join("bio_settings.json"));
        let mut list = entry(game);
        list.destination_folder = root.path_of("dest");
        populate_wizard_state_from_workspace(workspace, &list, &store, ws);
    }

    fn scan_and_sync(ws: &mut WizardState, names: &[&str], order: &[ComponentRef]) {
        ws.step2.bgee_mods = lettered_mods(names);
        apply_plain(order, &mut ws.step2.bgee_mods);
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        ws.step2.next_selection_order = max_selected_order(&ws.step2.bgee_mods) + 1;
        crate::app::app_step3_sync_flow::sync_step3_from_step2(ws);
    }

    fn manually_ordered_uncheck_state() -> WizardState {
        let names = ["A", "B", "C", "D", "E"];
        let mut ws = WizardState::default();
        ws.step1.game_install = "BGEE".to_string();
        ws.step2.bgee_mods = lettered_mods(&names);
        apply_plain(&lettered_order(&names[..4]), &mut ws.step2.bgee_mods);
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        sync_step3_from_step2_if_changed(&mut ws);
        ws.step3
            .bgee_items
            .sort_by(|a, b| b.mod_name.cmp(&a.mod_name));
        ws
    }

    fn uncheck_from_step3(ws: &mut WizardState, tab: &str, name: &str) {
        use crate::ui::step3::service_component_uncheck_step3::apply_component_unchecks;
        let request = (format!("{name}/Setup-{name}.tp2"), "0".to_string());
        apply_component_unchecks(ws, tab, &[request]);
    }

    #[test]
    fn step3_uncheck_preserves_order_at_each_position_and_after_reload() {
        use crate::registry::store_workspace::WorkspaceStore;

        let root = TempRoot::named("bio_step3_uncheck_order");
        let store = WorkspaceStore::new_with_path(root.0.join("workspace.json"));
        for (removed, expected) in [
            ("D", ["C", "B", "A"]),
            ("B", ["D", "C", "A"]),
            ("A", ["D", "C", "B"]),
        ] {
            let mut ws = manually_ordered_uncheck_state();
            sync_step3_from_step2_if_changed(&mut ws);
            let prior = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());
            assert_eq!(prior.order_bgee, lettered_order(&["D", "C", "B", "A"]));

            uncheck_from_step3(&mut ws, "BGEE", removed);
            sync_step3_from_step2_if_changed(&mut ws);
            let removed_mod = ws
                .step2
                .bgee_mods
                .iter()
                .find(|m| m.tp_file == format!("{removed}/Setup-{removed}.tp2"))
                .expect("fixture mod");
            assert!(!removed_mod.components[0].checked);
            assert_eq!(removed_mod.components[0].selected_order, None);

            let saved = extract_workspace_state_from_wizard(&ws, &prior);
            assert_eq!(saved.order_bgee, lettered_order(&expected));
            store.save(&saved).expect("save workspace");
            let reloaded = store.load().expect("load workspace");
            let mut reopened = WizardState::default();
            open_workspace(&reloaded, Game::BGEE, &mut reopened);
            scan_and_sync(
                &mut reopened,
                &["A", "B", "C", "D", "E"],
                &reloaded.order_bgee,
            );
            sync_step3_from_step2_if_changed(&mut reopened);
            assert_eq!(
                shape(&reopened.step3.bgee_items),
                shape(&ws.step3.bgee_items)
            );
        }
    }

    #[test]
    fn step3_uncheck_keeps_expanded_and_split_group_metadata() {
        let mut ws = manually_ordered_uncheck_state();
        let mut extra = comp("1", "Extra A component");
        extra.checked = true;
        extra.selected_order = Some(5);
        ws.step2.bgee_mods[0].components.push(extra);
        sync_step3_from_step2_if_changed(&mut ws);

        let items = &mut ws.step3.bgee_items;
        let mut split_parent = items
            .iter()
            .find(|row| row.is_mod_header() && row.mod_name == "A")
            .expect("A header")
            .clone();
        split_parent.block_id.push_str("::split8");
        split_parent.parent_placeholder = true;
        let split = split_parent.block_id.clone();
        let split_child = items
            .iter()
            .position(|row| !row.is_parent && row.mod_name == "A" && row.component_id == "1")
            .expect("second A component");
        items[split_child].block_id.clone_from(&split);
        items.insert(split_child, split_parent);
        ws.step3.bgee_clone_seq = 9;

        let removed = items
            .iter()
            .find(|row| row.is_mod_header() && row.mod_name == "B")
            .expect("B header")
            .block_id
            .clone();
        ws.step3.bgee_collapsed_blocks = vec![split.clone(), removed.clone()];
        ws.step3.bgee_locked_blocks = vec![split.clone(), removed.clone()];
        let expected: Vec<_> = items
            .iter()
            .filter(|row| row.block_id != removed)
            .cloned()
            .collect();

        uncheck_from_step3(&mut ws, "BGEE", "B");
        sync_step3_from_step2_if_changed(&mut ws);
        assert_eq!(ws.step3.bgee_items, expected);
        assert_eq!(ws.step3.bgee_collapsed_blocks, std::slice::from_ref(&split));
        assert_eq!(ws.step3.bgee_locked_blocks, [split]);
        assert_eq!(ws.step3.bgee_clone_seq, 9);

        let saved = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());
        let mut expected_order = lettered_order(&["D", "C", "A", "A"]);
        expected_order[3].id = 1;
        assert_eq!(saved.order_bgee, expected_order);
    }

    #[test]
    fn step3_uncheck_reconciles_a_stale_component_row() {
        let mut ws = manually_ordered_uncheck_state();
        let extra_row = ws.step3.bgee_items[1].clone();
        ws.step3.bgee_items.push(extra_row);

        uncheck_from_step3(&mut ws, "BGEE", "B");
        sync_step3_from_step2_if_changed(&mut ws);
        assert_eq!(
            shape(&ws.step3.bgee_items),
            ["D:", "D0", "C:", "C0", "A:", "A0"]
        );
        assert_eq!(
            ws.step3.bgee_collapsed_blocks,
            step3_sync::collect_parent_block_ids(&ws.step3.bgee_items)
        );
    }

    #[test]
    fn step3_uncheck_keeps_a_partially_unchecked_group_expanded() {
        let mut ws = manually_ordered_uncheck_state();
        let mut extra = comp("1", "Extra A component");
        extra.checked = true;
        extra.selected_order = Some(max_selected_order(&ws.step2.bgee_mods) + 1);
        ws.step2.bgee_mods[0].components.push(extra);
        sync_step3_from_step2_if_changed(&mut ws);

        let group = ws
            .step3
            .bgee_items
            .iter()
            .find(|row| row.is_mod_header() && row.mod_name == "A")
            .expect("A header")
            .block_id
            .clone();
        let components: Vec<_> = ws
            .step3
            .bgee_items
            .iter()
            .filter(|row| row.block_id == group && !row.is_parent)
            .map(|row| row.component_id.as_str())
            .collect();
        assert_eq!(components, ["0", "1"]);
        ws.step3.bgee_collapsed_blocks.retain(|id| id != &group);

        uncheck_from_step3(&mut ws, "BGEE", "A");
        sync_step3_from_step2_if_changed(&mut ws);

        let mut rows = ws
            .step3
            .bgee_items
            .iter()
            .filter(|row| row.block_id == group);
        let header = rows.next().expect("surviving A header");
        assert!(header.is_mod_header());
        assert_eq!(header.mod_name, "A");
        let child = rows.next().expect("surviving A component");
        assert!(!child.is_parent);
        assert_eq!(child.component_id, "1");
        assert!(rows.next().is_none());
        assert!(!ws.step3.bgee_collapsed_blocks.contains(&group));
        assert!(!ws.step2.bgee_mods[0].components[0].checked);
        assert!(ws.step2.bgee_mods[0].components[1].checked);
    }

    #[test]
    fn consecutive_step3_unchecks_keep_order_across_eet_tabs() {
        use crate::app::step3_separators::separator_row;

        let mut ws = manually_ordered_uncheck_state();
        ws.step1.game_install = "EET".to_string();
        ws.step2.bg2ee_mods = lettered_mods(&["X"]);
        apply_plain(&lettered_order(&["X"]), &mut ws.step2.bg2ee_mods);
        recompute_mod_checked(&mut ws.step2.bg2ee_mods);
        sync_step3_from_step2_if_changed(&mut ws);
        ws.step3
            .bgee_items
            .sort_by(|a, b| b.mod_name.cmp(&a.mod_name));
        let separator = "SEPARATOR::1".to_string();
        ws.step3
            .bg2ee_items
            .insert(0, separator_row("Group", separator.clone()));
        ws.step3.bg2ee_collapsed_blocks.push(separator);
        let x_block = ws.step3.bg2ee_items[1].block_id.clone();
        ws.step3.bg2ee_locked_blocks.push(x_block);
        ws.step3.bgee_collapsed_blocks.clear();
        ws.step3.bgee_clone_seq = 9;
        let first_survivors: Vec<_> = ws
            .step3
            .bgee_items
            .iter()
            .filter(|row| matches!(row.mod_name.as_str(), "A" | "C"))
            .cloned()
            .collect();

        uncheck_from_step3(&mut ws, "BGEE", "B");
        ws.step3.active_game_tab = "BG2EE".to_string();
        uncheck_from_step3(&mut ws, "BG2EE", "X");
        ws.step3.active_game_tab = "BGEE".to_string();
        uncheck_from_step3(&mut ws, "BGEE", "D");
        sync_step3_from_step2_if_changed(&mut ws);
        assert_eq!(ws.step3.bg2ee_items, [] as [Step3ItemState; 0]);
        assert_eq!(ws.step3.bg2ee_collapsed_blocks, [] as [String; 0]);
        assert_eq!(ws.step3.bg2ee_locked_blocks, [] as [String; 0]);
        assert_eq!(ws.step3.bgee_items, first_survivors);
        assert_eq!(ws.step3.bgee_collapsed_blocks, [] as [String; 0]);
        assert_eq!(ws.step3.bgee_clone_seq, 9);
        assert_eq!(ws.step3.pending_separators[0].0, GameSlot::Second);
        assert_eq!(shape(&ws.step3.bgee_items), ["C:", "C0", "A:", "A0"]);

        uncheck_from_step3(&mut ws, "BGEE", "A");
        sync_step3_from_step2_if_changed(&mut ws);
        assert_eq!(shape(&ws.step3.bgee_items), ["C:", "C0"]);
    }

    #[test]
    fn a_real_step2_order_change_still_syncs_after_a_step3_uncheck() {
        use crate::ui::step2::tree_selection_rules_step2::set_component_checked_state;

        let mut ws = manually_ordered_uncheck_state();
        uncheck_from_step3(&mut ws, "BGEE", "B");
        apply_plain(&lettered_order(&["D", "A", "C"]), &mut ws.step2.bgee_mods);
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        sync_step3_from_step2_if_changed(&mut ws);
        assert_eq!(
            shape(&ws.step3.bgee_items),
            ["D:", "D0", "A:", "A0", "C:", "C0"]
        );
        assert!(ws.step3.pending_component_uncheck_signature.is_none());

        ws.step2.next_selection_order = max_selected_order(&ws.step2.bgee_mods) + 1;
        for index in [1, 4] {
            let component = &mut ws.step2.bgee_mods[index].components[0];
            component.checked = true;
            set_component_checked_state(component, &mut ws.step2.next_selection_order);
        }
        recompute_mod_checked(&mut ws.step2.bgee_mods);
        sync_step3_from_step2_if_changed(&mut ws);
        let saved = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());
        assert_eq!(saved.order_bgee, lettered_order(&["D", "A", "C", "B", "E"]));
    }

    #[test]
    fn deferred_workspace_sync_discards_a_pending_step3_uncheck() {
        for scanning in [false, true] {
            let mut ws = manually_ordered_uncheck_state();
            uncheck_from_step3(&mut ws, "BGEE", "B");
            assert!(ws.step3.pending_component_uncheck_signature.is_some());
            ws.step2.is_scanning = scanning;
            if !scanning {
                ws.step1.install_mode = Step1State::INSTALL_MODE_EXACT_WEIDU_LOGS.to_string();
            }
            sync_step3_from_step2_if_changed(&mut ws);
            assert!(ws.step3.pending_component_uncheck_signature.is_none());
            assert_eq!(
                shape(&ws.step3.bgee_items),
                ["D:", "D0", "C:", "C0", "A:", "A0"]
            );

            ws.step2.is_scanning = false;
            ws.step1.install_mode = Step1State::INSTALL_MODE_BUILD_FROM_SCANNED_MODS.to_string();
            sync_step3_from_step2_if_changed(&mut ws);
            assert_eq!(
                shape(&ws.step3.bgee_items),
                ["A:", "A0", "C:", "C0", "D:", "D0"]
            );
        }
    }

    #[test]
    fn forced_step3_sync_discards_a_pending_step3_uncheck() {
        let mut ws = manually_ordered_uncheck_state();
        uncheck_from_step3(&mut ws, "BGEE", "B");
        assert!(ws.step3.pending_component_uncheck_signature.is_some());
        crate::app::app_step3_sync_flow::sync_step3_from_step2(&mut ws);
        assert!(ws.step3.pending_component_uncheck_signature.is_none());
        assert_eq!(
            shape(&ws.step3.bgee_items),
            ["A:", "A0", "C:", "C0", "D:", "D0"]
        );
    }

    #[test]
    fn save_then_open_keeps_separators_and_collapse() {
        use crate::app::step3_separators::separator_row;

        let names = ["A", "B", "C", "D"];
        let mut ws = WizardState::default();
        ws.step1.game_install = "BGEE".to_string();
        scan_and_sync(&mut ws, &names, &lettered_order(&names));
        let items = &mut ws.step3.bgee_items;
        let c_header = items
            .iter()
            .position(|item| item.is_parent && item.mod_name == "C")
            .expect("C header");
        items.insert(c_header, separator_row("NPCs", "SEPARATOR::2".to_string()));
        items.insert(0, separator_row("Fixes", "SEPARATOR::1".to_string()));
        ws.step3
            .bgee_collapsed_blocks
            .push("SEPARATOR::1".to_string());
        let original = [
            "[Fixes]", "A:", "A0", "B:", "B0", "[NPCs]", "C:", "C0", "D:", "D0",
        ];
        assert_eq!(shape(&ws.step3.bgee_items), original);

        let saved = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());
        assert_eq!(
            saved.separators_bgee,
            vec![
                separator_ref("Fixes", true, Some("A")),
                separator_ref("NPCs", false, Some("C")),
            ]
        );
        assert!(saved.order_bgee.iter().any(|entry| {
            saved.separators_bgee[1]
                .before
                .as_ref()
                .is_some_and(|before| entry.tp2 == before.tp2 && entry.id == before.id)
        }));
        let json = serde_json::to_string(&saved).expect("serialize");
        let reloaded: ModlistWorkspaceState = serde_json::from_str(&json).expect("deserialize");

        let mut reopened = WizardState::default();
        open_workspace(&reloaded, Game::BGEE, &mut reopened);
        scan_and_sync(&mut reopened, &names, &reloaded.order_bgee);

        let items = &reopened.step3.bgee_items;
        assert_eq!(shape(items), original);
        let collapsed = &reopened.step3.bgee_collapsed_blocks;
        assert!(collapsed.contains(&separator_block_id(items, "Fixes")));
        assert!(!collapsed.contains(&separator_block_id(items, "NPCs")));
        assert_eq!(reopened.step3.pending_separators.len(), 0);
        assert_eq!(
            extract_workspace_state_from_wizard(&reopened, &reloaded).separators_bgee,
            saved.separators_bgee
        );
    }

    #[test]
    fn open_before_scan_keeps_separators_pending() {
        use crate::app::step3_separators::SeparatorRename;

        let names = ["A", "B", "C", "D"];
        let workspace = ModlistWorkspaceState {
            order_bgee: lettered_order(&names),
            separators_bgee: vec![
                separator_ref("Fixes", true, Some("A")),
                separator_ref("NPCs", false, Some("C")),
            ],
            separators_bg2ee: vec![separator_ref("Tail", false, None)],
            ..Default::default()
        };
        let mut ws = WizardState::default();
        ws.step3.separator_rename = Some(SeparatorRename {
            tab: GameSlot::First,
            block_id: "SEPARATOR::9".to_string(),
            text: "Stale".to_string(),
            focus_pending: true,
        });
        open_workspace(&workspace, Game::EET, &mut ws);

        assert_eq!(ws.step3.bgee_items.len(), 0);
        assert_eq!(ws.step3.bg2ee_items.len(), 0);
        assert_eq!(ws.step3.separator_rename, None);
        let pair = |letter: &str| (format!("{letter}/SETUP-{letter}.TP2"), "0".to_string());
        assert_eq!(
            ws.step3.pending_separators,
            vec![
                (
                    GameSlot::First,
                    vec![
                        SeparatorAnchor {
                            name: "Fixes".to_string(),
                            block_id: None,
                            collapsed: true,
                            following: names.iter().map(|letter| pair(letter)).collect(),
                        },
                        SeparatorAnchor {
                            name: "NPCs".to_string(),
                            block_id: None,
                            collapsed: false,
                            following: vec![pair("C"), pair("D")],
                        },
                    ],
                ),
                (
                    GameSlot::Second,
                    vec![SeparatorAnchor {
                        name: "Tail".to_string(),
                        block_id: None,
                        collapsed: false,
                        following: Vec::new(),
                    }],
                ),
            ]
        );

        let saved = extract_workspace_state_from_wizard(&ws, &workspace);
        assert_eq!(saved.order_bgee, workspace.order_bgee);
        assert_eq!(saved.separators_bgee, workspace.separators_bgee);
        assert_eq!(saved.separators_bg2ee, workspace.separators_bg2ee);
    }

    #[test]
    fn separator_before_a_missing_mod_anchors_on_the_next_one() {
        let workspace = ModlistWorkspaceState {
            order_bgee: lettered_order(&["A", "B", "C"]),
            separators_bgee: vec![separator_ref("NPCs", false, Some("B"))],
            ..Default::default()
        };
        let mut ws = WizardState::default();
        open_workspace(&workspace, Game::BGEE, &mut ws);
        scan_and_sync(&mut ws, &["A", "C"], &workspace.order_bgee);

        assert_eq!(
            shape(&ws.step3.bgee_items),
            ["A:", "A0", "[NPCs]", "C:", "C0"]
        );
    }

    #[test]
    fn separator_before_absent_from_order_still_anchors_on_it() {
        use crate::app::step3_separators::separator_row;

        let names = ["A", "B", "C"];
        let mut ws = WizardState::default();
        ws.step1.game_install = "BGEE".to_string();
        scan_and_sync(&mut ws, &names, &lettered_order(&names));
        let b_header = ws
            .step3
            .bgee_items
            .iter()
            .position(|item| item.is_parent && item.mod_name == "B")
            .expect("B header");
        ws.step3
            .bgee_items
            .insert(b_header, separator_row("NPCs", "SEPARATOR::1".to_string()));
        scan_and_sync(&mut ws, &names, &[]);

        let saved = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());
        assert_eq!(saved.order_bgee, Vec::new());
        assert_eq!(saved.separators_bgee.len(), 1);
        let json = serde_json::to_string(&saved).expect("serialize");
        let reloaded: ModlistWorkspaceState = serde_json::from_str(&json).expect("deserialize");

        let mut reopened = WizardState::default();
        open_workspace(&reloaded, Game::BGEE, &mut reopened);
        scan_and_sync(&mut reopened, &names, &lettered_order(&names));

        assert_eq!(
            shape(&reopened.step3.bgee_items),
            ["A:", "A0", "[NPCs]", "B:", "B0", "C:", "C0"]
        );
    }

    #[test]
    fn saved_names_are_cleaned_on_open() {
        let workspace = ModlistWorkspaceState {
            order_bgee: lettered_order(&["A"]),
            separators_bgee: vec![
                separator_ref(" ## Fix@es\nnow ## ", false, Some("A")),
                separator_ref("@@ ## @", false, Some("A")),
                separator_ref(&"N".repeat(80), false, None),
            ],
            ..Default::default()
        };
        let mut ws = WizardState::default();
        open_workspace(&workspace, Game::BGEE, &mut ws);

        let names: Vec<String> = ws
            .step3
            .pending_separators
            .iter()
            .flat_map(|(_, anchors)| anchors.iter().map(|anchor| anchor.name.clone()))
            .collect();
        assert_eq!(
            names,
            [
                "Fixes now".to_string(),
                DEFAULT_SEPARATOR_NAME.to_string(),
                "N".repeat(60),
            ]
        );
    }

    #[test]
    fn collapse_map_skips_separators() {
        let mut ws = WizardState::default();
        ws.step1.game_install = "EET".to_string();
        ws.step3.bgee_collapsed_blocks = vec!["BLOCK_A".to_string(), "SEPARATOR::1".to_string()];
        ws.step3.bg2ee_collapsed_blocks = vec!["SEPARATOR::2".to_string(), "BLOCK_C".to_string()];

        let saved = extract_workspace_state_from_wizard(&ws, &ModlistWorkspaceState::default());

        let mut keys: Vec<&String> = saved.step3_group_collapse.keys().collect();
        keys.sort();
        assert_eq!(keys, ["BG2EE::BLOCK_C", "BGEE::BLOCK_A"]);
    }

    #[test]
    fn open_installation_list_ignores_the_global_folder() {
        let root = TempRoot::new();
        let ws = open_list(
            &root,
            ModsSource::InstallationFolder,
            &root.path_of("global"),
        );
        assert_eq!(ws.step1.mods_folder, root.path_of("scratch"));
    }
}

#[cfg(test)]
mod parser_sharing_tests {
    use super::*;

    #[test]
    fn parser_sharing_extraction_persists_clear_and_loading_replaces_workspace_phrases() {
        let mut wizard = WizardState {
            parser_choice_phrases: vec!["First workspace".to_string()],
            ..Default::default()
        };
        let first = extract_workspace_state_from_wizard(&wizard, &ModlistWorkspaceState::default());
        assert_eq!(
            first.parser_choice_phrases,
            Some(vec!["First workspace".to_string()])
        );
        let second = ModlistWorkspaceState {
            parser_choice_phrases: Some(vec!["Second workspace".to_string()]),
            ..Default::default()
        };
        let entry = ModlistEntry {
            id: "parser-sharing-fixture".to_string(),
            game: Game::BGEE,
            ..Default::default()
        };
        populate_wizard_state_from_workspace(
            &second,
            &entry,
            &SettingsStore::new_default(),
            &mut wizard,
        );
        assert_eq!(wizard.parser_choice_phrases, ["Second workspace"]);
        wizard.parser_choice_phrases.clear();
        wizard.parser_recognition_rules.clear();
        let cleared = extract_workspace_state_from_wizard(&wizard, &first);
        assert_eq!(cleared.parser_choice_phrases, Some(Vec::new()));
        wizard
            .parser_choice_phrases
            .push("Unrelated workspace".to_string());
        populate_wizard_state_from_workspace(
            &cleared,
            &entry,
            &SettingsStore::new_default(),
            &mut wizard,
        );
        assert_eq!(wizard.parser_choice_phrases, [] as [String; 0]);
    }
    #[test]
    fn parser_sharing_real_store_roundtrip_keeps_explicit_clear_over_stale_code() {
        use crate::registry::store_workspace::WorkspaceStore;
        let root = std::env::temp_dir().join(format!(
            "bio_parser_clear_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let store = WorkspaceStore::new_with_path(root.join("workspace.json"));
        let settings = SettingsStore::new_with_path(root.join("settings.json"));
        let code = crate::app::modlist_share::encode_share_payload_text(r#"{"format_version":1,"game_install":"BGEE","install_mode":"start_from_scratch","weidu_logs":{"bgee":""},"parser_choice_phrases":["Stale code"]}"#).expect("retained code");
        let entry = ModlistEntry {
            latest_share_code: Some(code.clone()),
            ..Default::default()
        };
        for retained in [None, Some(code)] {
            let workspace = ModlistWorkspaceState {
                parser_choice_phrases: Some(vec!["Phrase only".to_string()]),
                last_share_code: retained,
                ..Default::default()
            };
            store.save(&workspace).expect("save phrase only");
            let loaded = store.load().expect("load phrase only");
            assert_eq!(
                loaded.parser_choice_phrases,
                workspace.parser_choice_phrases
            );
            let mut wizard = WizardState::default();
            wizard.parser_choice_phrases.clear();
            let cleared = extract_workspace_state_from_wizard(&wizard, &loaded);
            store.save(&cleared).expect("save explicit clear");
            let reopened = store.load().expect("reopen explicit clear");
            assert_eq!(reopened.parser_choice_phrases, Some(Vec::new()));
            populate_wizard_state_from_workspace(&reopened, &entry, &settings, &mut wizard);
            assert_eq!(wizard.parser_choice_phrases, [] as [String; 0]);
        }
        std::fs::remove_dir_all(root).expect("fixture cleanup");
    }
}

#[cfg(test)]
mod parser_rules_workspace_tests {
    use super::*;

    fn map() -> crate::app::mod_installer_parser::ParserRecognitionRules {
        [
            (
                "choice_words".to_string(),
                vec!["auswählen".to_string(), "elige".to_string()],
            ),
            (
                "choice_phrase".to_string(),
                vec!["would you like".to_string()],
            ),
            ("finished".to_string(), vec!["fertig".to_string()]),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn parser_rules_actual_store_reopen_and_workspace_switch_preserve_map_and_explicit_clear() {
        let root =
            std::env::temp_dir().join(format!("bio-parser-rules-workspace-{}", std::process::id()));
        let store = crate::registry::store_workspace::WorkspaceStore::new_with_path(
            root.join("workspace.json"),
        );
        let settings = SettingsStore::new_with_path(root.join("settings.json"));
        let mut wizard = WizardState {
            parser_recognition_rules: map(),
            parser_choice_phrases: vec!["legacy addition".to_string()],
            ..Default::default()
        };
        let workspace =
            extract_workspace_state_from_wizard(&wizard, &ModlistWorkspaceState::default());
        store.save(&workspace).unwrap();
        let reopened = store.load().unwrap();
        let entry = ModlistEntry {
            id: "parser-rules-store".to_string(),
            game: Game::BGEE,
            ..Default::default()
        };
        wizard.parser_recognition_rules.clear();
        wizard.parser_choice_phrases.clear();
        wizard.parser_recognition_rules.clear();
        populate_wizard_state_from_workspace(&reopened, &entry, &settings, &mut wizard);
        assert_eq!(
            wizard.parser_recognition_rules["choice_words"],
            ["auswählen", "elige"]
        );
        assert_eq!(
            wizard.parser_recognition_rules["choice_phrase"],
            ["would you like", "legacy addition"]
        );
        wizard.parser_recognition_rules.clear();
        wizard.parser_choice_phrases.clear();
        wizard.parser_recognition_rules.clear();
        let cleared = extract_workspace_state_from_wizard(&wizard, &reopened);
        assert_eq!(
            cleared.parser_recognition_rules,
            Some(crate::app::mod_installer_parser::ParserRecognitionRules::new())
        );
        store.save(&cleared).unwrap();
        let cleared = store.load().unwrap();
        wizard.parser_recognition_rules = map();
        wizard.parser_choice_phrases = vec!["other list".to_string()];
        populate_wizard_state_from_workspace(&cleared, &entry, &settings, &mut wizard);
        assert!(wizard.parser_recognition_rules.is_empty());
        assert_eq!(wizard.parser_choice_phrases, [] as [String; 0]);
        std::fs::remove_dir_all(root).unwrap();
    }

    struct TempRoot(std::path::PathBuf);

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_root(prefix: &str) -> TempRoot {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        TempRoot(std::env::temp_dir().join(format!(
            "bio-{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )))
    }

    #[test]
    fn parser_rules_invalid_stored_map_is_logged_and_sanitized_not_retained() {
        let root = temp_root("parser-rules-invalid-store");
        let settings = SettingsStore::new_with_path(root.0.join("settings.json"));
        let store = crate::registry::store_workspace::WorkspaceStore::new_with_path(
            root.0.join("workspace.json"),
        );
        let entry = ModlistEntry {
            game: Game::BGEE,
            ..Default::default()
        };
        for (key, value) in [
            ("unknown_field", "opaque"),
            ("choice_words", " "),
            ("finished", "ok"),
        ] {
            let raw = [
                (key.to_string(), vec![value.to_string()]),
                (
                    "in_progress_words".to_string(),
                    vec!["installing".to_string()],
                ),
            ]
            .into_iter()
            .collect();
            let workspace = ModlistWorkspaceState {
                parser_recognition_rules: Some(raw),
                ..Default::default()
            };
            assert!(
                restore_parser_rules(&workspace, &entry, &mut WizardState::default()).is_none(),
                "{key}"
            );
            let mut wizard = WizardState::default();
            let _ =
                populate_wizard_state_from_workspace(&workspace, &entry, &settings, &mut wizard);
            assert!(!wizard.parser_recognition_rules.contains_key(key), "{key}");
            assert_eq!(
                wizard.parser_recognition_rules["in_progress_words"],
                ["installing"]
            );
            let extracted = extract_workspace_state_from_wizard(&wizard, &workspace);
            store.save(&extracted).unwrap();
            let reopened = store.load().unwrap();
            let reopened_rules = reopened.parser_recognition_rules.as_ref().unwrap();
            assert!(!reopened_rules.contains_key(key), "{key}");
            assert!(
                crate::app::mod_installer_parser::validate_recognition_rules(reopened_rules)
                    .is_ok()
            );
            assert!(restore_parser_rules(&reopened, &entry, &mut WizardState::default()).is_none());
        }
    }
}

fn validated_workspace_staging_root(step1: &Step1State, valid: bool) -> Option<std::path::PathBuf> {
    let value = step1.mods_folder.trim();
    (valid && !value.is_empty()).then(|| std::path::PathBuf::from(value))
}

#[cfg(test)]
#[path = "workspace_staging_tests.rs"]
mod staging_tests;
