// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use crate::app::game_authority::GameSlot;
use crate::app::step5::answer_capture::{CaptureComponentKey, CaptureSession};
use crate::app::step5::scripted_inputs::InstallModPlan;
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::process::{Child, ChildStdin};
use std::sync::mpsc::Receiver;

use anyhow::Result;

mod analyze;
mod analyze_error_block;
mod api;
mod backend;
mod input;
mod output;
mod process;
mod scripted_inputs;
mod success_prefix;

pub use analyze::PromptInfo;
use success_prefix::BatchComponent;

#[derive(Default)]
struct PromptCapture {
    active: bool,
    lines: usize,
    after_send: bool,
}

#[derive(Default)]
struct WarningCapture {
    active: bool,
    lines: usize,
}

#[derive(Default)]
struct EventFlags {
    has_new_data: bool,
    saw_exit_event: bool,
}

pub struct EmbeddedTerminal {
    pub(super) child: Option<Child>,
    pub(super) stdin: Option<ChildStdin>,
    output_rx: Option<Receiver<backend::OutputEvent>>,
    pub(super) output_buffer: String,
    important_buffer: String,
    installed_buffer: String,
    important_scan_tail: String,
    prompt_capture: PromptCapture,
    warning_capture: WarningCapture,
    pub(super) max_buffer_chars: usize,
    output_revision: u64,
    important_revision: u64,
    installed_revision: u64,
    boundary_event_count: u64,
    boundary_scan_tail: String,
    child_env: Vec<(String, String)>,
    capture_session: Option<CaptureSession>,
    typed_scripted_inputs: Vec<(CaptureComponentKey, VecDeque<String>)>,
    exit_pending: Option<i32>,
    scripted_inputs_by_component: HashMap<String, VecDeque<String>>,
    current_component_key: Option<String>,
    current_component_tp2: Option<String>,
    current_component_slot: Option<GameSlot>,
    install_mod_plan: InstallModPlan,
    current_component_id: Option<String>,
    current_component_name: Option<String>,
    current_batch: Vec<BatchComponent>,
    pending_display_patches: Vec<(String, String)>,
    scripted_inputs_loaded_count: usize,
    raw_log_path: Option<std::path::PathBuf>,
    raw_log_file: Option<File>,
    bio_debug_log_path: Option<std::path::PathBuf>,
    bio_debug_log_file: Option<File>,
    events: EventFlags,
    last_exit_code: Option<i32>,
    last_runtime_error: Option<String>,
}

impl EmbeddedTerminal {
    pub fn new() -> Result<Self> {
        Ok(Self {
            child: None,
            stdin: None,
            output_rx: None,
            output_buffer: String::new(),
            important_buffer: String::new(),
            installed_buffer: String::new(),
            important_scan_tail: String::new(),
            prompt_capture: PromptCapture::default(),
            warning_capture: WarningCapture::default(),
            max_buffer_chars: 250_000,
            output_revision: 0,
            important_revision: 0,
            installed_revision: 0,
            boundary_event_count: 0,
            boundary_scan_tail: String::new(),
            child_env: Vec::new(),
            capture_session: None,
            typed_scripted_inputs: Vec::new(),
            exit_pending: None,
            scripted_inputs_by_component: HashMap::new(),
            current_component_key: None,
            current_component_tp2: None,
            current_component_slot: None,
            install_mod_plan: InstallModPlan::new(),
            current_component_id: None,
            current_component_name: None,
            current_batch: Vec::new(),
            pending_display_patches: Vec::new(),
            scripted_inputs_loaded_count: 0,
            raw_log_path: None,
            raw_log_file: None,
            bio_debug_log_path: None,
            bio_debug_log_file: None,
            events: EventFlags::default(),
            last_exit_code: None,
            last_runtime_error: None,
        })
    }
}

#[cfg(test)]
mod answer_capture_tests;
