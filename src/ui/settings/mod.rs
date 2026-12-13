// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

pub(crate) mod gitlab_auth_popup;
pub mod oauth_glue;
pub mod page_settings;
pub mod state_settings;
pub mod tab_accounts;
pub mod tab_advanced;
pub mod tab_general;
pub mod tab_paths;
pub mod tab_tools;
pub mod tool_validation;
pub mod validate_debounce;
pub mod validate_now;
pub mod widgets;

pub use state_settings::{SettingsScreenState, SettingsTab};
