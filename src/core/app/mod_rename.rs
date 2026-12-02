// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

use crate::app::mod_display_name::{invalidate_names, rename_key, tp2_names_of};
use crate::app::mod_downloads::{
    ModDownloadsFile, append_mod_block, default_mod_downloads_content, ensure_mod_downloads_files,
    mod_downloads_user_path, mod_name_below, normalize_mod_download_tp2,
    user_mod_downloads_content, user_template_example_block,
};

const ENTRY_METADATA_KEYS: [&str; 3] = ["name", "tp2", "categories"];

pub(crate) fn set_mod_name(target: &Path, tp2: &str, name: &str) -> Result<(), String> {
    let key = rename_key(tp2);
    if key.is_empty() {
        return Err("This mod has no tp2 name to rename".to_string());
    }
    if target == mod_downloads_user_path() {
        ensure_mod_downloads_files().map_err(|err| err.to_string())?;
    }
    let content = match fs::read_to_string(target) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if name.trim().is_empty() {
                return Ok(());
            }
            user_mod_downloads_content().to_string()
        }
        Err(err) => return Err(err.to_string()),
    };
    let below = mod_name_below(target, &key);
    let edit = ModNameEdit {
        key: &key,
        tp2_names: &tp2_names_of(&key),
        name: name.trim(),
        unrenamed_name: below.as_deref().unwrap_or(&key),
    };
    let updated = name_in_text(&content, &edit)?;
    if updated == content {
        return Ok(());
    }
    toml::from_str::<ModDownloadsFile>(&updated).map_err(|err| err.to_string())?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    fs::write(target, updated).map_err(|err| err.to_string())?;
    invalidate_names();
    Ok(())
}

struct ModNameEdit<'a> {
    key: &'a str,
    tp2_names: &'a BTreeSet<String>,
    name: &'a str,
    unrenamed_name: &'a str,
}

impl ModNameEdit<'_> {
    fn matches(&self, entry: &toml_edit::Table) -> bool {
        entry
            .get("tp2")
            .and_then(toml_edit::Item::as_str)
            .is_some_and(|value| self.tp2_names.contains(&normalize_mod_download_tp2(value)))
    }
}

fn entry_has_sources(entry: &toml_edit::Table) -> bool {
    entry
        .iter()
        .any(|(key, _)| !ENTRY_METADATA_KEYS.contains(&key))
}

fn name_in_text(content: &str, edit: &ModNameEdit<'_>) -> Result<String, String> {
    let base = if content.trim().is_empty() && !edit.name.is_empty() {
        user_mod_downloads_content()
    } else {
        content
    };
    let mut document = base
        .parse::<toml_edit::DocumentMut>()
        .map_err(|err| err.to_string())?;
    let Some(entries) = document.get_mut("mods") else {
        return append_renamed_block(base, edit);
    };
    let entries = entries
        .as_array_of_tables_mut()
        .ok_or_else(|| "mods in this file is not a list of [[mods]] entries".to_string())?;
    if !entries.iter().any(|entry| edit.matches(entry)) {
        return append_renamed_block(base, edit);
    }
    if edit.name.is_empty() {
        clear_name(entries, edit);
    } else {
        for entry in entries.iter_mut().filter(|entry| edit.matches(entry)) {
            entry["name"] = toml_edit::value(edit.name);
        }
    }
    let updated = document.to_string();
    Ok(if updated == base {
        content.to_string()
    } else {
        updated
    })
}

fn append_renamed_block(content: &str, edit: &ModNameEdit<'_>) -> Result<String, String> {
    if edit.name.is_empty() {
        return Ok(content.to_string());
    }
    let mut block = fallback_mod_block(edit)?;
    let entries = block
        .get_mut("mods")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .ok_or_else(|| "The mod template has no [[mods]] block".to_string())?;
    if entries.is_empty() {
        return Err("The mod template is empty".to_string());
    }
    for entry in entries.iter_mut() {
        entry["name"] = toml_edit::value(edit.name);
    }
    Ok(append_mod_block(content, &block.to_string()))
}

fn full_block_from_text(
    content: &str,
    edit: &ModNameEdit<'_>,
) -> Result<Option<toml_edit::DocumentMut>, String> {
    let parsed = content
        .parse::<toml_edit::DocumentMut>()
        .map_err(|err| err.to_string())?;
    let Some(mods) = parsed.get("mods") else {
        return Ok(None);
    };
    let entries = mods
        .as_array_of_tables()
        .ok_or_else(|| "mods in this file is not a list of [[mods]] entries".to_string())?;
    let mut full = toml_edit::DocumentMut::new();
    let mut tables = toml_edit::ArrayOfTables::new();
    for entry in entries.iter().filter(|entry| edit.matches(entry)) {
        tables.push(entry.clone());
    }
    if tables.is_empty() {
        return Ok(None);
    }
    full.insert("mods", toml_edit::Item::ArrayOfTables(tables));
    Ok(Some(full))
}

fn read_block(
    path: &Path,
    edit: &ModNameEdit<'_>,
) -> Result<Option<toml_edit::DocumentMut>, String> {
    match fs::read_to_string(path) {
        Ok(content) => full_block_from_text(&content, edit),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn fallback_mod_block(edit: &ModNameEdit<'_>) -> Result<toml_edit::DocumentMut, String> {
    let Some(mut user) = read_block(&mod_downloads_user_path(), edit)? else {
        return default_mod_block(edit);
    };
    if block_has_sources(&user) {
        return Ok(user);
    }
    let default = default_mod_block(edit)?;
    let fallback = default
        .get("mods")
        .and_then(toml_edit::Item::as_array_of_tables)
        .and_then(|entries| entries.get(0))
        .ok_or_else(|| "The mod template is empty".to_string())?;
    if let Some(entries) = user
        .get_mut("mods")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
    {
        for entry in entries
            .iter_mut()
            .filter(|entry| !entry_has_download_sources(entry))
        {
            for (key, value) in fallback {
                if !entry.contains_key(key) || key == "sources" {
                    entry.insert(key, value.clone());
                }
            }
        }
    }
    Ok(user)
}

fn block_has_sources(document: &toml_edit::DocumentMut) -> bool {
    document
        .get("mods")
        .and_then(toml_edit::Item::as_array_of_tables)
        .is_some_and(|entries| entries.iter().any(entry_has_download_sources))
}

fn entry_has_download_sources(entry: &toml_edit::Table) -> bool {
    entry
        .get("sources")
        .and_then(toml_edit::Item::as_array_of_tables)
        .is_some_and(|sources| !sources.is_empty())
        || entry.contains_key("url")
        || entry.contains_key("github")
}

fn default_mod_block(edit: &ModNameEdit<'_>) -> Result<toml_edit::DocumentMut, String> {
    let default_path = crate::platform_defaults::app_config_dir().map(|root| {
        root.join(crate::platform_defaults::CONFIG_DEFAULT_FOLDER)
            .join(super::mod_downloads_migrate::MOD_DOWNLOADS_DEFAULT_FILE_NAME)
    });
    if let Some(path) = default_path
        && let Some(block) = read_block(&path, edit)?
    {
        return Ok(block);
    }
    if let Some(block) = full_block_from_text(default_mod_downloads_content(), edit)? {
        return Ok(block);
    }
    let mut example = user_template_example_block()
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| error.to_string())?;
    if let Some(parent) = example
        .get_mut("mods")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .and_then(|entries| entries.get_mut(0))
    {
        parent["tp2"] = toml_edit::value(edit.key);
    }
    Ok(example)
}

fn clear_name(entries: &mut toml_edit::ArrayOfTables, edit: &ModNameEdit<'_>) {
    entries.retain(|entry| {
        !edit.matches(entry) || entry_has_sources(entry) || entry.contains_key("categories")
    });
    for entry in entries.iter_mut().filter(|entry| edit.matches(entry)) {
        if entry_has_sources(entry) {
            entry["name"] = toml_edit::value(edit.unrenamed_name);
        } else {
            entry.remove("name");
        }
    }
}

#[cfg(test)]
#[path = "mod_rename_tests.rs"]
mod tests;
