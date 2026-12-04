// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::app::added_mods;
use crate::app::answer_sets::{AnswerBook, AnswerKey, AnswerSide};
use crate::app::controller::log_apply::{
    LogApplyReport, LogLineOutcome, apply_log_to_mods, log_line_allow_keys, normalize_path_key,
};
use crate::app::game_authority::{self, GameSlot};
use crate::app::mod_downloads::{self, ModDownloadsLoad, SourceTier, SourceTiers};
use crate::app::modlist_share::{queue_separator_anchors, separator_anchors_from_log_text};
use crate::app::state::{
    LogPendingOrigin, Step1State, Step2ComponentState, Step2LogLine, Step2LogLineOutcome,
    Step2LogPendingDownload, Step2LogTarget, Step2LogUnticked, Step2ModState, Step2State,
    WizardState,
};
use crate::app::wlb_inputs::marker_spec;
use crate::mods::component::Component;
use crate::mods::log_file::LogFile;

pub(crate) const IMPORTED_LOG_FILE_NAME: &str = "imported.log";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogShortfall {
    pub missing_mods: usize,
    pub unselectable_components: usize,
}

pub(crate) fn apply_saved_weidu_log_selection(state: &mut WizardState) {
    match state.step1.game_install.as_str() {
        "BG2EE" => {
            let log_path = resolve_bg2_weidu_log_path(&state.step1);
            apply_weidu_log_selection_from_path(state, false, log_path);
        }
        "EET" => {
            let bgee_log_path = resolve_bgee_weidu_log_path(&state.step1);
            apply_weidu_log_selection_from_path(state, true, bgee_log_path);
            let bg2ee_log_path = resolve_bg2_weidu_log_path(&state.step1);
            apply_weidu_log_selection_from_path(state, false, bg2ee_log_path);
        }
        _ => {
            let log_path = resolve_bgee_weidu_log_path(&state.step1);
            apply_weidu_log_selection_from_path(state, true, log_path);
        }
    }
}

pub(crate) fn apply_weidu_log_selection_from_path(
    state: &mut WizardState,
    bgee: bool,
    log_path: Option<PathBuf>,
) {
    let Some(path) = log_path else {
        state.step2.scan_status = "No WeiDU log selected".to_string();
        return;
    };

    let log = match LogFile::from_path(&path) {
        Ok(v) => v,
        Err(err) => {
            state.step2.scan_status = format!("Failed to parse log: {err}");
            return;
        }
    };

    let mut next_order = state.step2.next_selection_order;
    match (state.step1.game_install.as_str(), bgee) {
        ("EET", true) => {
            crate::app::compat_logic::clear_step2_compat_state(&mut state.step2.bgee_mods);
            crate::app::compat_logic::clear_step2_compat_state(&mut state.step2.bg2ee_mods);
        }
        (_, true) => {
            crate::app::compat_logic::clear_step2_compat_state(&mut state.step2.bgee_mods);
        }
        _ => {
            crate::app::compat_logic::clear_step2_compat_state(&mut state.step2.bg2ee_mods);
        }
    }
    let mut logged = BTreeMap::new();
    let matched = apply_log_to_trees(state, bgee, &log, &mut next_order, &mut logged);
    state.step2.next_selection_order = next_order;
    let compat_error = crate::app::compat_logic::apply_step2_compat_rules(
        &state.step1,
        &mut state.step2.bgee_mods,
        &mut state.step2.bg2ee_mods,
    );
    let label = if bgee {
        game_authority::first_slot_tab(&state.step1.game_install)
    } else {
        "BG2EE"
    };
    let slot = if bgee {
        GameSlot::First
    } else {
        GameSlot::Second
    };
    let resolved = resolved_log_pairs(&state.step2, slot, &logged);
    replace_tab_lines(&mut state.step2.log_apply.lines, label, logged);
    state
        .step2
        .log_pending_downloads
        .retain(|pending| pending.game_tab != label);
    state
        .step2
        .log_pending_downloads
        .extend(build_log_pending_downloads(state, &log, label));
    if bgee {
        state.step2.log_apply.review_edit_bgee_applied = true;
    } else {
        state.step2.log_apply.review_edit_bg2ee_applied = true;
    }
    let pending = state.step2.log_pending_downloads.len();
    state.step2.scan_status = compat_error.map_or_else(
        || format!("{label} selected from log: {matched}, pending downloads: {pending}"),
        |err| format!(
            "{label} selected from log: {matched}, pending downloads: {pending} (compat rules load failed: {err})"
        ),
    );
    queue_separators_from_log_file(state, slot, &path, &resolved);
    state.clear_last_step2_sync_signature();
}

fn resolved_log_pairs(
    step2: &Step2State,
    slot: GameSlot,
    logged: &BTreeMap<usize, LoggedLine>,
) -> HashMap<ComponentPair, ComponentPair> {
    let mods = tree_mods(step2, slot);
    let mut resolved = HashMap::new();
    for line in logged.values() {
        let Step2LogLineOutcome::Ticked(targets) = &line.outcome else {
            continue;
        };
        let Some(pair) = targets
            .iter()
            .filter(|target| target.tree == slot)
            .find_map(|target| component_pair(mods, *target))
        else {
            continue;
        };
        resolved
            .entry((line.tp_file.to_ascii_uppercase(), line.component_id.clone()))
            .or_insert(pair);
    }
    resolved
}

fn queue_separators_from_log_file(
    state: &mut WizardState,
    slot: GameSlot,
    path: &Path,
    resolved: &HashMap<ComponentPair, ComponentPair>,
) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let mut anchors = separator_anchors_from_log_text(&text);
    for pair in anchors
        .iter_mut()
        .flat_map(|anchor| anchor.following.iter_mut())
    {
        if let Some(step2_pair) = resolved.get(pair) {
            pair.clone_from(step2_pair);
        }
    }
    queue_separator_anchors(&mut state.step3, slot, anchors);
}

fn apply_log_to_trees(
    state: &mut WizardState,
    bgee: bool,
    log: &LogFile,
    next_order: &mut usize,
    logged: &mut BTreeMap<usize, LoggedLine>,
) -> usize {
    let trees = TreePair {
        game_install: &state.step1.game_install,
        first: &mut state.step2.bgee_mods,
        second: &mut state.step2.bg2ee_mods,
        answers: Some(LogAnswers {
            first_languages: &state.step2.bgee_mod_languages,
            second_languages: &state.step2.bg2ee_mod_languages,
            book: &mut state.step3.answer_book,
            shared: &state.shared_answers,
        }),
    };
    let mode = ApplyMode {
        allow: None,
        reset: true,
    };
    apply_log_to_tree_pair(trees, bgee, log, mode, next_order, logged)
}

struct TreePair<'a> {
    game_install: &'a str,
    first: &'a mut [Step2ModState],
    second: &'a mut [Step2ModState],
    answers: Option<LogAnswers<'a>>,
}

struct LogAnswers<'a> {
    first_languages: &'a BTreeMap<String, String>,
    second_languages: &'a BTreeMap<String, String>,
    book: &'a mut AnswerBook,
    shared: &'a AnswerBook,
}

type MarkersBefore = BTreeMap<(usize, usize), String>;

fn markers_before(mods: &[Step2ModState]) -> MarkersBefore {
    mods.iter()
        .enumerate()
        .flat_map(|(mod_index, mod_state)| {
            mod_state.components.iter().enumerate().filter_map(
                move |(component_index, component)| {
                    marker_spec(&component.raw_line)
                        .filter(|spec| !spec.is_empty())
                        .map(|spec| ((mod_index, component_index), spec.to_string()))
                },
            )
        })
        .collect()
}

impl LogAnswers<'_> {
    fn tag(
        &mut self,
        slot: GameSlot,
        mods: &mut [Step2ModState],
        log: &LogFile,
        report: &LogApplyReport,
        before: &MarkersBefore,
    ) {
        let languages = match slot {
            GameSlot::First => self.first_languages,
            GameSlot::Second => self.second_languages,
        };
        let shared = self.shared;
        let mut side = AnswerSide {
            slot,
            languages,
            book: self.book,
        };
        for result in &report.lines {
            let LogLineOutcome::Ticked(targets) = &result.outcome else {
                continue;
            };
            let log_spec = log
                .components()
                .get(result.line)
                .and_then(|installed| installed.wlb_inputs.as_deref())
                .map(str::trim)
                .filter(|inputs| !inputs.is_empty());
            for &(mod_index, component_index) in targets {
                let Some(component) = mods
                    .get_mut(mod_index)
                    .and_then(|mod_state| mod_state.components.get_mut(component_index))
                else {
                    continue;
                };
                let previous = before
                    .get(&(mod_index, component_index))
                    .map(String::as_str);
                if let Some(key) = AnswerKey::for_line(slot, &component.raw_line)
                    && let Some(sets) = shared.others(&key)
                {
                    let language = languages
                        .get(&crate::app::mod_downloads::normalize_mod_download_tp2(
                            &key.tp2,
                        ))
                        .map_or(
                            crate::app::language_names::UNTAGGED_LANGUAGE,
                            String::as_str,
                        );
                    let sets = previous.map_or_else(
                        || sets.clone(),
                        |previous| sets.merged(language, Some(previous)),
                    );
                    side.intake_component(component, &sets);
                    continue;
                }
                let Some(log_spec) = log_spec else {
                    continue;
                };
                side.intake_log_answers(component, log_spec, previous);
            }
        }
        side.settle(mods);
    }
}

fn apply_and_tag(
    answers: Option<&mut LogAnswers<'_>>,
    slot: GameSlot,
    mods: &mut [Step2ModState],
    log: &LogFile,
    apply_mode: ApplyMode<'_>,
    next_order: &mut usize,
) -> LogApplyReport {
    let before = if answers.is_some() {
        markers_before(mods)
    } else {
        MarkersBefore::new()
    };
    let report = apply_log_to_mods(mods, log, apply_mode.allow, apply_mode.reset, next_order);
    if let Some(answers) = answers {
        answers.tag(slot, mods, log, &report, &before);
    }
    report
}

#[derive(Clone, Copy)]
struct ApplyMode<'a> {
    allow: Option<&'a HashSet<String>>,
    reset: bool,
}

fn apply_log_to_tree_pair(
    trees: TreePair<'_>,
    first_slot: bool,
    log: &LogFile,
    mode: ApplyMode<'_>,
    next_order: &mut usize,
    logged: &mut BTreeMap<usize, LoggedLine>,
) -> usize {
    let TreePair {
        game_install,
        first,
        second,
        mut answers,
    } = trees;
    match (game_install, first_slot) {
        ("EET", true) => {
            let picked_first = apply_and_tag(
                answers.as_mut(),
                GameSlot::First,
                first,
                log,
                mode,
                next_order,
            );
            let eet_core_allow = std::iter::once(normalize_path_key(r"EET\EET.TP2"))
                .filter(|key| mode.allow.is_none_or(|allow| allow.contains(key)))
                .collect::<HashSet<_>>();
            let eet_core_mode = ApplyMode {
                allow: Some(&eet_core_allow),
                reset: false,
            };
            let picked_eet_core = apply_and_tag(
                answers.as_mut(),
                GameSlot::Second,
                second,
                log,
                eet_core_mode,
                next_order,
            );
            merge_log_report(logged, GameSlot::First, picked_first)
                + merge_log_report(logged, GameSlot::Second, picked_eet_core)
        }
        (_, true) => {
            let picked = apply_and_tag(
                answers.as_mut(),
                GameSlot::First,
                first,
                log,
                mode,
                next_order,
            );
            merge_log_report(logged, GameSlot::First, picked)
        }
        _ => {
            let picked = apply_and_tag(
                answers.as_mut(),
                GameSlot::Second,
                second,
                log,
                mode,
                next_order,
            );
            merge_log_report(logged, GameSlot::Second, picked)
        }
    }
}

#[must_use]
pub(crate) fn tab_for_slot(game_install: &str, first_slot: bool) -> &'static str {
    if first_slot {
        game_authority::first_slot_tab(game_install)
    } else {
        game_authority::TAB_BG2EE
    }
}

fn list_log_slots(game_install: &str) -> Vec<(&'static str, bool)> {
    game_authority::tabs_for_install(game_install)
        .iter()
        .map(|tab| (*tab, game_authority::slot_for_tab(tab) == GameSlot::First))
        .collect()
}

#[must_use]
pub(crate) fn imported_log_path(step1: &Step1State, first_slot: bool) -> Option<PathBuf> {
    let folder = match (step1.game_install.as_str(), first_slot) {
        ("EET", true) => &step1.eet_bgee_log_folder,
        ("EET", false) => &step1.eet_bg2ee_log_folder,
        (_, true) => &step1.bgee_log_folder,
        (_, false) => &step1.bg2ee_log_folder,
    };
    let folder = folder.trim();
    (!folder.is_empty()).then(|| PathBuf::from(folder).join(IMPORTED_LOG_FILE_NAME))
}

#[must_use]
pub(crate) fn imported_log_paths(step1: &Step1State) -> Vec<(&'static str, PathBuf)> {
    list_log_slots(&step1.game_install)
        .into_iter()
        .filter_map(|(tab, first_slot)| {
            imported_log_path(step1, first_slot).map(|path| (tab, path))
        })
        .collect()
}

fn read_imported_log(step1: &Step1State, first_slot: bool) -> Option<LogFile> {
    let path = imported_log_path(step1, first_slot)?;
    if !path.is_file() {
        return None;
    }
    LogFile::from_path(&path).ok()
}

#[must_use]
pub(crate) fn tracks_imported_logs(state: &WizardState) -> bool {
    !state.step1.installs_exactly_from_weidu_logs() && !state.modlist_auto_build_active
}

pub(crate) fn refresh_logged_missing(state: &mut WizardState) {
    if !tracks_imported_logs(state) {
        return;
    }
    state
        .step2
        .log_pending_downloads
        .retain(|pending| pending.origin != LogPendingOrigin::WeiduLog);
    for (tab, first_slot) in list_log_slots(&state.step1.game_install) {
        let Some(log) = read_imported_log(&state.step1, first_slot) else {
            continue;
        };
        let pending = build_log_pending_downloads(state, &log, tab);
        state.step2.log_pending_downloads.extend(pending);
    }
}

type ComponentPair = (String, String);

struct LogDryRun {
    first: Vec<Step2ModState>,
    second: Vec<Step2ModState>,
    logged: BTreeMap<usize, LoggedLine>,
}

impl LogDryRun {
    fn of(state: &WizardState, first_slot: bool, log: &LogFile) -> Self {
        let mut first = state.step2.bgee_mods.clone();
        let mut second = state.step2.bg2ee_mods.clone();
        let trees = TreePair {
            game_install: &state.step1.game_install,
            first: &mut first,
            second: &mut second,
            answers: None,
        };
        let mode = ApplyMode {
            allow: None,
            reset: true,
        };
        let mut next_order = 0;
        let mut logged = BTreeMap::new();
        apply_log_to_tree_pair(trees, first_slot, log, mode, &mut next_order, &mut logged);
        Self {
            first,
            second,
            logged,
        }
    }

    fn log_order(&self, tree: GameSlot) -> Vec<ComponentPair> {
        let mods = match tree {
            GameSlot::First => &self.first,
            GameSlot::Second => &self.second,
        };
        let mut seen = HashSet::new();
        ticked_targets(&self.logged)
            .filter(|target| target.tree == tree)
            .filter_map(|target| component_pair(mods, target))
            .filter(|pair| seen.insert(pair.clone()))
            .collect()
    }
}

fn ticked_targets(
    logged: &BTreeMap<usize, LoggedLine>,
) -> impl Iterator<Item = Step2LogTarget> + '_ {
    logged
        .values()
        .flat_map(|line| match &line.outcome {
            Step2LogLineOutcome::Ticked(targets) => targets.as_slice(),
            Step2LogLineOutcome::NoComponent { .. } | Step2LogLineOutcome::NoMod => &[],
        })
        .copied()
}

fn component_pair(mods: &[Step2ModState], target: Step2LogTarget) -> Option<ComponentPair> {
    let mod_state = mods.get(target.mod_index)?;
    let component = mod_state.components.get(target.component_index)?;
    Some((
        mod_state.tp_file.to_ascii_uppercase(),
        component.component_id.clone(),
    ))
}

fn checked_components(mods: &[Step2ModState]) -> HashSet<(usize, usize)> {
    mods.iter()
        .enumerate()
        .flat_map(|(mod_index, mod_state)| {
            mod_state
                .components
                .iter()
                .enumerate()
                .filter(|(_, component)| component.checked)
                .map(move |(component_index, _)| (mod_index, component_index))
        })
        .collect()
}

fn ticked_pairs(mods: &[Step2ModState]) -> HashSet<ComponentPair> {
    mods.iter()
        .flat_map(|mod_state| {
            mod_state
                .components
                .iter()
                .filter(|component| component.checked)
                .map(|component| {
                    (
                        mod_state.tp_file.to_ascii_uppercase(),
                        component.component_id.clone(),
                    )
                })
        })
        .collect()
}

fn drop_unticked_placements(state: &mut WizardState) {
    let ticked_first = ticked_pairs(&state.step2.bgee_mods);
    let ticked_second = ticked_pairs(&state.step2.bg2ee_mods);
    state.step3.pending_log_placements.retain_mut(|placement| {
        let ticked = match placement.tree {
            GameSlot::First => &ticked_first,
            GameSlot::Second => &ticked_second,
        };
        placement.placed.retain(|pair| ticked.contains(pair));
        !placement.placed.is_empty()
    });
}

#[must_use]
pub(crate) fn log_import_shortfall(
    state: &WizardState,
    first_slot: bool,
    log: &LogFile,
) -> LogShortfall {
    let LogDryRun { logged, .. } = LogDryRun::of(state, first_slot, log);
    let unselectable_components = logged
        .values()
        .filter(|line| !matches!(line.outcome, Step2LogLineOutcome::Ticked(_)))
        .count();
    let tab = tab_for_slot(&state.step1.game_install, first_slot);
    LogShortfall {
        missing_mods: build_log_pending_downloads(state, log, tab).len(),
        unselectable_components,
    }
}

#[must_use]
pub(crate) fn logged_ticks_for_run(step2: &Step2State) -> BTreeSet<String> {
    let missing = step2.logged_missing_keys();
    let scope = step2.update_selected_download_scope.as_deref();
    step2
        .update_selected_update_assets
        .iter()
        .map(|asset| mod_downloads::normalize_mod_download_tp2(&asset.tp_file))
        .filter(|key| missing.contains(key) && scope.is_none_or(|scope| scope == key))
        .collect()
}

#[must_use]
pub(crate) fn fetch_set_ticks_logged(step2: &Step2State) -> bool {
    let missing = step2.logged_missing_keys();
    step2
        .update_selected_update_assets
        .iter()
        .any(|asset| missing.contains(&mod_downloads::normalize_mod_download_tp2(&asset.tp_file)))
}

#[must_use]
pub(crate) fn missing_scope_skipped_assets(step2: &Step2State) -> HashSet<usize> {
    let missing = step2.logged_missing_keys();
    step2
        .update_selected_update_assets
        .iter()
        .enumerate()
        .filter(|(_, asset)| {
            !missing.contains(&mod_downloads::normalize_mod_download_tp2(&asset.tp_file))
        })
        .map(|(index, _)| index)
        .collect()
}

fn arrived_allow_keys(log: &LogFile, arrived: &BTreeSet<String>) -> HashSet<String> {
    log.components()
        .iter()
        .filter(|component| {
            arrived.contains(&mod_downloads::normalize_mod_download_tp2(
                &component.tp_file,
            ))
        })
        .flat_map(log_line_allow_keys)
        .collect()
}

pub(crate) fn tick_logged_mods(
    state: &mut WizardState,
    first_slot: bool,
    log: &LogFile,
    allow: &HashSet<String>,
) -> usize {
    match (state.step1.game_install.as_str(), first_slot) {
        ("EET", true) => {
            crate::app::compat_logic::clear_step2_compat_state(&mut state.step2.bgee_mods);
            crate::app::compat_logic::clear_step2_compat_state(&mut state.step2.bg2ee_mods);
        }
        (_, true) => {
            crate::app::compat_logic::clear_step2_compat_state(&mut state.step2.bgee_mods);
        }
        _ => {
            crate::app::compat_logic::clear_step2_compat_state(&mut state.step2.bg2ee_mods);
        }
    }
    let dry_run = LogDryRun::of(state, first_slot, log);
    let checked_first = checked_components(&state.step2.bgee_mods);
    let checked_second = checked_components(&state.step2.bg2ee_mods);
    let mut next_order = state.step2.next_selection_order;
    let mut logged = BTreeMap::new();
    let trees = TreePair {
        game_install: &state.step1.game_install,
        first: &mut state.step2.bgee_mods,
        second: &mut state.step2.bg2ee_mods,
        answers: Some(LogAnswers {
            first_languages: &state.step2.bgee_mod_languages,
            second_languages: &state.step2.bg2ee_mod_languages,
            book: &mut state.step3.answer_book,
            shared: &state.shared_answers,
        }),
    };
    let mode = ApplyMode {
        allow: Some(allow),
        reset: false,
    };
    let matched =
        apply_log_to_tree_pair(trees, first_slot, log, mode, &mut next_order, &mut logged);
    state.step2.next_selection_order = next_order;
    for (tree, checked_before) in [
        (GameSlot::First, &checked_first),
        (GameSlot::Second, &checked_second),
    ] {
        let ticked_tree = tree_mods(&state.step2, tree);
        let placed = ticked_targets(&logged)
            .filter(|target| {
                target.tree == tree
                    && !checked_before.contains(&(target.mod_index, target.component_index))
            })
            .filter_map(|target| component_pair(ticked_tree, target))
            .collect::<BTreeSet<_>>();
        if !placed.is_empty() {
            state
                .step3
                .queue_log_placement(tree, dry_run.log_order(tree), placed);
        }
    }
    let label = tab_for_slot(&state.step1.game_install, first_slot);
    replace_tab_lines(&mut state.step2.log_apply.lines, label, logged);
    matched
}

pub(crate) fn tick_arrived_logged_mods(
    state: &mut WizardState,
    arrived: &BTreeSet<String>,
) -> bool {
    if arrived.is_empty() {
        return false;
    }
    let mut ticked_any_tab = false;
    for (_, first_slot) in list_log_slots(&state.step1.game_install) {
        let Some(log) = read_imported_log(&state.step1, first_slot) else {
            continue;
        };
        let allow = arrived_allow_keys(&log, arrived);
        if allow.is_empty() {
            continue;
        }
        if !ticked_any_tab {
            state.step2.log_apply.lines.clear();
        }
        ticked_any_tab = true;
        tick_logged_mods(state, first_slot, &log, &allow);
    }
    if !ticked_any_tab {
        return false;
    }
    if let Some(err) = crate::app::compat_logic::apply_step2_compat_rules(
        &state.step1,
        &mut state.step2.bgee_mods,
        &mut state.step2.bg2ee_mods,
    ) {
        tracing::warn!(
            target = "orchestrator",
            "compat rules load failed after the logged tick: {err}"
        );
    }
    drop_unticked_placements(state);
    true
}

#[must_use]
pub fn ticked_log_line_count(step2: &Step2State) -> usize {
    step2
        .log_apply
        .lines
        .iter()
        .filter(|line| unticked_reason(step2, line).is_none())
        .count()
}

struct LoggedLine {
    tp_file: String,
    component_id: String,
    outcome: Step2LogLineOutcome,
}

fn outcome_from_report(tree: GameSlot, outcome: LogLineOutcome) -> Step2LogLineOutcome {
    match outcome {
        LogLineOutcome::Ticked(targets) => Step2LogLineOutcome::Ticked(
            targets
                .into_iter()
                .map(|(mod_index, component_index)| Step2LogTarget {
                    tree,
                    mod_index,
                    component_index,
                })
                .collect(),
        ),
        LogLineOutcome::NoComponent(mod_index) => {
            Step2LogLineOutcome::NoComponent { tree, mod_index }
        }
        LogLineOutcome::NoMod => Step2LogLineOutcome::NoMod,
    }
}

fn merge_outcome(current: &mut Step2LogLineOutcome, other: Step2LogLineOutcome) {
    match (current, other) {
        (Step2LogLineOutcome::Ticked(targets), Step2LogLineOutcome::Ticked(more)) => {
            targets.extend(more);
        }
        (Step2LogLineOutcome::Ticked(_), _)
        | (
            Step2LogLineOutcome::NoComponent { .. },
            Step2LogLineOutcome::NoComponent { .. } | Step2LogLineOutcome::NoMod,
        ) => {}
        (current, other) => *current = other,
    }
}

fn merge_log_report(
    logged: &mut BTreeMap<usize, LoggedLine>,
    tree: GameSlot,
    report: LogApplyReport,
) -> usize {
    for result in report.lines {
        let outcome = outcome_from_report(tree, result.outcome);
        match logged.entry(result.line) {
            Entry::Vacant(entry) => {
                entry.insert(LoggedLine {
                    tp_file: result.tp_file,
                    component_id: result.component_id,
                    outcome,
                });
            }
            Entry::Occupied(mut entry) => merge_outcome(&mut entry.get_mut().outcome, outcome),
        }
    }
    report.matched
}

fn replace_tab_lines(
    list: &mut Vec<Step2LogLine>,
    game_tab: &str,
    logged: BTreeMap<usize, LoggedLine>,
) {
    list.retain(|line| line.game_tab != game_tab);
    list.extend(logged.into_values().map(|line| Step2LogLine {
        game_tab: game_tab.to_string(),
        mod_label: tp2_file_name_upper(&line.tp_file),
        component_id: line.component_id,
        outcome: line.outcome,
    }));
    list.sort_by_key(|line| game_authority::slot_for_tab(&line.game_tab) != GameSlot::First);
}

fn tree_mods(step2: &Step2State, tree: GameSlot) -> &[Step2ModState] {
    match tree {
        GameSlot::First => &step2.bgee_mods,
        GameSlot::Second => &step2.bg2ee_mods,
    }
}

fn logged_component(
    step2: &Step2State,
    target: Step2LogTarget,
) -> Option<(&Step2ModState, &Step2ComponentState)> {
    let mod_state = tree_mods(step2, target.tree).get(target.mod_index)?;
    Some((mod_state, mod_state.components.get(target.component_index)?))
}

#[must_use]
pub fn unticked_log_lines(step2: &Step2State) -> Vec<Step2LogUnticked> {
    step2
        .log_apply
        .lines
        .iter()
        .filter_map(|line| {
            let (mod_name, reason) = unticked_reason(step2, line)?;
            Some(Step2LogUnticked {
                game_tab: line.game_tab.clone(),
                mod_name,
                tp_file: line.mod_label.clone(),
                component_id: line.component_id.clone(),
                reason,
            })
        })
        .collect()
}

fn not_on_disk(line: &Step2LogLine) -> (String, String) {
    (line.mod_label.clone(), "mod not on disk".to_string())
}

fn unticked_reason(step2: &Step2State, line: &Step2LogLine) -> Option<(String, String)> {
    match &line.outcome {
        Step2LogLineOutcome::Ticked(targets) => {
            let components = targets
                .iter()
                .filter_map(|target| logged_component(step2, *target))
                .collect::<Vec<_>>();
            if components.iter().any(|(_, component)| component.checked) {
                return None;
            }
            Some(components.first().map_or_else(
                || not_on_disk(line),
                |(mod_state, component)| {
                    (
                        mod_state.name.clone(),
                        component_exclusion_reason(component),
                    )
                },
            ))
        }
        Step2LogLineOutcome::NoComponent { tree, mod_index } => {
            Some(tree_mods(step2, *tree).get(*mod_index).map_or_else(
                || not_on_disk(line),
                |mod_state| {
                    (
                        mod_state.name.clone(),
                        "component not in this version".to_string(),
                    )
                },
            ))
        }
        Step2LogLineOutcome::NoMod => Some(not_on_disk(line)),
    }
}

fn tp2_file_name_upper(tp_file: &str) -> String {
    tp_file
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(tp_file)
        .to_ascii_uppercase()
}

#[must_use]
pub(crate) fn component_exclusion_reason(component: &Step2ComponentState) -> String {
    component
        .disabled_reason
        .as_deref()
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map_or_else(
            || "excluded by compatibility rules".to_string(),
            std::string::ToString::to_string,
        )
}

pub(crate) fn reseed_added_mod_pending_downloads(state: &mut WizardState) {
    let Some(path) = mod_downloads::active_modlist_downloads_path() else {
        return;
    };
    let modlist_text = std::fs::read_to_string(path).unwrap_or_default();
    let added = added_mods::load_added_mods();
    if added.is_empty() {
        return;
    }
    let tiers = mod_downloads::load_source_tiers(&modlist_text);
    let sources = mod_downloads::load_mod_download_sources();
    seed_added_mod_pending_downloads(state, &sources, &tiers, &added);
}

pub(crate) fn seed_added_mod_pending_downloads(
    state: &mut WizardState,
    sources: &ModDownloadsLoad,
    tiers: &SourceTiers,
    added: &BTreeSet<String>,
) {
    let scanned: HashSet<String> = state
        .step2
        .bgee_mods
        .iter()
        .chain(state.step2.bg2ee_mods.iter())
        .map(|mod_state| mod_downloads::normalize_mod_download_tp2(&mod_state.tp_file))
        .filter(|key| !key.is_empty())
        .collect();
    let mut listed: HashSet<String> = state
        .step2
        .log_pending_downloads
        .iter()
        .map(|pending| mod_downloads::normalize_mod_download_tp2(&pending.tp_file))
        .collect();
    let game_tab = state.step2.active_game_tab.clone();
    for source in &sources.sources {
        if !matches!(
            tiers.tier_of(&source.tp2, &source.source_id),
            SourceTier::Modlist | SourceTier::User
        ) {
            continue;
        }
        let tp2 = mod_downloads::normalize_mod_download_tp2(&source.tp2);
        if !added.contains(&tp2) {
            continue;
        }
        let scanned_under_alias = source
            .aliases
            .iter()
            .any(|alias| scanned.contains(&mod_downloads::normalize_mod_download_tp2(alias)));
        if tp2.is_empty() || scanned.contains(&tp2) || scanned_under_alias {
            continue;
        }
        if !listed.insert(tp2.clone()) {
            continue;
        }
        let label = if source.name.trim().is_empty() {
            tp2.clone()
        } else {
            source.name.trim().to_string()
        };
        state
            .step2
            .log_pending_downloads
            .push(Step2LogPendingDownload {
                game_tab: game_tab.clone(),
                tp_file: format!("{tp2}.tp2"),
                label,
                requested_version: None,
                origin: LogPendingOrigin::AddedMod,
            });
    }
}

#[must_use]
pub(crate) fn build_log_pending_downloads(
    state: &WizardState,
    log: &LogFile,
    game_tab: &str,
) -> Vec<Step2LogPendingDownload> {
    let mods = if game_authority::slot_for_tab(game_tab) == GameSlot::First {
        &state.step2.bgee_mods
    } else {
        &state.step2.bg2ee_mods
    };
    let mod_download_sources = crate::app::mod_downloads::load_mod_download_sources();
    let mut installed_tp2 = HashSet::new();
    for mod_state in mods {
        let tp2 = crate::app::mod_downloads::normalize_mod_download_tp2(&mod_state.tp_file);
        if tp2.is_empty() {
            continue;
        }
        installed_tp2.insert(tp2.clone());
        for source in mod_download_sources.find_sources(&tp2) {
            installed_tp2.insert(crate::app::mod_downloads::normalize_mod_download_tp2(
                &source.tp2,
            ));
            for alias in source.aliases {
                installed_tp2.insert(crate::app::mod_downloads::normalize_mod_download_tp2(
                    &alias,
                ));
            }
        }
    }
    let mut pending = Vec::new();
    let mut seen = HashSet::new();
    for component in log.components() {
        push_log_pending_download(&mut pending, &mut seen, &installed_tp2, component, game_tab);
    }
    pending
}

fn push_log_pending_download(
    pending: &mut Vec<Step2LogPendingDownload>,
    seen: &mut HashSet<String>,
    installed_tp2: &HashSet<String>,
    component: &Component,
    game_tab: &str,
) {
    let tp2 = crate::app::mod_downloads::normalize_mod_download_tp2(&component.tp_file);
    if tp2.is_empty() || installed_tp2.contains(&tp2) || !seen.insert(tp2) {
        return;
    }
    let label = if component.name.trim().is_empty() {
        component.tp_file.clone()
    } else {
        component.name.clone()
    };
    let requested_version = requested_version_text(&component.version);
    pending.push(Step2LogPendingDownload {
        game_tab: game_tab.to_string(),
        tp_file: component.tp_file.clone(),
        label,
        requested_version,
        origin: LogPendingOrigin::WeiduLog,
    });
}

fn requested_version_text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || !looks_like_requested_version(trimmed) {
        return None;
    }
    Some(trimmed.to_string())
}

fn looks_like_requested_version(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
        return true;
    }
    if lower.starts_with('v') && lower.chars().nth(1).is_some_and(|ch| ch.is_ascii_digit()) {
        return true;
    }
    if lower.starts_with("version-")
        && lower
            .chars()
            .nth("version-".len())
            .is_some_and(|ch| ch.is_ascii_digit())
    {
        return true;
    }
    for prefix in ["alpha", "beta", "rc", "pre"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let rest = rest.trim_start_matches([' ', '-', '_']);
            if rest.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
                return true;
            }
        }
    }
    if let Some((branch, commit)) = lower.split_once('@') {
        return !branch.is_empty()
            && commit.len() >= 7
            && commit.chars().all(|ch| ch.is_ascii_hexdigit());
    }
    false
}

pub(crate) fn resolve_bgee_weidu_log_path(s: &Step1State) -> Option<PathBuf> {
    if s.have_weidu_logs && !s.bgee_log_file.trim().is_empty() {
        return Some(PathBuf::from(s.bgee_log_file.trim()));
    }
    let folder = if s.game_install == "EET" {
        s.eet_bgee_log_folder.trim()
    } else {
        s.bgee_log_folder.trim()
    };
    if folder.is_empty() {
        None
    } else {
        Some(PathBuf::from(folder).join("weidu.log"))
    }
}

pub(crate) fn resolve_bg2_weidu_log_path(s: &Step1State) -> Option<PathBuf> {
    if s.have_weidu_logs && !s.bg2ee_log_file.trim().is_empty() {
        return Some(PathBuf::from(s.bg2ee_log_file.trim()));
    }
    let folder = if s.game_install == "EET" {
        s.eet_bg2ee_log_folder.trim()
    } else {
        s.bg2ee_log_folder.trim()
    };
    if folder.is_empty() {
        None
    } else {
        Some(PathBuf::from(folder).join("weidu.log"))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("bio_step2_log_test_{}_{id}", std::process::id()));
            std::fs::create_dir_all(&path).expect("create temp root");
            Self { path }
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn step2_log_label_names_the_lists_own_tab() {
        let root = TempRoot::new();
        let log_path = root.path.join("weidu.log");
        std::fs::write(&log_path, "").expect("write empty log");

        let mut state = WizardState {
            step1: Step1State {
                game_install: "IWDEE".to_string(),
                ..Step1State::default()
            },
            ..WizardState::default()
        };
        apply_weidu_log_selection_from_path(&mut state, true, Some(log_path));

        assert!(
            state
                .step2
                .scan_status
                .starts_with("IWDEE selected from log"),
            "unexpected status: {}",
            state.step2.scan_status
        );
    }

    fn github_block(tp2: &str, name: &str) -> String {
        format!(
            "[[mods]]\nname = \"{name}\"\ntp2 = \"{tp2}\"\n\n  [[mods.sources]]\n  id = \"primary\"\n  label = \"Primary\"\n  type = \"github\"\n  url = \"https://github.com/owner/{tp2}\"\n  repo = \"owner/{tp2}\"\n  default = true\n"
        )
    }

    fn scanned_mod(tp_file: &str) -> crate::app::state::Step2ModState {
        crate::app::state::Step2ModState {
            name: tp_file.to_string(),
            tp_file: tp_file.to_string(),
            tp2_path: tp_file.to_string(),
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
            components: Vec::new(),
        }
    }

    fn seed_from_texts(
        state: &mut WizardState,
        default_text: &str,
        user_text: &str,
        modlist_text: &str,
        added: &[&str],
    ) {
        let sources = mod_downloads::load_mod_download_sources_from_texts(
            default_text,
            user_text,
            modlist_text,
        );
        let tiers = mod_downloads::source_tiers_from_texts(default_text, user_text, modlist_text);
        let added: BTreeSet<String> = added.iter().map(ToString::to_string).collect();
        seed_added_mod_pending_downloads(state, &sources, &tiers, &added);
    }

    #[test]
    fn reseed_ignores_modlist_blocks_not_in_the_added_list() {
        let modlist_text = github_block("widget", "Widget");
        let mut state = WizardState::default();
        state.step2.active_game_tab = "BG2EE".to_string();

        seed_from_texts(&mut state, "", "", &modlist_text, &[]);
        assert!(
            state.step2.log_pending_downloads.is_empty(),
            "{:?}",
            state.step2.log_pending_downloads
        );

        seed_from_texts(&mut state, "", "", &modlist_text, &["widget"]);
        assert_eq!(state.step2.log_pending_downloads.len(), 1);
    }

    #[test]
    fn reseed_adds_a_card_for_a_saved_unscanned_mod() {
        let modlist_text = format!(
            "{}\n{}",
            github_block("widget", "Widget"),
            github_block("widget", "Widget").replace("id = \"primary\"", "id = \"fork\"")
        );
        let mut state = WizardState::default();
        state.step2.active_game_tab = "BG2EE".to_string();

        seed_from_texts(&mut state, "", "", &modlist_text, &["widget"]);

        assert_eq!(
            state.step2.log_pending_downloads,
            vec![Step2LogPendingDownload {
                game_tab: "BG2EE".to_string(),
                tp_file: "widget.tp2".to_string(),
                label: "Widget".to_string(),
                requested_version: None,
                origin: LogPendingOrigin::AddedMod,
            }]
        );

        seed_from_texts(&mut state, "", "", &modlist_text, &["widget"]);
        assert_eq!(state.step2.log_pending_downloads.len(), 1);
    }

    #[test]
    fn reseed_skips_scanned_mods() {
        let mut state = WizardState::default();
        state
            .step2
            .bgee_mods
            .push(scanned_mod("widget/setup-widget.tp2"));

        seed_from_texts(
            &mut state,
            "",
            "",
            &github_block("widget", "Widget"),
            &["widget"],
        );

        assert!(
            state.step2.log_pending_downloads.is_empty(),
            "{:?}",
            state.step2.log_pending_downloads
        );
    }

    #[test]
    fn reseed_adds_a_card_for_an_added_mod_saved_to_my_default() {
        let mut state = WizardState::default();
        state.step2.active_game_tab = "BG2EE".to_string();

        seed_from_texts(
            &mut state,
            "",
            &github_block("gadget", "Gadget"),
            "",
            &["gadget"],
        );

        assert_eq!(
            state.step2.log_pending_downloads,
            vec![Step2LogPendingDownload {
                game_tab: "BG2EE".to_string(),
                tp_file: "gadget.tp2".to_string(),
                label: "Gadget".to_string(),
                requested_version: None,
                origin: LogPendingOrigin::AddedMod,
            }]
        );
    }

    struct IsolatedAmbient {
        previous_modlist_dir: Option<PathBuf>,
        root: TempRoot,
    }

    impl IsolatedAmbient {
        fn create() -> Self {
            let root = TempRoot::new();
            let config_dir = root.path.join("config");
            let modlist_dir = root.path.join("modlist");
            std::fs::create_dir_all(&config_dir).expect("create temp config dir");
            std::fs::create_dir_all(&modlist_dir).expect("create temp modlist dir");
            let previous_modlist_dir = mod_downloads::active_modlist_dir();
            crate::platform_defaults::set_config_dir_override(Some(config_dir));
            mod_downloads::set_active_modlist_dir(Some(modlist_dir));
            Self {
                previous_modlist_dir,
                root,
            }
        }
    }

    impl Drop for IsolatedAmbient {
        fn drop(&mut self) {
            mod_downloads::set_active_modlist_dir(self.previous_modlist_dir.take());
            crate::platform_defaults::clear_config_dir_override_if(&self.root.path.join("config"));
        }
    }

    #[test]
    fn reseed_runs_for_a_list_whose_own_sources_file_is_absent() {
        let _lock = mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ambient = IsolatedAmbient::create();
        let user_path = mod_downloads::mod_downloads_user_path();
        assert!(user_path.starts_with(&ambient.root.path), "{user_path:?}");
        std::fs::create_dir_all(user_path.parent().expect("user path parent"))
            .expect("create user sources dir");
        std::fs::write(&user_path, github_block("gadget", "Gadget")).expect("write user sources");
        added_mods::record_added_mod("gadget").expect("record gadget");
        let modlist_sources = mod_downloads::active_modlist_downloads_path().expect("modlist path");
        assert!(!modlist_sources.exists());

        let mut state = WizardState::default();
        state.step2.active_game_tab = "BG2EE".to_string();
        reseed_added_mod_pending_downloads(&mut state);

        assert_eq!(
            state.step2.log_pending_downloads,
            vec![Step2LogPendingDownload {
                game_tab: "BG2EE".to_string(),
                tp_file: "gadget.tp2".to_string(),
                label: "Gadget".to_string(),
                requested_version: None,
                origin: LogPendingOrigin::AddedMod,
            }]
        );
    }

    #[test]
    fn reseed_skips_a_bio_default_block() {
        let default_text = github_block("gizmo", "Gizmo");
        assert_ne!(
            mod_downloads::load_mod_download_sources_from_texts(&default_text, "", "")
                .find_sources("gizmo")
                .len(),
            0
        );
        let mut state = WizardState::default();

        seed_from_texts(&mut state, &default_text, "", "", &["gizmo"]);

        assert!(
            state.step2.log_pending_downloads.is_empty(),
            "{:?}",
            state.step2.log_pending_downloads
        );
    }

    fn scanned_component(component_id: &str) -> Step2ComponentState {
        Step2ComponentState {
            component_id: component_id.to_string(),
            label: format!("Component {component_id}"),
            weidu_group: None,
            collapsible_group: None,
            collapsible_group_is_umbrella: false,
            collapsible_group_combinable: false,
            raw_line: String::new(),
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

    fn scanned_mod_with(name: &str, tp2_path: &str, component_ids: &[&str]) -> Step2ModState {
        let mut mod_state = scanned_mod(tp2_path.rsplit('/').next().unwrap_or(tp2_path));
        mod_state.name = name.to_string();
        mod_state.tp2_path = tp2_path.to_string();
        mod_state.components = component_ids
            .iter()
            .map(|id| scanned_component(id))
            .collect();
        mod_state
    }

    fn unticked(
        game_tab: &str,
        mod_name: &str,
        tp_file: &str,
        component_id: &str,
        reason: &str,
    ) -> Step2LogUnticked {
        Step2LogUnticked {
            game_tab: game_tab.to_string(),
            mod_name: mod_name.to_string(),
            tp_file: tp_file.to_string(),
            component_id: component_id.to_string(),
            reason: reason.to_string(),
        }
    }

    fn apply_log_text(state: &mut WizardState, root: &TempRoot, bgee: bool, text: &str) {
        static LOG_COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = LOG_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = root.path.join(format!("weidu_{n}.log"));
        std::fs::write(&path, text).expect("write log");
        apply_weidu_log_selection_from_path(state, bgee, Some(path));
    }

    fn ambient_lock() -> std::sync::MutexGuard<'static, ()> {
        mod_downloads::AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn install_state(game_install: &str) -> WizardState {
        WizardState {
            step1: Step1State {
                game_install: game_install.to_string(),
                ..Step1State::default()
            },
            ..WizardState::default()
        }
    }

    #[test]
    fn log_import_answers_count_as_english_on_a_polish_install() {
        use crate::app::answer_sets::{AnswerKey, AnswerSets};

        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        for polish in [true, false] {
            let mut state = install_state("BGEE");
            let mut mod_state = scanned_mod_with("X", "X/SETUP-X.TP2", &["1", "2"]);
            mod_state.components[0].raw_line = "~X/SETUP-X.TP2~ #1 #1 // X one".to_string();
            mod_state.components[1].raw_line =
                "~X/SETUP-X.TP2~ #1 #2 // X two // @wlb-inputs: t".to_string();
            state.step2.bgee_mods = vec![mod_state];
            if polish {
                state
                    .step2
                    .bgee_mod_languages
                    .insert("x".to_string(), "polish".to_string());
            }

            apply_log_text(
                &mut state,
                &ambient.root,
                true,
                "~X/SETUP-X.TP2~ #0 #1 // X one // @wlb-inputs: y,1\n",
            );

            let components = &state.step2.bgee_mods[0].components;
            assert!(components[0].checked);
            let key = AnswerKey::new(GameSlot::First, "X/SETUP-X.TP2", 1);
            if polish {
                assert_eq!(components[0].raw_line, "~X/SETUP-X.TP2~ #1 #1 // X one");
                assert_eq!(
                    state.step3.answer_book.others(&key),
                    Some(&AnswerSets::from_legacy(Some("y,1")))
                );
            } else {
                assert!(
                    components[0].raw_line.ends_with("// @wlb-inputs: y,1"),
                    "{}",
                    components[0].raw_line
                );
                assert_eq!(state.step3.answer_book.others(&key), None);
            }
            assert!(components[1].raw_line.ends_with("// @wlb-inputs: t"));
        }
    }

    fn answered_mod(name: &str, tp2_path: &str, id: &str, spec: &str) -> Step2ModState {
        let mut mod_state = scanned_mod_with(name, tp2_path, &[id]);
        mod_state.components[0].raw_line =
            format!("~{tp2_path}~ #1 #{id} // {name} {id} // @wlb-inputs: {spec}");
        mod_state
    }

    #[test]
    fn log_import_on_polish_install_keeps_polish_set_and_adds_english() {
        use crate::app::answer_sets::{AnswerKey, AnswerSets};

        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("BGEE");
        state.step2.bgee_mods = vec![answered_mod("X", "X/SETUP-X.TP2", "1", "t")];
        state
            .step2
            .bgee_mod_languages
            .insert("x".to_string(), "polish".to_string());

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~X/SETUP-X.TP2~ #0 #1 // X one // @wlb-inputs: y\n",
        );

        let component = &state.step2.bgee_mods[0].components[0];
        assert!(component.checked);
        assert_eq!(marker_spec(&component.raw_line), Some("t"));
        assert_eq!(
            state
                .step3
                .answer_book
                .others(&AnswerKey::new(GameSlot::First, "X/SETUP-X.TP2", 1)),
            Some(&AnswerSets::from_legacy(Some("y")))
        );
    }

    #[test]
    fn log_import_on_eet_second_tree_keeps_its_install_language_set() {
        use crate::app::answer_sets::{AnswerKey, AnswerSets};

        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("EET");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1"])];
        state.step2.bg2ee_mods = vec![answered_mod("EET", "EET/EET.TP2", "0", "t")];
        state
            .step2
            .bg2ee_mod_languages
            .insert("eet".to_string(), "polish".to_string());

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~EET/EET.TP2~ #0 #0 // EET core // @wlb-inputs: y\n~X/SETUP-X.TP2~ #0 #1 // X one\n",
        );

        let core = &state.step2.bg2ee_mods[0].components[0];
        assert!(core.checked);
        assert_eq!(marker_spec(&core.raw_line), Some("t"));
        assert_eq!(
            state
                .step3
                .answer_book
                .others(&AnswerKey::new(GameSlot::Second, "EET/EET.TP2", 0)),
            Some(&AnswerSets::from_legacy(Some("y")))
        );
    }

    #[test]
    fn log_import_on_english_install_replaces_english_set() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("BGEE");
        state.step2.bgee_mods = vec![answered_mod("X", "X/SETUP-X.TP2", "1", "y")];

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~X/SETUP-X.TP2~ #0 #1 // X one // @wlb-inputs: z\n",
        );

        let component = &state.step2.bgee_mods[0].components[0];
        assert!(component.checked);
        assert_eq!(marker_spec(&component.raw_line), Some("z"));
        assert!(state.step3.answer_book.is_empty());
    }

    fn answer_sets_of(pairs: &[(&str, &str)]) -> crate::app::answer_sets::AnswerSets {
        let mut sets = crate::app::answer_sets::AnswerSets::default();
        for (language, spec) in pairs {
            sets.set(language, spec);
        }
        sets
    }

    fn x_key() -> AnswerKey {
        AnswerKey::new(GameSlot::First, "X/SETUP-X.TP2", 1)
    }

    fn share_code(log: &str, answers: Option<serde_json::Value>) -> String {
        let mut payload = serde_json::json!({
            "format_version": 1,
            "game_install": "BGEE",
            "install_mode": "start_from_scratch",
            "weidu_logs": { "bgee": log }
        });
        if let Some(answers) = answers {
            payload["answers"] = answers;
        }
        crate::app::modlist_share::encode_share_payload_text(&payload.to_string()).expect("code")
    }

    fn import_and_apply(
        ambient: &IsolatedAmbient,
        code: &str,
        scanned_line: &str,
        polish: bool,
    ) -> WizardState {
        static IMPORT_COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = IMPORT_COUNTER.fetch_add(1, Ordering::Relaxed);
        let folder = ambient.root.path.join(format!("import_{n}"));
        let mut state = install_state("BGEE");
        state.step1.bgee_log_folder = folder.to_string_lossy().to_string();
        crate::app::modlist_share::import_modlist_share_code(&mut state, code).expect("import");
        let mut mod_state = scanned_mod_with("X", "X/SETUP-X.TP2", &["1"]);
        mod_state.components[0].raw_line = scanned_line.to_string();
        state.step2.bgee_mods = vec![mod_state];
        if polish {
            state
                .step2
                .bgee_mod_languages
                .insert("x".to_string(), "polish".to_string());
        }
        apply_weidu_log_selection_from_path(&mut state, true, Some(folder.join("weidu.log")));
        state
    }

    fn polish_section() -> serde_json::Value {
        serde_json::json!({
            "bgee": {
                "languages": { "x": "polish" },
                "components": [
                    { "tp2": "x", "id": 1, "sets": { "english": "y", "polish": "t" } }
                ]
            }
        })
    }

    #[test]
    fn import_section_wins_over_line_marker() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let code = share_code(
            "~X/SETUP-X.TP2~ #1 #1 // X one // @wlb-inputs: z\n",
            Some(polish_section()),
        );

        let state = import_and_apply(&ambient, &code, "~X/SETUP-X.TP2~ #1 #1 // X one", true);

        let component = &state.step2.bgee_mods[0].components[0];
        assert!(component.checked);
        assert_eq!(marker_spec(&component.raw_line), Some("t"));
        assert_eq!(
            state.step3.answer_book.others(&x_key()),
            Some(&answer_sets_of(&[("english", "y")]))
        );
    }

    #[test]
    fn import_without_section_counts_marker_as_english() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let code = share_code("~X/SETUP-X.TP2~ #0 #1 // X one // @wlb-inputs: y\n", None);

        let polish = import_and_apply(&ambient, &code, "~X/SETUP-X.TP2~ #1 #1 // X one", true);
        let component = &polish.step2.bgee_mods[0].components[0];
        assert!(component.checked);
        assert_eq!(marker_spec(&component.raw_line), None);
        assert_eq!(
            polish.step3.answer_book.others(&x_key()),
            Some(&answer_sets_of(&[("english", "y")]))
        );
        assert!(polish.shared_answers.is_empty());

        let english = import_and_apply(&ambient, &code, "~X/SETUP-X.TP2~ #0 #1 // X one", false);
        let component = &english.step2.bgee_mods[0].components[0];
        assert_eq!(marker_spec(&component.raw_line), Some("y"));
        assert!(english.step3.answer_book.is_empty());
    }

    #[test]
    fn answer_typed_during_install_survives_the_reapply() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        for section in [
            answer_sets_of(&[("english", "y")]),
            answer_sets_of(&[("english", "y"), ("polish", "u")]),
        ] {
            let mut state = install_state("BGEE");
            state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1"])];
            state.step2.bgee_mods[0].components[0].raw_line =
                "~X/SETUP-X.TP2~ #1 #1 // X one // @wlb-inputs: t".to_string();
            state
                .step2
                .bgee_mod_languages
                .insert("x".to_string(), "polish".to_string());
            state.shared_answers.set_others(x_key(), section);

            apply_log_text(
                &mut state,
                &ambient.root,
                true,
                "~X/SETUP-X.TP2~ #1 #1 // X one\n",
            );

            let component = &state.step2.bgee_mods[0].components[0];
            assert!(component.checked);
            assert_eq!(marker_spec(&component.raw_line), Some("t"));
            assert_eq!(
                state.step3.answer_book.others(&x_key()),
                Some(&answer_sets_of(&[("english", "y")]))
            );
        }
    }

    #[test]
    fn section_applies_to_a_ticked_line_without_marker() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("BGEE");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1"])];
        state.step2.bgee_mods[0].components[0].raw_line =
            "~X/SETUP-X.TP2~ #1 #1 // X one".to_string();
        state
            .step2
            .bgee_mod_languages
            .insert("x".to_string(), "polish".to_string());
        state.shared_answers.set_others(
            x_key(),
            answer_sets_of(&[("english", "y"), ("polish", "t")]),
        );

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~X/SETUP-X.TP2~ #0 #1 // X one\n",
        );

        let component = &state.step2.bgee_mods[0].components[0];
        assert!(component.checked);
        assert_eq!(marker_spec(&component.raw_line), Some("t"));
        assert_eq!(
            state.step3.answer_book.others(&x_key()),
            Some(&answer_sets_of(&[("english", "y")]))
        );
    }

    #[test]
    fn round_trip_export_import_keeps_every_set() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut sender = install_state("BGEE");
        sender.step3.bgee_items = vec![crate::app::state::Step3ItemState {
            tp_file: "SETUP-X.TP2".to_string(),
            component_id: "1".to_string(),
            mod_name: "X".to_string(),
            component_label: "X one".to_string(),
            raw_line: "~X/SETUP-X.TP2~ #1 #1 // X one // @wlb-inputs: t".to_string(),
            prompt_summary: None,
            prompt_events: Vec::new(),
            selected_order: 1,
            block_id: String::new(),
            is_parent: false,
            parent_placeholder: false,
        }];
        sender
            .step2
            .bgee_mod_languages
            .insert("x".to_string(), "polish".to_string());
        sender
            .step3
            .answer_book
            .set_others(x_key(), answer_sets_of(&[("english", "y")]));

        let code = crate::app::modlist_share::export_modlist_share_code(&sender).expect("export");

        let polish = import_and_apply(&ambient, &code, "~X/SETUP-X.TP2~ #1 #1 // X one", true);
        let component = &polish.step2.bgee_mods[0].components[0];
        assert_eq!(marker_spec(&component.raw_line), Some("t"));
        assert_eq!(
            polish.step3.answer_book.others(&x_key()),
            Some(&answer_sets_of(&[("english", "y")]))
        );

        let english = import_and_apply(&ambient, &code, "~X/SETUP-X.TP2~ #0 #1 // X one", false);
        let component = &english.step2.bgee_mods[0].components[0];
        assert_eq!(marker_spec(&component.raw_line), Some("y"));
        assert_eq!(
            english.step3.answer_book.others(&x_key()),
            Some(&answer_sets_of(&[("polish", "t")]))
        );
    }

    #[test]
    fn eet_bgee_log_does_not_list_the_eet_core_line() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("EET");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1"])];
        state.step2.bg2ee_mods = vec![scanned_mod_with("EET", "EET/EET.TP2", &["0"])];

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~EET/EET.TP2~ #0 #0 // EET core\n~X/SETUP-X.TP2~ #0 #1 // X one\n",
        );

        assert!(state.step2.bg2ee_mods[0].components[0].checked);
        assert_eq!(unticked_log_lines(&state.step2), Vec::new());
    }

    #[test]
    fn eet_a_second_log_unticking_the_core_line_lists_it() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("EET");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1"])];
        state.step2.bg2ee_mods = vec![
            scanned_mod_with("EET", "EET/EET.TP2", &["0"]),
            scanned_mod_with("Z", "Z/SETUP-Z.TP2", &["0"]),
        ];

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~EET/EET.TP2~ #0 #0 // EET core\n~X/SETUP-X.TP2~ #0 #1 // X one\n",
        );
        assert!(state.step2.bg2ee_mods[0].components[0].checked);
        assert_eq!(unticked_log_lines(&state.step2), Vec::new());

        apply_log_text(
            &mut state,
            &ambient.root,
            false,
            "~Z/SETUP-Z.TP2~ #0 #0 // Z zero\n",
        );

        let core = &state.step2.bg2ee_mods[0].components[0];
        assert!(!core.checked);
        assert!(state.step2.bgee_mods[0].components[0].checked);
        assert!(state.step2.bg2ee_mods[1].components[0].checked);
        assert_eq!(
            unticked_log_lines(&state.step2),
            vec![unticked(
                "BGEE",
                "EET",
                "EET.TP2",
                "0",
                &component_exclusion_reason(core)
            )]
        );
    }

    #[test]
    fn judging_reads_the_current_trees() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("BGEE");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1"])];

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~X/SETUP-X.TP2~ #0 #1 // X one\n",
        );
        assert_eq!(unticked_log_lines(&state.step2), Vec::new());

        state.step2.bgee_mods[0].components[0].checked = false;
        assert_eq!(
            unticked_log_lines(&state.step2),
            vec![unticked(
                "BGEE",
                "X",
                "SETUP-X.TP2",
                "1",
                "excluded by compatibility rules"
            )]
        );

        state.step2.bgee_mods[0].components[0].checked = true;
        assert_eq!(unticked_log_lines(&state.step2), Vec::new());
    }

    #[test]
    fn out_of_range_targets_judge_as_mod_not_on_disk() {
        let mut step2 = Step2State::default();
        let line = |outcome| Step2LogLine {
            game_tab: "BGEE".to_string(),
            mod_label: "SETUP-X.TP2".to_string(),
            component_id: "1".to_string(),
            outcome,
        };
        step2.log_apply.lines = vec![
            line(Step2LogLineOutcome::Ticked(vec![Step2LogTarget {
                tree: GameSlot::First,
                mod_index: 3,
                component_index: 0,
            }])),
            line(Step2LogLineOutcome::NoComponent {
                tree: GameSlot::Second,
                mod_index: 3,
            }),
        ];

        assert_eq!(
            unticked_log_lines(&step2),
            vec![
                unticked("BGEE", "SETUP-X.TP2", "SETUP-X.TP2", "1", "mod not on disk"),
                unticked("BGEE", "SETUP-X.TP2", "SETUP-X.TP2", "1", "mod not on disk"),
            ]
        );
    }

    const FIXTURE_RULE_REASON: &str = "Fixture rule: not needed here.";

    #[test]
    fn a_compat_excluded_line_lists_the_rule_reason() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let rules_path = crate::app::compat_rules::compat_rules_user_path();
        std::fs::create_dir_all(rules_path.parent().expect("user folder"))
            .expect("create user folder");
        std::fs::write(
            rules_path,
            format!(
                "[[rules]]\nmod = \"fixturemod\"\ncomponent_id = \"2\"\nkind = \"not_needed\"\nmessage = \"{FIXTURE_RULE_REASON}\"\n"
            ),
        )
        .expect("write user compat rules");
        let mut state = install_state("BGEE");
        state.step2.bgee_mods = vec![scanned_mod_with(
            "Fixture Mod",
            "FIXTUREMOD/SETUP-FIXTUREMOD.TP2",
            &["2"],
        )];

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~FIXTUREMOD/SETUP-FIXTUREMOD.TP2~ #0 #2 // Fixture two\n",
        );

        let component = &state.step2.bgee_mods[0].components[0];
        assert!(!component.checked);
        assert_eq!(
            component.disabled_reason.as_deref().map(str::trim),
            Some(FIXTURE_RULE_REASON)
        );
        assert_eq!(
            unticked_log_lines(&state.step2),
            vec![unticked(
                "BGEE",
                "Fixture Mod",
                "SETUP-FIXTUREMOD.TP2",
                "2",
                FIXTURE_RULE_REASON
            )]
        );
    }

    #[test]
    fn reapplying_a_tab_replaces_its_unticked_lines() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("EET");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1"])];

        apply_log_text(
            &mut state,
            &ambient.root,
            false,
            "~W/SETUP-W.TP2~ #0 #3 // W\n",
        );
        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~Y/SETUP-Y.TP2~ #0 #0 // Y\n",
        );
        assert_eq!(
            unticked_log_lines(&state.step2),
            vec![
                unticked("BGEE", "SETUP-Y.TP2", "SETUP-Y.TP2", "0", "mod not on disk"),
                unticked(
                    "BG2EE",
                    "SETUP-W.TP2",
                    "SETUP-W.TP2",
                    "3",
                    "mod not on disk"
                ),
            ]
        );

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~X/SETUP-X.TP2~ #0 #1 // X one\n~X/SETUP-X.TP2~ #0 #7 // X seven\n~z/setup-z.tp2~ #0 #4 // Z\n",
        );
        assert_eq!(
            unticked_log_lines(&state.step2),
            vec![
                unticked(
                    "BGEE",
                    "X",
                    "SETUP-X.TP2",
                    "7",
                    "component not in this version"
                ),
                unticked("BGEE", "SETUP-Z.TP2", "SETUP-Z.TP2", "4", "mod not on disk"),
                unticked(
                    "BG2EE",
                    "SETUP-W.TP2",
                    "SETUP-W.TP2",
                    "3",
                    "mod not on disk"
                ),
            ]
        );
    }

    #[test]
    fn every_line_ticked_lists_nothing() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("BGEE");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1", "2"])];

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~X/SETUP-X.TP2~ #0 #1 // X one\n~X/SETUP-X.TP2~ #0 #2 // X two\n",
        );

        assert_eq!(unticked_log_lines(&state.step2), Vec::new());
        assert!(
            state.step2.bgee_mods[0]
                .components
                .iter()
                .all(|component| component.checked)
        );
    }

    fn added_entry(tp_file: &str) -> Step2LogPendingDownload {
        Step2LogPendingDownload {
            game_tab: "BGEE".to_string(),
            tp_file: tp_file.to_string(),
            label: tp_file.to_string(),
            requested_version: None,
            origin: LogPendingOrigin::AddedMod,
        }
    }

    fn state_with_imported_log(root: &TempRoot, text: &str) -> WizardState {
        let mut state = install_state("BGEE");
        let slot = root.path.join("slot_bgee");
        std::fs::create_dir_all(&slot).expect("slot folder");
        std::fs::write(slot.join(IMPORTED_LOG_FILE_NAME), text).expect("imported log");
        state.step1.bgee_log_folder = slot.to_string_lossy().to_string();
        state
    }

    #[test]
    fn missing_is_rebuilt_from_imported_logs_on_settle() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = state_with_imported_log(
            &ambient.root,
            "~X/SETUP-X.TP2~ #0 #1 // X one\n~Y/SETUP-Y.TP2~ #0 #0 // Y zero\n",
        );
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1"])];
        state.step2.log_pending_downloads = vec![added_entry("gadget.tp2")];

        refresh_logged_missing(&mut state);
        let rebuilt = state.step2.log_pending_downloads.clone();
        assert_eq!(
            state.step2.logged_missing_keys(),
            BTreeSet::from(["y".to_string()])
        );
        assert!(rebuilt.iter().any(
            |entry| entry.tp_file == "gadget.tp2" && entry.origin == LogPendingOrigin::AddedMod
        ));

        state
            .step2
            .log_pending_downloads
            .retain(|entry| entry.origin == LogPendingOrigin::AddedMod);
        refresh_logged_missing(&mut state);
        assert_eq!(state.step2.log_pending_downloads, rebuilt);
        refresh_logged_missing(&mut state);
        assert_eq!(state.step2.log_pending_downloads, rebuilt);

        state
            .step2
            .bgee_mods
            .push(scanned_mod_with("Y", "Y/SETUP-Y.TP2", &["0"]));
        refresh_logged_missing(&mut state);
        assert_eq!(state.step2.logged_missing_count(), 0);
    }

    #[test]
    fn an_exact_log_list_keeps_its_saved_log_pending_entries() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = state_with_imported_log(&ambient.root, "~Y/SETUP-Y.TP2~ #0 #0 // Y\n");
        state.step1.install_mode = Step1State::INSTALL_MODE_EXACT_WEIDU_LOGS.to_string();
        state.step1.sync_install_mode_flags();
        assert!(state.step1.installs_exactly_from_weidu_logs());
        let saved_flow_entry = Step2LogPendingDownload {
            origin: LogPendingOrigin::WeiduLog,
            ..added_entry("SETUP-W.TP2")
        };
        state.step2.log_pending_downloads = vec![saved_flow_entry.clone()];

        refresh_logged_missing(&mut state);

        assert_eq!(state.step2.log_pending_downloads, vec![saved_flow_entry]);
    }

    fn asset(tp_file: &str) -> crate::app::state::Step2UpdateAsset {
        crate::app::state::Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: tp_file.to_string(),
            label: tp_file.to_string(),
            source_id: "primary".to_string(),
            tag: "v1".to_string(),
            asset_name: format!("{tp_file}.zip"),
            asset_url: format!("https://example.test/{tp_file}.zip"),
            installed_source_ref: None,
        }
    }

    #[test]
    fn the_missing_scope_fetch_skips_assets_of_other_mods() {
        let mut step2 = Step2State {
            log_pending_downloads: vec![
                Step2LogPendingDownload {
                    origin: LogPendingOrigin::WeiduLog,
                    ..added_entry("SETUP-Y.TP2")
                },
                added_entry("gadget.tp2"),
            ],
            update_selected_update_assets: vec![
                asset("SETUP-X.TP2"),
                asset("SETUP-Y.TP2"),
                asset("gadget.tp2"),
                asset("Y/setup-y.tp2"),
            ],
            ..Step2State::default()
        };

        let skipped = missing_scope_skipped_assets(&step2);
        let fetched = (0..step2.update_selected_update_assets.len())
            .filter(|index| !skipped.contains(index))
            .map(|index| {
                mod_downloads::normalize_mod_download_tp2(
                    &step2.update_selected_update_assets[index].tp_file,
                )
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(fetched, BTreeSet::from(["y".to_string()]));

        step2.update_selected_download_scope = None;
        assert_eq!(
            logged_ticks_for_run(&step2),
            BTreeSet::from(["y".to_string()])
        );
    }

    #[test]
    fn green_count_reads_logged_lines_ticked_after_rules() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let rules_path = crate::app::compat_rules::compat_rules_user_path();
        std::fs::create_dir_all(rules_path.parent().expect("user folder"))
            .expect("create user folder");
        std::fs::write(
            rules_path,
            format!(
                "[[rules]]\nmod = \"fixturemod\"\ncomponent_id = \"2\"\nkind = \"not_needed\"\nmessage = \"{FIXTURE_RULE_REASON}\"\n"
            ),
        )
        .expect("write user compat rules");
        let mut state = install_state("EET");
        state.step2.bgee_mods = vec![scanned_mod_with(
            "Fixture Mod",
            "FIXTUREMOD/SETUP-FIXTUREMOD.TP2",
            &["1", "2"],
        )];
        state.step2.bg2ee_mods = vec![scanned_mod_with("Z", "Z/SETUP-Z.TP2", &["0"])];
        state.step2.bg2ee_mods[0].components[0].checked = true;

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "~FIXTUREMOD/SETUP-FIXTUREMOD.TP2~ #0 #1 // Fixture one\n~FIXTUREMOD/SETUP-FIXTUREMOD.TP2~ #0 #2 // Fixture two\n",
        );

        assert!(state.step2.bg2ee_mods[0].components[0].checked);
        assert!(!state.step2.bgee_mods[0].components[1].checked);
        assert_eq!(ticked_log_line_count(&state.step2), 1);
    }

    #[test]
    fn the_logged_tick_leaves_other_mods_and_other_lines_alone() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = state_with_imported_log(
            &ambient.root,
            "~X/SETUP-X.TP2~ #0 #1 // X one\n~X/SETUP-X.TP2~ #0 #2 // X two\n~Y/SETUP-Y.TP2~ #0 #0 // Y zero\n",
        );
        state.step2.bgee_mods = vec![
            scanned_mod_with("X", "X/SETUP-X.TP2", &["1", "2"]),
            scanned_mod_with("Y", "Y/SETUP-Y.TP2", &["0"]),
        ];
        state.step2.bgee_mods[0].components[0].checked = true;
        state.step2.bgee_mods[0].components[0].selected_order = Some(4);
        state.step2.next_selection_order = 5;

        assert!(tick_arrived_logged_mods(
            &mut state,
            &BTreeSet::from(["y".to_string()])
        ));

        let x = &state.step2.bgee_mods[0];
        assert_eq!(x.components[0].selected_order, Some(4));
        assert!(!x.components[1].checked);
        let y = &state.step2.bgee_mods[1].components[0];
        assert!(y.checked);
        assert_eq!(y.selected_order, Some(5));
        assert_eq!(ticked_log_line_count(&state.step2), 1);
        assert_eq!(unticked_log_lines(&state.step2), Vec::new());

        assert!(!tick_arrived_logged_mods(&mut state, &BTreeSet::new()));
        assert!(!tick_arrived_logged_mods(
            &mut state,
            &BTreeSet::from(["absent".to_string()])
        ));
    }

    #[test]
    fn an_eet_first_log_tick_reaches_the_eet_core_only_when_it_arrived() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let slot = ambient.root.path.join("slot_eet_bgee");
        std::fs::create_dir_all(&slot).expect("slot folder");
        std::fs::write(
            slot.join(IMPORTED_LOG_FILE_NAME),
            "~EET/EET.TP2~ #0 #0 // EET core\n~Y/SETUP-Y.TP2~ #0 #0 // Y zero\n",
        )
        .expect("imported log");
        let mut state = install_state("EET");
        state.step1.eet_bgee_log_folder = slot.to_string_lossy().to_string();
        state.step2.bgee_mods = vec![scanned_mod_with("Y", "Y/SETUP-Y.TP2", &["0"])];
        state.step2.bg2ee_mods = vec![scanned_mod_with("EET", "EET/EET.TP2", &["0"])];

        assert!(tick_arrived_logged_mods(
            &mut state,
            &BTreeSet::from(["y".to_string()])
        ));
        assert!(state.step2.bgee_mods[0].components[0].checked);
        assert!(!state.step2.bg2ee_mods[0].components[0].checked);

        assert!(tick_arrived_logged_mods(
            &mut state,
            &BTreeSet::from(["eet".to_string()])
        ));
        assert!(state.step2.bg2ee_mods[0].components[0].checked);
    }

    #[test]
    fn a_placement_whose_components_ended_unticked_is_dropped() {
        let mut state = install_state("BGEE");
        state.step2.bgee_mods = vec![scanned_mod_with("Y", "Y/SETUP-Y.TP2", &["0", "1"])];
        state.step2.bgee_mods[0].components[1].checked = true;
        let y = |component_id: &str| ("SETUP-Y.TP2".to_string(), component_id.to_string());
        state.step3.queue_log_placement(
            GameSlot::First,
            vec![y("0"), y("1")],
            BTreeSet::from([y("0"), y("1")]),
        );
        state
            .step3
            .queue_log_placement(GameSlot::First, vec![y("0")], BTreeSet::from([y("0")]));

        drop_unticked_placements(&mut state);

        assert_eq!(state.step3.pending_log_placements.len(), 1);
        assert_eq!(
            state.step3.pending_log_placements[0].placed,
            BTreeSet::from([y("1")])
        );
    }

    #[test]
    fn keeps_version_like_labels() {
        assert_eq!(requested_version_text("v29").as_deref(), Some("v29"));
        assert_eq!(requested_version_text("1.57").as_deref(), Some("1.57"));
        assert_eq!(
            requested_version_text("Alpha 3").as_deref(),
            Some("Alpha 3")
        );
        assert_eq!(
            requested_version_text("master@149ac53b1470").as_deref(),
            Some("master@149ac53b1470")
        );
    }

    #[test]
    fn drops_component_text_labels() {
        assert_eq!(requested_version_text("BG1 Prologue Expansion"), None);
        assert_eq!(requested_version_text("Main Component"), None);
        assert_eq!(
            requested_version_text("Book 1 - Quiet Before the Storm"),
            None
        );
        assert_eq!(requested_version_text("EE and SoD"), None);
    }

    fn log_anchor(
        name: &str,
        following: &[(&str, &str)],
    ) -> crate::app::step3_separators::SeparatorAnchor {
        crate::app::step3_separators::SeparatorAnchor {
            name: name.to_string(),
            block_id: None,
            collapsed: false,
            following: following
                .iter()
                .map(|(tp2, id)| ((*tp2).to_string(), (*id).to_string()))
                .collect(),
        }
    }

    #[test]
    fn weidu_log_import_queues_separators() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("EET");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1", "2"])];
        state.step2.bg2ee_mods = vec![scanned_mod_with("Y", "Y/SETUP-Y.TP2", &["0"])];

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "// Log of Currently Installed WeiDU Mods\n// ###### Fixes ######\n~X/SETUP-X.TP2~ #0 #1 // X one\n// ###### NPCs ######\n~X/SETUP-X.TP2~ #0 #2 // X two\n",
        );
        apply_log_text(
            &mut state,
            &ambient.root,
            false,
            "// ###### Tweaks ######\n~Y/SETUP-Y.TP2~ #0 #0 // Y zero\n",
        );

        assert_eq!(state.step3.pending_separators.len(), 2);
        assert_eq!(
            pending_for(&state, GameSlot::First),
            Some(vec![
                log_anchor("Fixes", &[("SETUP-X.TP2", "1"), ("SETUP-X.TP2", "2")]),
                log_anchor("NPCs", &[("SETUP-X.TP2", "2")]),
            ])
        );
        assert_eq!(
            pending_for(&state, GameSlot::Second),
            Some(vec![log_anchor("Tweaks", &[("SETUP-Y.TP2", "0")])])
        );

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "// ###### Quests ######\n~X/SETUP-X.TP2~ #0 #2 // X two\n",
        );
        apply_log_text(
            &mut state,
            &ambient.root,
            false,
            "~Y/SETUP-Y.TP2~ #0 #0 // Y zero\n",
        );

        assert_eq!(state.step3.pending_separators.len(), 2);
        assert_eq!(
            pending_for(&state, GameSlot::First),
            Some(vec![log_anchor("Quests", &[("SETUP-X.TP2", "2")])])
        );
        assert_eq!(
            pending_for(&state, GameSlot::Second),
            Some(vec![log_anchor("Tweaks", &[("SETUP-Y.TP2", "0")])])
        );
        assert!(state.step2.bgee_mods[0].components[1].checked);
    }

    fn pending_for(
        state: &WizardState,
        slot: GameSlot,
    ) -> Option<Vec<crate::app::step3_separators::SeparatorAnchor>> {
        state
            .step3
            .pending_separators
            .iter()
            .find(|(pending_slot, _)| *pending_slot == slot)
            .map(|(_, anchors)| anchors.clone())
    }

    #[test]
    fn log_separator_anchors_follow_alias_matches() {
        let _lock = ambient_lock();
        let ambient = IsolatedAmbient::create();
        let mut state = install_state("BGEE");
        state.step2.bgee_mods = vec![scanned_mod_with("X", "X/SETUP-X.TP2", &["1", "2"])];

        apply_log_text(
            &mut state,
            &ambient.root,
            true,
            "// ###### Fixes ######\n~X/X.TP2~ #0 #2 // X two\n",
        );

        assert!(state.step2.bgee_mods[0].components[1].checked);
        assert_eq!(
            pending_for(&state, GameSlot::First),
            Some(vec![log_anchor("Fixes", &[("SETUP-X.TP2", "2")])])
        );

        let mut items = vec![
            crate::app::state::Step3ItemState {
                tp_file: "SETUP-W.TP2".to_string(),
                component_id: "0".to_string(),
                mod_name: "W".to_string(),
                component_label: "W zero".to_string(),
                raw_line: String::new(),
                prompt_summary: None,
                prompt_events: Vec::new(),
                selected_order: 0,
                block_id: "W::segment1".to_string(),
                is_parent: false,
                parent_placeholder: false,
            },
            crate::app::state::Step3ItemState {
                tp_file: "SETUP-X.TP2".to_string(),
                component_id: "2".to_string(),
                mod_name: "X".to_string(),
                component_label: "X two".to_string(),
                raw_line: String::new(),
                prompt_summary: None,
                prompt_events: Vec::new(),
                selected_order: 1,
                block_id: "X::segment1".to_string(),
                is_parent: false,
                parent_placeholder: false,
            },
        ];
        crate::app::step3_separators::insert_separators(
            &mut items,
            &pending_for(&state, GameSlot::First).expect("queued"),
        );
        assert!(items[1].is_separator());
        assert_eq!(items[1].mod_name, "Fixes");
        assert_eq!(items[2].tp_file, "SETUP-X.TP2");
    }
}
