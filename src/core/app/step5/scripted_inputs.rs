// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use super::answer_capture::{CaptureComponentKey, ReplayEntry, ReplayPlan};
use crate::app::game_authority::GameSlot;
use crate::app::wlb_inputs::{decode_answers, marker_spec, parse_identity};
use crate::install::step5_command_config::InstallCommandConfig;
use crate::install::step5_command_log_paths::{resolve_bg2_log_file, resolve_bgee_log_file};
use std::collections::BTreeMap;
use std::fs;

pub(crate) type InstallModPlan = BTreeMap<GameSlot, BTreeMap<String, usize>>;

pub(crate) struct InstallAttemptInputs {
    pub(crate) mod_plan: InstallModPlan,
    pub(crate) replay: Result<ReplayPlan, String>,
}

pub(crate) fn load_attempt_inputs(config: &InstallCommandConfig) -> InstallAttemptInputs {
    let paths = match config.game_install.as_str() {
        "EET" => vec![
            (GameSlot::First, resolve_bgee_log_file(config)),
            (GameSlot::Second, resolve_bg2_log_file(config)),
        ],
        "BG2EE" => vec![(GameSlot::Second, resolve_bg2_log_file(config))],
        _ => vec![(GameSlot::First, resolve_bgee_log_file(config))],
    };
    let logs = paths
        .into_iter()
        .filter_map(|(slot, path)| fs::read_to_string(path).ok().map(|text| (slot, text)))
        .collect::<Vec<_>>();
    InstallAttemptInputs {
        mod_plan: ordered_mods_from_logs(&logs),
        replay: load_from_logs(
            &logs,
            super::prompt_memory::list_component_sequences()
                .into_iter()
                .collect(),
        ),
    }
}

pub(crate) fn ordered_mods_from_logs(logs: &[(GameSlot, String)]) -> InstallModPlan {
    let mut plan = InstallModPlan::new();
    for (slot, raw) in logs {
        let mods = plan.entry(*slot).or_default();
        for identity in raw.lines().filter_map(parse_identity) {
            if !identity.normalized_tp2.is_empty() {
                let next_index = mods.len() + 1;
                mods.entry(identity.normalized_tp2).or_insert(next_index);
            }
        }
    }
    plan
}

pub(crate) fn load_from_logs(
    logs: &[(GameSlot, String)],
    legacy_fallback: Vec<(String, Vec<String>)>,
) -> Result<ReplayPlan, String> {
    let mut plan = ReplayPlan::default();
    for (slot, raw) in logs {
        for line in raw.lines() {
            let Some(spec) = marker_spec(line) else {
                continue;
            };
            let identity = parse_identity(line)
                .ok_or_else(|| "Invalid @wlb-inputs component identity".to_string())?;
            let component = CaptureComponentKey {
                slot: *slot,
                identity,
            };
            if plan
                .entries
                .iter()
                .any(|entry| entry.component == component)
            {
                return Err("Duplicate @wlb-inputs component identity".to_string());
            }
            plan.entries.push(ReplayEntry {
                component,
                answers: decode_answers(spec)?,
            });
        }
    }
    plan.legacy_fallback = legacy_fallback
        .into_iter()
        .filter(|(key, _)| {
            !plan.entries.iter().any(|entry| {
                key.rsplit_once('#').is_some_and(|(tp2, id)| {
                    crate::app::mod_downloads::normalize_mod_download_tp2(tp2)
                        == entry.component.identity.normalized_tp2
                        && id.parse::<i64>().ok() == Some(entry.component.identity.component_id)
                })
            })
        })
        .collect();
    Ok(plan)
}
