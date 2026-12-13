// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::Deserialize;

use crate::platform_defaults::app_config_user_file;

static ACTIVE_MODLIST_DIR: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

fn active_modlist_dir_mutex() -> &'static Mutex<Option<PathBuf>> {
    ACTIVE_MODLIST_DIR.get_or_init(|| Mutex::new(None))
}

pub(crate) fn set_active_modlist_dir(dir: Option<PathBuf>) {
    if let Ok(mut guard) = active_modlist_dir_mutex().lock() {
        *guard = dir;
    }
}

pub(crate) fn active_modlist_dir() -> Option<PathBuf> {
    active_modlist_dir_mutex()
        .lock()
        .ok()
        .and_then(|g| g.clone())
}

pub(crate) fn active_modlist_downloads_path() -> Option<PathBuf> {
    active_modlist_dir().map(|d| d.join("mod_downloads_user.toml"))
}

pub(crate) const MOD_DOWNLOADS_USER_FILE_NAME: &str = "mod_downloads_user.toml";

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ModDownloadsFile {
    #[serde(default)]
    pub(crate) format: Option<u32>,
    #[serde(default)]
    mods: Vec<ModDownloadModOverlay>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ModDownloadModOverlay {
    #[serde(flatten)]
    source: ModDownloadSourceOverlay,
    #[serde(default)]
    sources: Vec<ModDownloadSourceVariantOverlay>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ModDownloadSourceOverlay {
    pub(crate) categories: Option<Vec<String>>,
    pub(crate) name: Option<String>,
    pub(crate) tp2: Option<String>,
    pub(crate) aliases: Option<Vec<String>>,
    pub(crate) config_files: Option<Vec<String>>,
    pub(crate) tp2_rename: Option<ModDownloadTp2Rename>,
    pub(crate) source_id: Option<String>,
    pub(crate) source_label: Option<String>,
    #[serde(default)]
    pub(crate) source_default: bool,
    #[serde(skip)]
    pub(crate) source_default_explicit: bool,
    pub(crate) url: Option<String>,
    pub(crate) github: Option<String>,
    pub(crate) gitlab: Option<String>,
    pub(crate) exact_github: Option<Vec<String>>,
    pub(crate) exact_gitlab: Option<Vec<String>>,
    #[serde(default, rename = "type")]
    pub(crate) kind: Option<String>,
    pub(crate) channel: Option<String>,
    pub(crate) tag: Option<String>,
    pub(crate) commit: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) release: Option<String>,
    pub(crate) asset: Option<String>,
    pub(crate) subdir_require: Option<String>,
    pub(crate) pkg_windows: Option<String>,
    pub(crate) pkg_linux: Option<String>,
    pub(crate) pkg_macos: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ModDownloadSourceVariantOverlay {
    pub(crate) id: Option<String>,
    pub(crate) label: Option<String>,
    #[serde(default)]
    pub(crate) default: bool,
    pub(crate) aliases: Option<Vec<String>>,
    pub(crate) config_files: Option<Vec<String>>,
    pub(crate) tp2_rename: Option<ModDownloadTp2Rename>,
    pub(crate) url: Option<String>,
    pub(crate) repo: Option<String>,
    pub(crate) github: Option<String>,
    pub(crate) gitlab: Option<String>,
    pub(crate) exact_github: Option<Vec<String>>,
    pub(crate) exact_gitlab: Option<Vec<String>>,
    #[serde(default, rename = "type")]
    pub(crate) kind: Option<String>,
    pub(crate) channel: Option<String>,
    pub(crate) tag: Option<String>,
    pub(crate) commit: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) release: Option<String>,
    pub(crate) asset: Option<String>,
    pub(crate) subdir_require: Option<String>,
    pub(crate) pkg_windows: Option<String>,
    pub(crate) pkg_linux: Option<String>,
    pub(crate) pkg_macos: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct ModDownloadTp2Rename {
    pub(crate) from: String,
    pub(crate) to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct ModDownloadSource {
    #[serde(default)]
    pub(crate) categories: Vec<String>,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) tp2: String,
    #[serde(default)]
    pub(crate) aliases: Vec<String>,
    #[serde(default)]
    pub(crate) config_files: Vec<String>,
    #[serde(default)]
    pub(crate) tp2_rename: Option<ModDownloadTp2Rename>,
    #[serde(default)]
    pub(crate) source_id: String,
    #[serde(default)]
    pub(crate) source_label: String,
    #[serde(default)]
    pub(crate) source_default: bool,
    #[serde(default)]
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) github: Option<String>,
    #[serde(default)]
    pub(crate) gitlab: Option<String>,
    #[serde(default)]
    pub(crate) exact_github: Vec<String>,
    #[serde(default)]
    pub(crate) exact_gitlab: Vec<String>,
    #[serde(default)]
    pub(crate) kind: Option<String>,
    #[serde(default)]
    pub(crate) channel: Option<String>,
    #[serde(default)]
    pub(crate) tag: Option<String>,
    #[serde(default)]
    pub(crate) commit: Option<String>,
    #[serde(default)]
    pub(crate) branch: Option<String>,
    #[serde(default)]
    pub(crate) release: Option<String>,
    #[serde(default)]
    pub(crate) asset: Option<String>,
    #[serde(default)]
    pub(crate) subdir_require: Option<String>,
    #[serde(default)]
    pub(crate) pkg_windows: Option<String>,
    #[serde(default)]
    pub(crate) pkg_linux: Option<String>,
    #[serde(default)]
    pub(crate) pkg_macos: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ModDownloadsLoad {
    pub(crate) categories: BTreeMap<String, Vec<String>>,
    pub(crate) sources: Vec<ModDownloadSource>,
    pub(crate) error: Option<String>,
    pub(crate) layer_names: LayerNames,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LayerNames {
    pub(crate) default: BTreeMap<String, String>,
    pub(crate) user: BTreeMap<String, String>,
    pub(crate) modlist: BTreeMap<String, String>,
}

impl LayerNames {
    const fn lowest_first(&self) -> [&BTreeMap<String, String>; 3] {
        [&self.default, &self.user, &self.modlist]
    }

    #[must_use]
    pub(crate) fn highest(&self, tp2: &str) -> Option<&str> {
        let key = normalize_mod_download_tp2(tp2);
        self.lowest_first()
            .into_iter()
            .rev()
            .find_map(|layer| layer.get(&key))
            .map(String::as_str)
    }

    pub(crate) fn iter_highest_first(&self) -> impl Iterator<Item = (&String, &String)> {
        self.lowest_first().into_iter().rev().flatten()
    }

    fn apply(&self, sources: &mut [ModDownloadSource]) {
        for source in sources {
            for layer in self.lowest_first() {
                if let Some(name) = layer_name_for_source(layer, source) {
                    source.name.clone_from(name);
                }
            }
        }
    }
}

fn layer_name_for_source<'a>(
    layer: &'a BTreeMap<String, String>,
    source: &ModDownloadSource,
) -> Option<&'a String> {
    layer
        .get(&normalize_mod_download_tp2(&source.tp2))
        .or_else(|| {
            source
                .aliases
                .iter()
                .find_map(|alias| layer.get(&normalize_mod_download_tp2(alias)))
        })
}

pub(crate) fn collect_names(
    names: &mut BTreeMap<String, String>,
    overlays: &[ModDownloadSourceOverlay],
) {
    for overlay in overlays {
        let Some(name) = overlay
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let key = overlay_tp2_key(overlay);
        if !key.is_empty() && !name_is_the_tp2(name, &key) {
            names.insert(key, name.to_string());
        }
    }
}

pub(crate) fn name_is_the_tp2(name: &str, tp2_key: &str) -> bool {
    name.trim().eq_ignore_ascii_case(tp2_key)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ModDownloadsOverlayLoad {
    pub(crate) sources: Vec<ModDownloadSourceOverlay>,
    pub(crate) error: Option<String>,
}

impl ModDownloadsLoad {
    pub(crate) fn default_source(&self, tp2: &str) -> Option<ModDownloadSource> {
        let sources = self.find_sources(tp2);
        sources
            .iter()
            .find(|source| source.source_default)
            .cloned()
            .or_else(|| sources.into_iter().next())
    }

    pub(crate) fn find_sources(&self, tp2: &str) -> Vec<ModDownloadSource> {
        let key = normalize_mod_download_tp2(tp2);
        let mut sources = self
            .sources
            .iter()
            .filter(|source| source_matches_tp2(source, &key))
            .cloned()
            .collect::<Vec<_>>();
        sort_sources(&mut sources);
        sources
    }

    pub(crate) fn resolve_source(
        &self,
        tp2: &str,
        selected_source_id: Option<&str>,
    ) -> Option<ModDownloadSource> {
        let sources = self.find_sources(tp2);
        if let Some(selected_source_id) = selected_source_id {
            let selected_key = normalize_source_id(selected_source_id);
            if let Some(source) = sources
                .iter()
                .find(|source| normalize_source_id(&source.source_id) == selected_key)
            {
                return Some(source.clone());
            }
        }
        sources.into_iter().next()
    }

    #[must_use]
    pub(crate) fn mod_name(&self, tp2: &str) -> Option<String> {
        self.find_sources(tp2)
            .into_iter()
            .map(|source| source.name.trim().to_string())
            .find(|name| !name.is_empty())
            .or_else(|| self.layer_names.highest(tp2).map(str::to_string))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RepositoryProvider {
    GitHub,
    GitLab,
}

impl RepositoryProvider {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GitLab => "gitlab",
        }
    }
}

impl ModDownloadSource {
    pub(crate) fn repository(&self) -> Option<(RepositoryProvider, &str)> {
        match (self.github.as_deref(), self.gitlab.as_deref()) {
            (Some(repo), None) => Some((RepositoryProvider::GitHub, repo)),
            (None, Some(repo)) => Some((RepositoryProvider::GitLab, repo)),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn declared_tp2_names(&self) -> Vec<String> {
        std::iter::once(self.tp2.trim())
            .chain(self.aliases.iter().map(|alias| alias.trim()))
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect()
    }
}

pub(crate) fn mod_downloads_user_path() -> PathBuf {
    app_config_user_file(MOD_DOWNLOADS_USER_FILE_NAME, "config")
}

pub(crate) fn ensure_mod_downloads_files() -> io::Result<()> {
    let user_path = mod_downloads_user_path();

    if let Some(parent) = user_path.parent() {
        fs::create_dir_all(parent)?;
    }

    if !user_path.exists() {
        fs::write(&user_path, user_mod_downloads_content())?;
    }

    Ok(())
}

pub(crate) struct ModlistOverrideRemoval {
    path: PathBuf,
    tp2_names: BTreeSet<String>,
}

pub(crate) fn capture_modlist_override_removal(
    tp2: &str,
    incoming: &str,
) -> Option<ModlistOverrideRemoval> {
    let path = active_modlist_downloads_path()?;
    Some(ModlistOverrideRemoval {
        path,
        tp2_names: source_identity_names(tp2, incoming),
    })
}

fn mod_identity_names(tp2: &str) -> BTreeSet<String> {
    let key = crate::app::mod_display_name::rename_key(tp2);
    let mut tp2_names = crate::app::mod_display_name::tp2_names_of(&key);
    tp2_names.insert(normalize_mod_download_tp2(tp2));
    for source in load_mod_download_sources().find_sources(tp2) {
        tp2_names.extend(
            source
                .declared_tp2_names()
                .into_iter()
                .map(|name| normalize_mod_download_tp2(&name)),
        );
    }
    tp2_names.retain(|name| !name.is_empty());
    tp2_names
}

fn source_identity_names(tp2: &str, source_block: &str) -> BTreeSet<String> {
    let mut names = mod_identity_names(tp2);
    let key = normalize_mod_download_tp2(tp2);
    let Ok(parsed) = toml::from_str::<ModDownloadsFile>(source_block) else {
        return names;
    };
    for source in parsed
        .mods
        .into_iter()
        .filter(|parent| {
            parent
                .source
                .tp2
                .as_deref()
                .is_some_and(|value| normalize_mod_download_tp2(value) == key)
        })
        .flat_map(flatten_mod_overlay_entries)
    {
        names.extend(
            source
                .aliases
                .into_iter()
                .flatten()
                .map(|alias| normalize_mod_download_tp2(&alias))
                .filter(|alias| !alias.is_empty()),
        );
    }
    names
}

impl ModlistOverrideRemoval {
    pub(crate) fn remove(&self) -> Result<(), String> {
        let content = match fs::read_to_string(&self.path) {
            Ok(content) => content,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.to_string()),
        };
        let Some(updated) = without_mod_overrides(&content, &self.tp2_names)? else {
            return Ok(());
        };
        write_downloads_text(&self.path, &updated)
    }
}

fn without_mod_overrides(
    content: &str,
    tp2_names: &BTreeSet<String>,
) -> Result<Option<String>, String> {
    toml::from_str::<ModDownloadsFile>(content).map_err(|error| error.to_string())?;
    let mut document = content
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| error.to_string())?;
    let Some(parents) = document
        .get("mods")
        .and_then(toml_edit::Item::as_array_of_tables)
    else {
        return Ok(None);
    };
    let mut kept = toml_edit::ArrayOfTables::new();
    let mut prefix = String::new();
    let mut removed = false;
    for parent in parents {
        let decoration = parent
            .decor()
            .prefix()
            .and_then(toml_edit::RawString::as_str)
            .unwrap_or_default();
        let matches = parent
            .get("tp2")
            .and_then(toml_edit::Item::as_str)
            .is_some_and(|tp2| tp2_names.contains(&normalize_mod_download_tp2(tp2)));
        if matches {
            prefix.push_str(decoration);
            removed = true;
        } else {
            let mut parent = parent.clone();
            if !prefix.is_empty() {
                prefix.push_str(decoration);
                parent.decor_mut().set_prefix(std::mem::take(&mut prefix));
            }
            kept.push(parent);
        }
    }
    if !removed {
        return Ok(None);
    }
    if kept.is_empty() {
        document.remove("mods");
    } else {
        document["mods"] = toml_edit::Item::ArrayOfTables(kept);
    }
    if !prefix.is_empty() {
        prefix.push_str(document.trailing().as_str().unwrap_or_default());
        document.set_trailing(prefix);
    }
    Ok(Some(document.to_string()))
}

pub(crate) fn save_user_mod_download_source_block(
    tp2: &str,
    label: &str,
    source_id: &str,
    allow_source_id_change: bool,
    source_block: &str,
    target_path: Option<&Path>,
) -> Result<(), String> {
    save_source_block_with_context(
        tp2,
        label,
        source_id,
        allow_source_id_change,
        source_block,
        target_path,
        SourceBlockSaveContext {
            global: false,
            categories: None,
            name: None,
        },
    )
}
pub(crate) fn save_global_mod_download_source_block(
    tp2: &str,
    label: &str,
    source_id: &str,
    allow_source_id_change: bool,
    source_block: &str,
    target_path: Option<&Path>,
) -> Result<(), String> {
    save_source_block_with_context(
        tp2,
        label,
        source_id,
        allow_source_id_change,
        source_block,
        target_path,
        SourceBlockSaveContext {
            global: true,
            categories: None,
            name: None,
        },
    )
}
#[derive(Clone, Copy)]
pub(crate) struct SourceBlockSaveContext<'a> {
    pub(crate) global: bool,
    pub(crate) categories: Option<&'a [String]>,
    pub(crate) name: Option<&'a str>,
}

pub(crate) fn save_source_block_with_context(
    tp2: &str,
    label: &str,
    source_id: &str,
    allow_source_id_change: bool,
    source_block: &str,
    target_path: Option<&Path>,
    save_options: SourceBlockSaveContext<'_>,
) -> Result<(), String> {
    let global = save_options.global;
    if !global || (save_options.name.is_some() && target_path.is_none()) {
        ensure_mod_downloads_files().map_err(|err| err.to_string())?;
    }
    let path = target_path.map_or_else(mod_downloads_user_path, Path::to_path_buf);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let content = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if source_block.trim().is_empty() {
                return Ok(());
            }
            user_mod_downloads_content().to_string()
        }
        Err(err) => return Err(err.to_string()),
    };
    if !content.trim().is_empty() {
        toml::from_str::<ModDownloadsFile>(&content).map_err(|err| err.to_string())?;
    }
    if source_block.trim().is_empty() {
        let below = mod_name_below(&path, tp2);
        let updated = remove_source_block(&content, tp2, source_id, below.as_deref());
        return write_downloads_text(&path, &updated);
    }
    if !allow_source_id_change
        && let Some(edited_source_id) = source_block.lines().find_map(source_id_from_line)
        && normalize_source_id(&edited_source_id) != normalize_source_id(source_id)
    {
        return Err(format!(
            "Source id cannot be changed from \"{}\" to \"{}\" in Edit Source",
            source_id.trim(),
            edited_source_id.trim()
        ));
    }
    let source_input = normalize_source_save_input(tp2, label, source_block);
    let edited_name = save_options.name.map(str::trim);
    let reset_name = edited_name
        .filter(|name| name.is_empty())
        .map(|_| default_mod_name(&source_input.tp2));
    let reset_names = reset_name
        .as_ref()
        .map(|_| source_identity_names(&source_input.tp2, source_block));
    let edited_name = reset_name.as_deref().or(edited_name);
    if !source_parent_exists(&content, &source_input.tp2, global) {
        if !source_input.has_mod_parent {
            return Err(new_source_parent_error());
        }
        let move_parent_fields = save_options.name.is_some()
            && (!global || !source_parent_exists(&content, &source_input.tp2, false));
        let mod_block = edited_name
            .map(str::to_string)
            .or_else(|| mod_name_below(&path, &source_input.tp2))
            .map_or_else(
                || source_block.to_string(),
                |name| prepare_appended_mod_block(source_block, &name, move_parent_fields),
            );
        let updated = append_mod_block(&content, &mod_block);
        let updated = apply_parent_update(
            updated,
            &source_input.tp2,
            None,
            edited_name,
            reset_names.as_ref(),
        )?;
        return write_downloads_text(&path, &updated);
    }
    let content = ensure_source_parent(
        content,
        &source_input,
        &path,
        global,
        edited_name,
        source_block,
    );
    let updated = replace_or_append_source_block(
        &content,
        &source_input.tp2,
        &source_input.label,
        source_id,
        &source_input.source_block,
    );
    let updated = apply_parent_update(
        updated,
        &source_input.tp2,
        save_options.categories,
        edited_name,
        reset_names.as_ref(),
    )?;
    write_downloads_text(&path, &updated)
}

fn write_downloads_text(path: &Path, content: &str) -> Result<(), String> {
    toml::from_str::<ModDownloadsFile>(content).map_err(|error| error.to_string())?;
    fs::write(path, content).map_err(|error| error.to_string())?;
    crate::app::mod_display_name::invalidate_names();
    Ok(())
}

fn source_parent_exists(content: &str, tp2: &str, global: bool) -> bool {
    find_mod_block(content, tp2).is_some()
        || !(if global {
            load_two_tier_sources()
        } else {
            load_mod_download_sources()
        })
        .find_sources(tp2)
        .is_empty()
}

fn ensure_source_parent(
    content: String,
    source: &SourceSaveInput,
    path: &Path,
    global: bool,
    edited_name: Option<&str>,
    source_block: &str,
) -> String {
    if find_mod_block(&content, &source.tp2).is_some() {
        return content;
    }
    let categories = toml::from_str::<ModDownloadsFile>(source_block)
        .ok()
        .and_then(|parsed| parsed.mods.into_iter().next())
        .and_then(|parent| parent.source.categories)
        .or_else(|| {
            let loaded = if global {
                load_two_tier_sources()
            } else {
                load_mod_download_sources()
            };
            loaded
                .default_source(&source.tp2)
                .map(|source| source.categories)
        })
        .unwrap_or_default();
    let name = edited_name
        .map(str::to_string)
        .or_else(|| mod_name_below(path, &source.tp2))
        .unwrap_or_else(|| source.label.clone());
    append_mod_block(
        &content,
        &mod_header_with_categories(&source.tp2, &name, &categories),
    )
}

fn apply_parent_update(
    content: String,
    tp2: &str,
    categories: Option<&[String]>,
    name: Option<&str>,
    reset_names: Option<&BTreeSet<String>>,
) -> Result<String, String> {
    if categories.is_none() && name.is_none() {
        return Ok(content);
    }
    let mut document = content
        .parse::<toml_edit::DocumentMut>()
        .map_err(|err| err.to_string())?;
    if let Some(parents) = document["mods"].as_array_of_tables_mut() {
        let target_key = normalize_mod_download_tp2(tp2);
        for parent in parents.iter_mut() {
            let Some(parent_key) = parent
                .get("tp2")
                .and_then(toml_edit::Item::as_str)
                .map(normalize_mod_download_tp2)
            else {
                continue;
            };
            if parent_key == target_key
                && let Some(categories) = categories
            {
                parent["categories"] = toml_edit::value(
                    categories
                        .iter()
                        .map(String::as_str)
                        .collect::<toml_edit::Array>(),
                );
            }
            if (parent_key == target_key
                || reset_names.is_some_and(|names| names.contains(&parent_key)))
                && let Some(name) = name.filter(|name| !name.is_empty())
            {
                parent["name"] = toml_edit::value(name);
            }
        }
    }
    Ok(document.to_string())
}

fn default_mod_name(tp2: &str) -> String {
    let default_load = load_source_overlays_from_str(default_mod_downloads_content(), "default");
    two_tier_from_overlays(default_load, ModDownloadsOverlayLoad::default())
        .mod_name(tp2)
        .unwrap_or_else(|| tp2.to_string())
}

#[must_use]
pub(crate) fn mod_name_below(target: &Path, tp2: &str) -> Option<String> {
    let default_load = load_source_overlays_from_str(default_mod_downloads_content(), "default");
    let user_path = mod_downloads_user_path();
    let user_load = if target == user_path {
        ModDownloadsOverlayLoad::default()
    } else {
        load_source_overlays_from_path(&user_path)
    };
    two_tier_from_overlays(default_load, user_load).mod_name(tp2)
}

fn prepare_appended_mod_block(mod_block: &str, name: &str, move_parent_fields: bool) -> String {
    let Ok(mut document) = mod_block.parse::<toml_edit::DocumentMut>() else {
        return mod_block.to_string();
    };
    let Some(parent) = document
        .get_mut("mods")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .and_then(|parents| parents.get_mut(0))
    else {
        return mod_block.to_string();
    };
    parent["name"] = toml_edit::value(name);
    if move_parent_fields
        && let Some(source) = parent
            .get_mut("sources")
            .and_then(toml_edit::Item::as_array_of_tables_mut)
            .and_then(|sources| sources.get_mut(0))
    {
        let parent_fields = ["aliases", "config_files"].map(|field| (field, source.remove(field)));
        for (field, value) in parent_fields {
            if let Some(value) = value {
                parent[field] = value;
            }
        }
    }
    document.to_string()
}

pub(crate) fn load_two_tier_sources() -> ModDownloadsLoad {
    let user_path = mod_downloads_user_path();
    let default_load = load_source_overlays_from_str(default_mod_downloads_content(), "default");
    let user_load = load_source_overlays_from_path(&user_path);
    two_tier_from_overlays(default_load, user_load)
}

pub(crate) fn two_tier_from_overlays(
    default_load: ModDownloadsOverlayLoad,
    user_load: ModDownloadsOverlayLoad,
) -> ModDownloadsLoad {
    let mut categories = BTreeMap::new();
    collect_categories(&mut categories, &default_load.sources);
    collect_categories(&mut categories, &user_load.sources);
    let mut layer_names = LayerNames::default();
    collect_names(&mut layer_names.default, &default_load.sources);
    collect_names(&mut layer_names.user, &user_load.sources);
    let mut by_source = BTreeMap::<String, ModDownloadSource>::new();

    for overlay in default_load.sources {
        let key = overlay_source_key(&overlay);
        if !key.is_empty() {
            let mut source = ModDownloadSource::default();
            apply_source_overlay(&mut source, overlay);
            normalize_source(&mut source);
            if !source_is_valid(&source) {
                continue;
            }
            by_source.insert(key, source);
        }
    }
    for mut overlay in user_load.sources {
        let key = overlay_source_key(&overlay);
        if key.is_empty() {
            continue;
        }
        let user_default_tp2 = overlay
            .source_default_explicit
            .then(|| overlay_tp2_key(&overlay));
        if !overlay.source_default_explicit {
            overlay.source_default = false;
        }
        let mut source = ModDownloadSource::default();
        apply_source_overlay(&mut source, overlay);
        normalize_source(&mut source);
        if !source_is_valid(&source) {
            continue;
        }
        if let Some(tp2_key) = user_default_tp2.as_deref() {
            clear_other_source_defaults(&mut by_source, &key, tp2_key);
        }
        by_source.insert(key, source);
    }

    let mut sources = by_source.into_values().collect::<Vec<_>>();
    apply_categories(&mut sources, &categories);
    layer_names.apply(&mut sources);
    sort_sources(&mut sources);
    let error = merge_load_errors(default_load.error, user_load.error);
    ModDownloadsLoad {
        categories,
        sources,
        error,
        layer_names,
    }
}

pub(crate) fn load_mod_download_sources() -> ModDownloadsLoad {
    let mut result = load_two_tier_sources();

    if let Some(per_modlist_path) = active_modlist_downloads_path().filter(|p| p.exists()) {
        let per_load = load_source_overlays_from_path(&per_modlist_path);
        apply_modlist_overlay(&mut result, per_load);
    }

    result
}

pub(crate) fn load_mod_download_sources_from_texts(
    default_text: &str,
    user_text: &str,
    modlist_text: &str,
) -> ModDownloadsLoad {
    let default_load = load_source_overlays_from_str(default_text, "default");
    let user_load = load_source_overlays_from_str(user_text, "user");
    let mut result = two_tier_from_overlays(default_load, user_load);

    if !modlist_text.trim().is_empty() {
        let per_load = load_source_overlays_from_str(modlist_text, "modlist");
        apply_modlist_overlay(&mut result, per_load);
    }

    result
}

fn apply_modlist_overlay(result: &mut ModDownloadsLoad, per_load: ModDownloadsOverlayLoad) {
    let mut categories = std::mem::take(&mut result.categories);
    collect_categories(&mut categories, &per_load.sources);
    collect_names(&mut result.layer_names.modlist, &per_load.sources);
    let mut by_source: BTreeMap<String, ModDownloadSource> = result
        .sources
        .drain(..)
        .map(|s| {
            let key = format!(
                "{}|{}",
                normalize_mod_download_tp2(&s.tp2),
                normalize_source_id(&s.source_id)
            );
            (key, s)
        })
        .collect();
    for mut overlay in per_load.sources {
        let key = overlay_source_key(&overlay);
        if key.is_empty() {
            continue;
        }
        let per_default_tp2 = overlay
            .source_default_explicit
            .then(|| overlay_tp2_key(&overlay));
        if !overlay.source_default_explicit {
            overlay.source_default = false;
        }
        let mut source = ModDownloadSource::default();
        apply_source_overlay(&mut source, overlay);
        normalize_source(&mut source);
        if !source_is_valid(&source) {
            continue;
        }
        if let Some(tp2_key) = per_default_tp2.as_deref() {
            clear_other_source_defaults(&mut by_source, &key, tp2_key);
        }
        by_source.insert(key, source);
    }
    result.sources = by_source.into_values().collect();
    apply_categories(&mut result.sources, &categories);
    result.layer_names.apply(&mut result.sources);
    result.categories = categories;
    sort_sources(&mut result.sources);
    result.error = merge_load_errors(result.error.take(), per_load.error);
}

pub(crate) fn collect_categories(
    categories: &mut BTreeMap<String, Vec<String>>,
    overlays: &[ModDownloadSourceOverlay],
) {
    for overlay in overlays {
        if let Some(value) = &overlay.categories {
            let key = overlay_tp2_key(overlay);
            if !key.is_empty() {
                categories.insert(key, value.clone());
            }
        }
    }
}

pub(crate) fn apply_categories(
    sources: &mut [ModDownloadSource],
    categories: &BTreeMap<String, Vec<String>>,
) {
    for source in sources {
        if let Some(value) = categories.get(&normalize_mod_download_tp2(&source.tp2)) {
            source.categories.clone_from(value);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceTier {
    Default,
    User,
    Modlist,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SourceTiers {
    resolved: ModDownloadsLoad,
    user_keys: BTreeSet<String>,
    modlist_keys: BTreeSet<String>,
    sources_by_tp2: HashMap<String, Vec<usize>>,
}

fn index_sources_by_tp2(sources: &[ModDownloadSource]) -> HashMap<String, Vec<usize>> {
    let mut index = HashMap::<String, Vec<usize>>::new();
    for (position, source) in sources.iter().enumerate() {
        let keys = std::iter::once(&source.tp2)
            .chain(source.aliases.iter())
            .map(|tp2| normalize_mod_download_tp2(tp2));
        for key in keys {
            let positions = index.entry(key).or_default();
            if positions.last() != Some(&position) {
                positions.push(position);
            }
        }
    }
    index
}

impl SourceTiers {
    pub(crate) fn category_options(&self) -> Vec<String> {
        let mut options = BTreeMap::<String, String>::new();
        for label in self
            .resolved
            .categories
            .values()
            .flatten()
            .map(|value| value.trim())
        {
            if !label.is_empty() {
                options
                    .entry(label.to_lowercase())
                    .and_modify(|current| {
                        if label < current.as_str() {
                            label.clone_into(current);
                        }
                    })
                    .or_insert_with(|| label.to_string());
            }
        }
        options.into_values().collect()
    }

    pub(crate) fn resolve(&self, tp2: &str) -> Option<(ModDownloadSource, SourceTier)> {
        let source = self.find_sources(tp2).into_iter().next()?;
        let tier = self.tier_of(&source.tp2, &source.source_id);
        Some((source, tier))
    }

    pub(crate) fn tier_of(&self, tp2: &str, source_id: &str) -> SourceTier {
        let key = format!(
            "{}|{}",
            normalize_mod_download_tp2(tp2),
            normalize_source_id(source_id)
        );
        if self.modlist_keys.contains(&key) {
            SourceTier::Modlist
        } else if self.user_keys.contains(&key) {
            SourceTier::User
        } else {
            SourceTier::Default
        }
    }

    pub(crate) fn find_sources(&self, tp2: &str) -> Vec<ModDownloadSource> {
        let Some(positions) = self.sources_by_tp2.get(&normalize_mod_download_tp2(tp2)) else {
            return Vec::new();
        };
        let mut sources = positions
            .iter()
            .filter_map(|position| self.resolved.sources.get(*position))
            .cloned()
            .collect::<Vec<_>>();
        sort_sources(&mut sources);
        sources
    }
}

fn overlay_keys(overlays: &[ModDownloadSourceOverlay]) -> BTreeSet<String> {
    overlays
        .iter()
        .map(overlay_source_key)
        .filter(|key| !key.is_empty())
        .collect()
}

pub(crate) fn source_tiers_from_texts(
    default_text: &str,
    user_text: &str,
    modlist_text: &str,
) -> SourceTiers {
    let default_load = load_source_overlays_from_str(default_text, "default");
    let user_load = load_source_overlays_from_str(user_text, "user");
    let user_keys = overlay_keys(&user_load.sources);
    let mut resolved = two_tier_from_overlays(default_load, user_load);

    let modlist_keys = if modlist_text.trim().is_empty() {
        BTreeSet::new()
    } else {
        let modlist_load = load_source_overlays_from_str(modlist_text, "modlist");
        let modlist_keys = overlay_keys(&modlist_load.sources);
        apply_modlist_overlay(&mut resolved, modlist_load);
        modlist_keys
    };

    let sources_by_tp2 = index_sources_by_tp2(&resolved.sources);
    SourceTiers {
        resolved,
        user_keys,
        modlist_keys,
        sources_by_tp2,
    }
}

pub(crate) fn load_source_tiers(modlist_text: &str) -> SourceTiers {
    let user_text = fs::read_to_string(mod_downloads_user_path()).unwrap_or_default();
    source_tiers_from_texts(default_mod_downloads_content(), &user_text, modlist_text)
}

pub(crate) fn source_open_url(source: &ModDownloadSource) -> Option<String> {
    if let Some((RepositoryProvider::GitLab, repo)) = source.repository() {
        return normalize_gitlab_repository(repo)
            .ok()
            .map(|repo| format!("https://gitlab.com/{repo}"));
    }
    let url = source.url.trim();
    if url.starts_with("http://") || url.starts_with("https://") {
        return Some(url.to_string());
    }
    let github = source.github.as_deref()?.trim();
    if github.starts_with("http://") || github.starts_with("https://") {
        return Some(github.to_string());
    }
    let repo = github.trim_matches('/');
    let mut parts = repo.split('/');
    if matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(owner), Some(name), None) if !owner.is_empty() && !name.is_empty()
    ) {
        return Some(format!("https://github.com/{repo}"));
    }
    None
}

pub(crate) fn source_link_label(url: &str) -> String {
    let trimmed = url.trim();
    let trimmed = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    trimmed.strip_suffix('/').unwrap_or(trimmed).to_string()
}

fn find_mod_block(content: &str, tp2: &str) -> Option<String> {
    let target = normalize_mod_download_tp2(tp2);
    for (start, end) in mod_block_ranges(content) {
        let block = &content[start..end];
        if block_tp2_matches(block, &target) {
            return Some(block.trim().to_string());
        }
    }
    None
}

fn replace_or_append_source_block(
    content: &str,
    tp2: &str,
    label: &str,
    source_id: &str,
    source_block: &str,
) -> String {
    let target = normalize_mod_download_tp2(tp2);
    let source_key = normalize_source_id(source_id);
    let ranges = mod_block_ranges(content);
    let parent = ranges
        .iter()
        .rev()
        .find(|(start, end)| {
            let block = &content[*start..*end];
            block_tp2_matches(block, &target)
                && source_block_ranges(block)
                    .into_iter()
                    .any(|(start, end)| source_block_id_matches(&block[start..end], &source_key))
        })
        .or_else(|| {
            ranges
                .iter()
                .rev()
                .find(|(start, end)| block_tp2_matches(&content[*start..*end], &target))
        })
        .copied();
    let Some((start, end)) = parent else {
        return append_mod_block(
            content,
            &format!(
                "{}\n\n{}",
                template_mod_header(tp2, label),
                normalize_source_block_indent(source_block.trim()),
            ),
        );
    };
    let block = &content[start..end];
    let updated_parent = replace_last_source_in_mod_block(block, source_id, source_block);
    let mut updated = content.to_string();
    updated.replace_range(start..end, &format!("{updated_parent}\n\n"));
    if source_block_has_default(source_block) {
        let selected = source_block
            .lines()
            .find_map(source_id_from_line)
            .map(|value| normalize_source_id(&value));
        enforce_mod_default_source(updated, &target, selected.as_deref())
    } else {
        updated
    }
}

fn enforce_mod_default_source(content: String, tp2: &str, source_id: Option<&str>) -> String {
    let Ok(mut document) = content.parse::<toml_edit::DocumentMut>() else {
        return content;
    };
    let Some(parents) = document
        .get_mut("mods")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
    else {
        return content;
    };
    let mut selected = None;
    for (parent_index, parent) in parents.iter().enumerate() {
        if parent
            .get("tp2")
            .and_then(toml_edit::Item::as_str)
            .is_none_or(|value| normalize_mod_download_tp2(value) != tp2)
        {
            continue;
        }
        if let Some(sources) = parent
            .get("sources")
            .and_then(toml_edit::Item::as_array_of_tables)
        {
            for (source_index, source) in sources.iter().enumerate() {
                if source
                    .get("id")
                    .and_then(toml_edit::Item::as_str)
                    .map(normalize_source_id)
                    .as_deref()
                    == source_id
                {
                    selected = Some((parent_index, source_index));
                }
            }
        }
    }
    for (parent_index, parent) in parents.iter_mut().enumerate() {
        if parent
            .get("tp2")
            .and_then(toml_edit::Item::as_str)
            .is_none_or(|value| normalize_mod_download_tp2(value) != tp2)
        {
            continue;
        }
        if let Some(sources) = parent
            .get_mut("sources")
            .and_then(toml_edit::Item::as_array_of_tables_mut)
        {
            for (source_index, source) in sources.iter_mut().enumerate() {
                if selected != Some((parent_index, source_index))
                    && source.get("default").and_then(toml_edit::Item::as_bool) == Some(true)
                {
                    source.remove("default");
                }
            }
        }
    }
    document.to_string()
}

fn replace_last_source_in_mod_block(
    mod_block: &str,
    source_id: &str,
    source_block: &str,
) -> String {
    let source_key = normalize_source_id(source_id);
    let source_range = source_block_ranges(mod_block)
        .into_iter()
        .rev()
        .find(|(start, end)| source_block_id_matches(&mod_block[*start..*end], &source_key));
    let source_block = normalize_source_block_indent(source_block.trim());
    let Some((start, end)) = source_range else {
        return format!("{}\n\n{source_block}", mod_block.trim_end());
    };
    format!(
        "{}\n\n{source_block}\n\n{}",
        mod_block[..start].trim_end(),
        mod_block[end..].trim_start(),
    )
    .trim_end()
    .to_string()
}

pub(crate) fn append_mod_block(content: &str, mod_block: &str) -> String {
    let mut updated = content.trim_end().to_string();
    if !updated.is_empty() {
        updated.push_str("\n\n");
    }
    updated.push_str(mod_block.trim());
    updated.push('\n');
    updated
}

struct SourceSaveInput {
    tp2: String,
    label: String,
    source_block: String,
    has_mod_parent: bool,
}

fn normalize_source_save_input(tp2: &str, label: &str, source_block: &str) -> SourceSaveInput {
    let Ok(parsed) = toml::from_str::<ModDownloadsFile>(source_block) else {
        return SourceSaveInput {
            tp2: tp2.to_string(),
            label: label.to_string(),
            source_block: source_block.to_string(),
            has_mod_parent: false,
        };
    };
    let Some(mod_overlay) = parsed.mods.first() else {
        return SourceSaveInput {
            tp2: tp2.to_string(),
            label: label.to_string(),
            source_block: source_block.to_string(),
            has_mod_parent: false,
        };
    };
    let Some(parsed_tp2) = mod_overlay.source.tp2.as_deref() else {
        return SourceSaveInput {
            tp2: tp2.to_string(),
            label: label.to_string(),
            source_block: source_block.to_string(),
            has_mod_parent: false,
        };
    };
    let Some(parsed_label) = mod_overlay.source.name.as_deref() else {
        return SourceSaveInput {
            tp2: tp2.to_string(),
            label: label.to_string(),
            source_block: source_block.to_string(),
            has_mod_parent: false,
        };
    };
    let Some((source_start, source_end)) = source_block_ranges(source_block).first().copied()
    else {
        return SourceSaveInput {
            tp2: parsed_tp2.trim().to_string(),
            label: parsed_label.trim().to_string(),
            source_block: source_block.to_string(),
            has_mod_parent: false,
        };
    };
    if parsed_tp2.trim().is_empty() || parsed_label.trim().is_empty() {
        return SourceSaveInput {
            tp2: tp2.to_string(),
            label: label.to_string(),
            source_block: source_block.to_string(),
            has_mod_parent: false,
        };
    }
    if mod_overlay.sources.is_empty() {
        return SourceSaveInput {
            tp2: parsed_tp2.trim().to_string(),
            label: parsed_label.trim().to_string(),
            source_block: source_block.to_string(),
            has_mod_parent: false,
        };
    }
    SourceSaveInput {
        tp2: parsed_tp2.trim().to_string(),
        label: parsed_label.trim().to_string(),
        source_block: source_block[source_start..source_end].trim().to_string(),
        has_mod_parent: true,
    }
}

fn new_source_parent_error() -> String {
    "New source entry must include a [[mods]] block with name and tp2.\n\nExample:\n\n[[mods]]\nname = \"My Mod\"\ntp2 = \"mymod\"\ncategories = []\n\n  [[mods.sources]]\n  id = \"github\"\n  label = \"GitHub\"\n  type = \"github\"\n  url = \"https://github.com/OWNER/REPO\"\n  repo = \"OWNER/REPO\""
        .to_string()
}

fn remove_source_block(
    content: &str,
    tp2: &str,
    source_id: &str,
    name_below: Option<&str>,
) -> String {
    let target = normalize_mod_download_tp2(tp2);
    let ranges = mod_block_ranges(content);
    let Some(&(first_start, _)) = ranges.first() else {
        return content.to_string();
    };
    let unrenamed_name = name_below.map_or_else(|| target.clone(), str::to_string);
    let mut name_only_written = false;

    let mut out = content[..first_start].trim_end().to_string();
    for (start, end) in &ranges {
        let block = &content[*start..*end];
        let maybe_text = if block_tp2_matches(block, &target) {
            match remove_source_from_mod_block(block, source_id, &unrenamed_name) {
                Some(BlockAfterRemoval::Kept(text)) => Some(text.trim().to_string()),
                Some(BlockAfterRemoval::NameOnly(text)) if !name_only_written => {
                    name_only_written = true;
                    Some(text)
                }
                Some(BlockAfterRemoval::NameOnly(_)) | None => None,
            }
        } else {
            Some(block.trim().to_string())
        };
        if let Some(text) = maybe_text {
            if !out.is_empty() {
                let t = out.trim_end_matches('\n').len();
                out.truncate(t);
                out.push_str("\n\n");
            }
            out.push_str(&text);
        }
    }

    out.trim_end().to_string() + "\n"
}

enum BlockAfterRemoval {
    Kept(String),
    NameOnly(String),
}

fn remove_source_from_mod_block(
    mod_block: &str,
    source_id: &str,
    unrenamed_name: &str,
) -> Option<BlockAfterRemoval> {
    let target = normalize_source_id(source_id);
    let mut updated = String::new();
    let mut cursor = 0usize;
    let mut kept_source = false;
    for (start, end) in source_block_ranges(mod_block) {
        if source_block_id_matches(&mod_block[start..end], &target) {
            updated.push_str(&mod_block[cursor..start]);
        } else {
            updated.push_str(&mod_block[cursor..end]);
            kept_source = true;
        }
        cursor = end;
    }
    updated.push_str(&mod_block[cursor..]);
    let parent = toml::from_str::<ModDownloadsFile>(mod_block)
        .ok()
        .and_then(|parsed| parsed.mods.into_iter().next())
        .map(|parent| parent.source);
    if kept_source
        || parent
            .as_ref()
            .is_some_and(|parent| parent.categories.is_some())
    {
        return Some(BlockAfterRemoval::Kept(updated.trim_end().to_string()));
    }
    let parent = parent?;
    let name = parent.name.as_deref().map_or_default(str::trim);
    let tp2 = parent.tp2.as_deref().map_or_default(str::trim);
    (!name.is_empty()
        && name != unrenamed_name.trim()
        && !name_is_the_tp2(name, &normalize_mod_download_tp2(tp2)))
    .then(|| {
        BlockAfterRemoval::NameOnly(format!(
            "[[mods]]\nname = \"{}\"\ntp2 = \"{}\"",
            escape_toml_string(name),
            escape_toml_string(tp2)
        ))
    })
}

fn mod_block_ranges(content: &str) -> Vec<(usize, usize)> {
    let mut starts = Vec::new();
    let mut offset = 0usize;
    for line in content.split_inclusive('\n') {
        if line.trim() == "[[mods]]" {
            starts.push(offset);
        }
        offset += line.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, start)| {
            let end = starts.get(index + 1).copied().unwrap_or(content.len());
            (*start, end)
        })
        .collect()
}

fn source_block_ranges(content: &str) -> Vec<(usize, usize)> {
    let mut starts = Vec::new();
    let mut offset = 0usize;
    for line in content.split_inclusive('\n') {
        if line.trim() == "[[mods.sources]]" {
            starts.push(offset);
        }
        offset += line.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, start)| {
            let end = starts.get(index + 1).copied().unwrap_or(content.len());
            (*start, end)
        })
        .collect()
}

fn block_tp2_matches(block: &str, target: &str) -> bool {
    block
        .lines()
        .find_map(tp2_value_from_line)
        .is_some_and(|value| normalize_mod_download_tp2(&value) == target)
}

fn source_block_id_matches(block: &str, target: &str) -> bool {
    block
        .lines()
        .find_map(source_id_from_line)
        .is_some_and(|value| normalize_source_id(&value) == target)
}

fn source_block_has_default(block: &str) -> bool {
    block
        .lines()
        .any(|line| bool_value_from_assignment(line.trim(), "default").unwrap_or(false))
}

fn normalize_source_block_indent(block: &str) -> String {
    let mut ordered = SOURCE_BLOCK_FIELD_ORDER
        .iter()
        .map(|key| (*key, Vec::<String>::new()))
        .collect::<BTreeMap<_, _>>();
    let mut unknown = Vec::<String>::new();

    for line in block.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "[[mods.sources]]" {
            continue;
        }
        if let Some(key) = assignment_key(trimmed)
            && let Some(lines) = ordered.get_mut(key)
        {
            lines.push(trimmed.to_string());
            continue;
        }
        unknown.push(trimmed.to_string());
    }

    let mut lines = vec!["  [[mods.sources]]".to_string()];
    for key in SOURCE_BLOCK_FIELD_ORDER {
        if let Some(values) = ordered.get(key) {
            lines.extend(values.iter().map(|line| format!("  {line}")));
        }
    }
    lines.extend(unknown.iter().map(|line| format!("  {line}")));

    let mut cleaned = lines.join("\n");
    if block.ends_with('\n') {
        cleaned.push('\n');
    }
    cleaned
}

const SOURCE_BLOCK_FIELD_ORDER: &[&str] = &[
    "id",
    "label",
    "type",
    "url",
    "repo",
    "exact_github",
    "exact_gitlab",
    "github",
    "gitlab",
    "commit",
    "tag",
    "branch",
    "release",
    "channel",
    "asset",
    "subdir_require",
    "aliases",
    "config_files",
    "tp2_rename",
    "pkg_windows",
    "pkg_linux",
    "pkg_macos",
    "default",
];

fn assignment_key(line: &str) -> Option<&str> {
    line.split_once('=')
        .map(|(key, _)| key.trim())
        .filter(|key| !key.is_empty())
}

fn source_id_from_line(line: &str) -> Option<String> {
    quoted_value_from_assignment(line.trim(), "id")
}

fn tp2_value_from_line(line: &str) -> Option<String> {
    quoted_value_from_assignment(line.trim(), "tp2")
}

fn quoted_value_from_assignment(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start();
    let value = rest.strip_prefix('=')?.trim();
    Some(value.trim_matches('"').to_string())
}

fn bool_value_from_assignment(line: &str, key: &str) -> Option<bool> {
    let rest = line.strip_prefix(key)?.trim_start();
    let value = rest.strip_prefix('=')?.trim();
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

pub(crate) fn template_mod_header(tp2: &str, label: &str) -> String {
    mod_header_with_categories(tp2, label, &[])
}

pub(crate) fn mod_header_with_categories(tp2: &str, label: &str, categories: &[String]) -> String {
    let name = if label.trim().is_empty() {
        tp2.trim()
    } else {
        label.trim()
    };
    format!(
        "[[mods]]\nname = \"{}\"\ntp2 = \"{}\"\ncategories = [{}]",
        escape_toml_string(name),
        escape_toml_string(tp2.trim()),
        categories
            .iter()
            .map(|value| toml::Value::String(value.clone()).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn complete_block_type(source: &ModDownloadSource) -> String {
    if let Some((provider, _)) = source.repository() {
        return provider.as_str().to_string();
    }
    if source.github.is_some() {
        return "github".to_string();
    }
    if let Some(kind) = source.kind.as_deref().filter(|value| !value.is_empty()) {
        return kind.to_string();
    }
    if source_is_page_archive_url(&source.url) {
        return "page".to_string();
    }
    "url".to_string()
}

fn quoted_string_list(values: &[String]) -> String {
    values
        .iter()
        .map(|value| format!("\"{}\"", escape_toml_string(value)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn complete_source_block(source: &ModDownloadSource) -> String {
    let mut lines = vec![
        "[[mods.sources]]".to_string(),
        format!("id = \"{}\"", escape_toml_string(&source.source_id)),
        format!("label = \"{}\"", escape_toml_string(&source.source_label)),
        format!(
            "type = \"{}\"",
            escape_toml_string(&complete_block_type(source))
        ),
        format!("url = \"{}\"", escape_toml_string(&source.url)),
        format!(
            "repo = \"{}\"",
            escape_toml_string(source.repository().map_or("", |(_, repo)| repo))
        ),
        if source.gitlab.is_some() {
            format!(
                "exact_gitlab = [{}]",
                quoted_string_list(&source.exact_gitlab)
            )
        } else {
            format!(
                "exact_github = [{}]",
                quoted_string_list(&source.exact_github)
            )
        },
        format!(
            "commit = \"{}\"",
            escape_toml_string(source.commit.as_deref().unwrap_or_default())
        ),
        format!(
            "tag = \"{}\"",
            escape_toml_string(source.tag.as_deref().unwrap_or_default())
        ),
        format!(
            "branch = \"{}\"",
            escape_toml_string(source.branch.as_deref().unwrap_or_default())
        ),
        format!(
            "release = \"{}\"",
            escape_toml_string(source.release.as_deref().unwrap_or_default())
        ),
        format!(
            "channel = \"{}\"",
            escape_toml_string(source.channel.as_deref().unwrap_or_default())
        ),
        format!(
            "asset = \"{}\"",
            escape_toml_string(source.asset.as_deref().unwrap_or_default())
        ),
        format!(
            "subdir_require = \"{}\"",
            escape_toml_string(source.subdir_require.as_deref().unwrap_or_default())
        ),
        format!("aliases = [{}]", quoted_string_list(&source.aliases)),
        format!(
            "config_files = [{}]",
            quoted_string_list(&source.config_files)
        ),
    ];
    if source.github.is_some() && source.gitlab.is_some() {
        lines.push(format!(
            "github = \"{}\"",
            escape_toml_string(source.github.as_deref().unwrap_or_default())
        ));
        lines.push(format!(
            "gitlab = \"{}\"",
            escape_toml_string(source.gitlab.as_deref().unwrap_or_default())
        ));
    }
    if let Some(tp2_rename) = source.tp2_rename.as_ref() {
        lines.push(format!(
            "tp2_rename = {{ from = \"{}\", to = \"{}\" }}",
            escape_toml_string(&tp2_rename.from),
            escape_toml_string(&tp2_rename.to)
        ));
    }
    lines.push(format!(
        "pkg_windows = \"{}\"",
        escape_toml_string(source.pkg_windows.as_deref().unwrap_or_default())
    ));
    lines.push(format!(
        "pkg_linux = \"{}\"",
        escape_toml_string(source.pkg_linux.as_deref().unwrap_or_default())
    ));
    lines.push(format!(
        "pkg_macos = \"{}\"",
        escape_toml_string(source.pkg_macos.as_deref().unwrap_or_default())
    ));
    lines.push(format!("default = {}", source.source_default));
    normalize_source_block_indent(&lines.join("\n"))
}

fn escape_toml_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

pub(crate) fn normalize_mod_download_tp2(value: &str) -> String {
    let replaced = value.replace('\\', "/").to_ascii_lowercase();
    let file = replaced.rsplit('/').next().unwrap_or(&replaced).trim();
    let without_ext = file.strip_suffix(".tp2").unwrap_or(file);
    without_ext
        .strip_prefix("setup-")
        .unwrap_or(without_ext)
        .to_string()
}

pub(crate) fn source_matches_tp2(source: &ModDownloadSource, normalized_tp2: &str) -> bool {
    normalize_mod_download_tp2(&source.tp2) == normalized_tp2
        || source
            .aliases
            .iter()
            .any(|alias| normalize_mod_download_tp2(alias) == normalized_tp2)
}

pub(crate) fn source_is_auto_resolvable(source: &ModDownloadSource) -> bool {
    source.repository().is_some()
        || is_direct_archive_url(&source.url)
        || source_is_sentrizeal_download_url(&source.url)
        || source_is_page_archive_url(&source.url)
}

pub(crate) fn preferred_pkg_for_current_platform(source: &ModDownloadSource) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        source.pkg_windows.clone()
    }
    #[cfg(target_os = "linux")]
    {
        source.pkg_linux.clone()
    }
    #[cfg(target_os = "macos")]
    {
        source.pkg_macos.clone()
    }
}

pub(crate) fn parse_dropbox_url(url: &str) -> Option<ureq::RequestUrl> {
    let parsed = ureq::get(url.trim()).request_url().ok()?;
    (matches!(parsed.scheme(), "http" | "https")
        && matches!(
            parsed.host(),
            "dropbox.com" | "www.dropbox.com" | "dl.dropboxusercontent.com"
        ))
    .then_some(parsed)
}

pub(crate) fn is_direct_archive_url(url: &str) -> bool {
    let lower = parse_dropbox_url(url)
        .as_ref()
        .map_or_else(|| url.trim(), ureq::RequestUrl::path)
        .to_ascii_lowercase();
    [
        ".zip", ".7z", ".rar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz2", ".tar.xz", ".txz",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix))
}

pub(crate) fn source_is_sentrizeal_download_url(url: &str) -> bool {
    super::app_step2_update_sentrizeal::is_source_url(url)
}

#[cfg(test)]
pub(crate) static AMBIENT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) const fn default_mod_downloads_content() -> &'static str {
    include_str!("../config/default_mod_downloads.toml")
}

pub(crate) const fn user_mod_downloads_content() -> &'static str {
    include_str!("../config/user_mod_downloads.toml")
}

pub(crate) fn new_mod_downloads_text(content: &str) -> Result<String, String> {
    toml::from_str::<ModDownloadsFile>(content).map_err(|error| error.to_string())?;
    let mut imported = toml::from_str::<toml::Table>(content).map_err(|error| error.to_string())?;
    imported.remove("format");
    let blocks = toml::to_string(&imported).map_err(|error| error.to_string())?;
    Ok(append_mod_block(user_mod_downloads_content(), &blocks))
}

pub(crate) fn user_template_example_block() -> String {
    user_mod_downloads_content()
        .split("# BIO download cheat sheet")
        .next()
        .unwrap_or_default()
        .lines()
        .skip_while(|line| *line != "# [[mods]]")
        .map(|line| line.strip_prefix("# ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn user_template_cheat_sheet() -> &'static str {
    let template = user_mod_downloads_content();
    template
        .find("# BIO download cheat sheet")
        .map_or("", |start| template[start..].trim_end())
}

pub(crate) fn user_template_migrated_header() -> &'static str {
    let template = user_mod_downloads_content();
    template
        .find("format = 2")
        .map_or(template, |start| &template[..start])
        .trim()
}

pub(crate) fn source_is_weaselmods_page_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://downloads.weaselmods.net/download/")
        || lower.starts_with("http://downloads.weaselmods.net/download/")
}

pub(crate) fn source_is_morpheus_mart_page_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://www.morpheus-mart.com/")
        || lower.starts_with("http://www.morpheus-mart.com/")
        || lower.starts_with("https://morpheus-mart.com/")
        || lower.starts_with("http://morpheus-mart.com/")
}

pub(crate) fn source_is_page_archive_url(url: &str) -> bool {
    source_is_weaselmods_page_url(url) || source_is_morpheus_mart_page_url(url)
}

fn load_source_overlays_from_path(path: &Path) -> ModDownloadsOverlayLoad {
    let content = match fs::read_to_string(path) {
        Ok(value) => value,
        Err(err) => {
            return ModDownloadsOverlayLoad {
                sources: Vec::new(),
                error: Some(format!(
                    "mod downloads load failed for {}: {err}",
                    path.display()
                )),
            };
        }
    };
    load_source_overlays_from_str(&content, &path.display().to_string())
}

pub(crate) fn load_source_overlays_from_str(
    content: &str,
    origin: &str,
) -> ModDownloadsOverlayLoad {
    let parsed = match toml::from_str::<ModDownloadsFile>(content) {
        Ok(value) => value,
        Err(err) => {
            return ModDownloadsOverlayLoad {
                sources: Vec::new(),
                error: Some(format!("mod downloads parse failed for {origin}: {err}")),
            };
        }
    };
    let declaration_error = parsed.mods.iter().find_map(|entry| {
        entry.sources.iter().find_map(|variant| {
            let explicit = if variant
                .kind
                .as_deref()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("gitlab"))
            {
                variant.gitlab.as_deref()
            } else {
                variant.github.as_deref()
            };
            match (variant.repo.as_deref(), explicit) {
                (Some(repo), Some(explicit)) if repo != explicit => {
                    Some("conflicting repository declarations")
                }
                _ => None,
            }
        })
    });
    let sources = parsed
        .mods
        .into_iter()
        .flat_map(flatten_mod_overlay_entries)
        .collect::<Vec<_>>();
    let repository_error = sources.iter().find_map(|overlay| {
        if overlay.github.is_none() && overlay.gitlab.is_none() {
            return None;
        }
        let mut source = ModDownloadSource::default();
        apply_source_overlay(&mut source, overlay.clone());
        normalize_source(&mut source);
        source_repository_error(&source)
    });
    ModDownloadsOverlayLoad {
        sources: if declaration_error.is_some() {
            Vec::new()
        } else {
            sources
        },
        error: declaration_error.or(repository_error).map(|error| {
            format!("mod downloads repository validation failed for {origin}: {error}")
        }),
    }
}

pub(crate) fn overlay_tp2_key(source: &ModDownloadSourceOverlay) -> String {
    source
        .tp2
        .as_deref()
        .map_or_else(Default::default, normalize_mod_download_tp2)
}

pub(crate) fn metadata_only_overlay(source: &ModDownloadSourceOverlay) -> bool {
    let has_name = source
        .name
        .as_deref()
        .is_some_and(|name| !name.trim().is_empty());
    let no_location = source.source_id.is_none()
        && source.url.is_none()
        && source.github.is_none()
        && source.gitlab.is_none();
    no_location && (source.categories.is_some() || (has_name && !carries_source_fields(source)))
}

const fn carries_source_fields(source: &ModDownloadSourceOverlay) -> bool {
    source.aliases.is_some()
        || source.config_files.is_some()
        || source.tp2_rename.is_some()
        || source.source_label.is_some()
        || source.source_default
        || source.exact_github.is_some()
        || source.exact_gitlab.is_some()
        || source.kind.is_some()
        || source.channel.is_some()
        || source.tag.is_some()
        || source.commit.is_some()
        || source.branch.is_some()
        || source.release.is_some()
        || source.asset.is_some()
        || source.subdir_require.is_some()
        || source.pkg_windows.is_some()
        || source.pkg_linux.is_some()
        || source.pkg_macos.is_some()
}

pub(crate) fn overlay_source_key(source: &ModDownloadSourceOverlay) -> String {
    if metadata_only_overlay(source) {
        return String::new();
    }
    let tp2 = overlay_tp2_key(source);
    if tp2.is_empty() {
        return String::new();
    }
    let source_id = normalize_source_id(source.source_id.as_deref().unwrap_or("primary"));
    format!("{tp2}|{source_id}")
}

pub(crate) fn apply_source_overlay(
    target: &mut ModDownloadSource,
    overlay: ModDownloadSourceOverlay,
) {
    if let Some(categories) = overlay.categories {
        target.categories = categories;
    }
    if let Some(name) = overlay.name {
        target.name = name;
    }
    if let Some(tp2) = overlay.tp2 {
        target.tp2 = tp2;
    }
    if let Some(aliases) = overlay.aliases {
        target.aliases = aliases;
    }
    if let Some(config_files) = overlay.config_files {
        target.config_files = config_files;
    }
    if let Some(tp2_rename) = overlay.tp2_rename {
        target.tp2_rename = Some(tp2_rename);
    }
    if let Some(source_id) = overlay.source_id {
        target.source_id = source_id;
    }
    if let Some(source_label) = overlay.source_label {
        target.source_label = source_label;
    }
    if overlay.source_default {
        target.source_default = true;
    }
    if let Some(url) = overlay.url {
        target.url = url;
    }
    if overlay.gitlab.is_some() && overlay.github.is_none() {
        target.github = None;
        target.exact_github.clear();
        if overlay.kind.is_none() {
            target.kind = None;
        }
    } else if overlay.github.is_some() && overlay.gitlab.is_none() {
        target.gitlab = None;
        target.exact_gitlab.clear();
        if target.kind.as_deref() == Some("gitlab") && overlay.kind.is_none() {
            target.kind = None;
        }
    }
    if let Some(github) = overlay.github {
        target.github = Some(github);
    }
    if let Some(gitlab) = overlay.gitlab {
        target.gitlab = Some(gitlab);
    }
    if let Some(exact_github) = overlay.exact_github {
        target.exact_github = exact_github;
    }
    if let Some(exact_gitlab) = overlay.exact_gitlab {
        target.exact_gitlab = exact_gitlab;
    }
    if let Some(kind) = overlay.kind {
        target.kind = Some(kind);
    }
    if let Some(channel) = overlay.channel {
        target.channel = Some(channel);
    }
    if let Some(tag) = overlay.tag {
        target.tag = Some(tag);
    }
    if let Some(commit) = overlay.commit {
        target.commit = Some(commit);
    }
    if let Some(branch) = overlay.branch {
        target.branch = Some(branch);
    }
    if let Some(release) = overlay.release {
        target.release = Some(release);
    }
    if let Some(asset) = overlay.asset {
        target.asset = Some(asset);
    }
    if let Some(subdir_require) = overlay.subdir_require {
        target.subdir_require = Some(subdir_require);
    }
    if let Some(pkg_windows) = overlay.pkg_windows {
        target.pkg_windows = Some(pkg_windows);
    }
    if let Some(pkg_linux) = overlay.pkg_linux {
        target.pkg_linux = Some(pkg_linux);
    }
    if let Some(pkg_macos) = overlay.pkg_macos {
        target.pkg_macos = Some(pkg_macos);
    }
}

pub(crate) fn clear_other_source_defaults(
    sources: &mut BTreeMap<String, ModDownloadSource>,
    selected_key: &str,
    normalized_tp2: &str,
) {
    for (key, source) in sources {
        if key.as_str() != selected_key && source_matches_tp2(source, normalized_tp2) {
            source.source_default = false;
        }
    }
}

fn flatten_mod_overlay_entries(
    mod_overlay: ModDownloadModOverlay,
) -> Vec<ModDownloadSourceOverlay> {
    if mod_overlay.sources.is_empty() {
        let mut overlay = mod_overlay.source;
        if metadata_only_overlay(&overlay) {
            return vec![overlay];
        }
        overlay.source_default_explicit = overlay.source_default;
        if overlay.source_id.is_none() {
            overlay.source_id = Some("primary".to_string());
        }
        if overlay.source_label.is_none() {
            overlay.source_label = Some("Primary".to_string());
        }
        overlay.source_default = true;
        return vec![overlay];
    }

    let has_default = mod_overlay.sources.iter().any(|source| source.default);
    mod_overlay
        .sources
        .into_iter()
        .enumerate()
        .map(|(index, source_overlay)| {
            let source_default_explicit =
                mod_overlay.source.source_default || source_overlay.default;
            let mut overlay = mod_overlay.source.clone();
            apply_source_variant_overlay(&mut overlay, source_overlay);
            overlay.source_default_explicit = source_default_explicit;
            if overlay.source_id.is_none() {
                overlay.source_id = Some(if index == 0 {
                    "primary".to_string()
                } else {
                    format!("source-{}", index + 1)
                });
            }
            if overlay.source_label.is_none() {
                overlay.source_label = overlay.source_id.clone();
            }
            if !has_default && index == 0 {
                overlay.source_default = true;
            }
            overlay
        })
        .collect()
}

fn apply_source_variant_overlay(
    target: &mut ModDownloadSourceOverlay,
    overlay: ModDownloadSourceVariantOverlay,
) {
    let ModDownloadSourceVariantOverlay {
        id,
        label,
        default,
        aliases,
        config_files,
        tp2_rename,
        url,
        repo,
        github,
        gitlab,
        exact_github,
        exact_gitlab,
        kind,
        channel,
        tag,
        commit,
        branch,
        release,
        asset,
        subdir_require,
        pkg_windows,
        pkg_linux,
        pkg_macos,
    } = overlay;

    if let Some(id) = id {
        target.source_id = Some(id);
    }
    if let Some(label) = label {
        target.source_label = Some(label);
    }
    if default {
        target.source_default = true;
    }
    if let Some(aliases) = aliases {
        target.aliases = Some(aliases);
    }
    if let Some(config_files) = config_files {
        target.config_files = Some(config_files);
    }
    if let Some(tp2_rename) = tp2_rename {
        target.tp2_rename = Some(tp2_rename);
    }
    apply_variant_repository(target, kind.as_deref(), repo, url);
    if let Some(github) = github {
        target.github = Some(github);
    }
    if let Some(gitlab) = gitlab {
        target.gitlab = Some(gitlab);
    }
    if let Some(exact_github) = exact_github {
        target.exact_github = Some(exact_github);
    }
    if let Some(exact_gitlab) = exact_gitlab {
        target.exact_gitlab = Some(exact_gitlab);
    }
    if let Some(kind) = kind {
        target.kind = Some(kind);
    }
    if let Some(channel) = channel {
        target.channel = Some(channel);
    }
    if let Some(tag) = tag {
        target.tag = Some(tag);
    }
    if let Some(commit) = commit {
        target.commit = Some(commit);
    }
    if let Some(branch) = branch {
        target.branch = Some(branch);
    }
    if let Some(release) = release {
        target.release = Some(release);
    }
    if let Some(asset) = asset {
        target.asset = Some(asset);
    }
    if let Some(subdir_require) = subdir_require {
        target.subdir_require = Some(subdir_require);
    }
    if let Some(pkg_windows) = pkg_windows {
        target.pkg_windows = Some(pkg_windows);
    }
    if let Some(pkg_linux) = pkg_linux {
        target.pkg_linux = Some(pkg_linux);
    }
    if let Some(pkg_macos) = pkg_macos {
        target.pkg_macos = Some(pkg_macos);
    }
}

fn apply_variant_repository(
    target: &mut ModDownloadSourceOverlay,
    kind: Option<&str>,
    repo: Option<String>,
    url: Option<String>,
) {
    let has_own_url = url.is_some();
    if let Some(url) = url {
        target.url = Some(url);
    }
    if let Some(repo) = repo {
        let is_gitlab = kind
            .or(target.kind.as_deref())
            .is_some_and(|kind| kind.eq_ignore_ascii_case("gitlab"));
        let provider_changed = if is_gitlab {
            target.github.is_some()
        } else {
            target.gitlab.is_some()
        };
        let trimmed = repo.trim().to_string();
        let host = if is_gitlab {
            target.github = None;
            target.exact_github = None;
            target.gitlab = Some(repo);
            "gitlab.com"
        } else {
            target.gitlab = None;
            target.exact_gitlab = None;
            target.github = (!trimmed.is_empty()).then(|| trimmed.clone());
            "github.com"
        };
        let current_url = target.url.as_deref().unwrap_or_default().trim();
        if current_url.is_empty() || (provider_changed && !has_own_url) {
            target.url = Some(format!("https://{host}/{trimmed}"));
        }
    }
}

pub(crate) fn normalize_source(source: &mut ModDownloadSource) {
    normalize_source_identity(source);
    normalize_source_location(source);
    if normalize_source_selector_fields(source) {
        normalize_source_package_fields(source);
    }
}

fn normalize_source_identity(source: &mut ModDownloadSource) {
    source.name = source.name.trim().to_string();
    source.tp2 = source.tp2.trim().to_string();
    source.aliases = normalized_string_list(&source.aliases);
    source.aliases.dedup();
    source.config_files = normalized_string_list(&source.config_files);
    source.config_files.sort();
    source.config_files.dedup();
    source.tp2_rename = source.tp2_rename.take().and_then(|rename| {
        let from = rename.from.trim().to_string();
        let to = rename.to.trim().to_string();
        (!from.is_empty() && !to.is_empty()).then_some(ModDownloadTp2Rename { from, to })
    });
    source.source_id = source.source_id.trim().to_string();
    if source.source_id.is_empty() {
        source.source_id = "primary".to_string();
    }
    source.source_label = source.source_label.trim().to_string();
    if source.source_label.is_empty() {
        source.source_label = source.source_id.clone();
    }
}

fn normalize_source_location(source: &mut ModDownloadSource) {
    if source.gitlab.is_none() || !source.url.chars().any(char::is_control) {
        source.url = source.url.trim().to_string();
    }
    source.github = normalize_optional_string(source.github.take());
    source.kind =
        normalize_optional_string(source.kind.take()).map(|value| value.to_ascii_lowercase());
    source.gitlab = source
        .gitlab
        .take()
        .map(|value| normalize_gitlab_repository(&value).unwrap_or(value));
    source.exact_gitlab = source
        .exact_gitlab
        .iter()
        .map(|value| normalize_gitlab_repository(value).unwrap_or_else(|_| value.clone()))
        .collect();
    if let Some(primary) = source.gitlab.as_deref() {
        source
            .exact_gitlab
            .retain(|repo| !repo.eq_ignore_ascii_case(primary));
        if source.kind.is_none() {
            source.kind = Some("gitlab".to_string());
        }
        if source.url.is_empty() && normalize_gitlab_repository(primary).is_ok() {
            source.url = format!("https://gitlab.com/{primary}");
        }
    }
    source.exact_github = normalized_string_list(&source.exact_github);
    if let Some(primary) = source.github.as_deref() {
        source
            .exact_github
            .retain(|github| !github.eq_ignore_ascii_case(primary));
    }
    source.subdir_require = normalize_optional_string(source.subdir_require.take());
}

fn normalize_source_selector_fields(source: &mut ModDownloadSource) -> bool {
    source.channel = normalize_optional_string(source.channel.take());
    source.tag = normalize_optional_string(source.tag.take());
    source.commit = normalize_optional_string(source.commit.take());
    source.branch = normalize_optional_string(source.branch.take());
    source.release = normalize_optional_string(source.release.take());
    source.asset = normalize_optional_string(source.asset.take());
    if source.commit.is_some() {
        clear_commit_source_conflicts(source);
        return false;
    }
    if source.tag.is_some() {
        clear_tag_source_conflicts(source);
        return false;
    }
    if source.branch.is_some() {
        clear_branch_source_conflicts(source);
        return false;
    }
    if source.release.is_some() {
        clear_release_source_conflicts(source);
        return true;
    }
    true
}

fn clear_commit_source_conflicts(source: &mut ModDownloadSource) {
    source.channel = None;
    source.tag = None;
    source.branch = None;
    source.release = None;
    source.asset = None;
    clear_source_packages(source);
}

fn clear_tag_source_conflicts(source: &mut ModDownloadSource) {
    source.channel = None;
    source.branch = None;
    source.release = None;
    source.asset = None;
    clear_source_packages(source);
}

fn clear_branch_source_conflicts(source: &mut ModDownloadSource) {
    source.channel = None;
    source.release = None;
    source.asset = None;
    clear_source_packages(source);
}

fn clear_release_source_conflicts(source: &mut ModDownloadSource) {
    source.channel = None;
    source.tag = None;
    source.branch = None;
    source.commit = None;
}

fn clear_source_packages(source: &mut ModDownloadSource) {
    source.pkg_windows = None;
    source.pkg_linux = None;
    source.pkg_macos = None;
}

fn normalize_source_package_fields(source: &mut ModDownloadSource) {
    source.pkg_windows = normalize_optional_string(source.pkg_windows.take());
    source.pkg_linux = normalize_optional_string(source.pkg_linux.take());
    source.pkg_macos = normalize_optional_string(source.pkg_macos.take());
}

fn normalized_string_list(values: &[String]) -> Vec<String> {
    values
        .iter()
        .filter_map(|value| {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_string())
        })
        .collect()
}

fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub(crate) fn normalize_gitlab_repository(value: &str) -> Result<String, &'static str> {
    const INVALID: &str = "invalid GitLab namespace/project";
    if value
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '\\' | '?' | '#'))
    {
        return Err(INVALID);
    }
    let value = value.trim();
    let path = if let Some((scheme, location)) = value.split_once("://") {
        let (host, path) = location.split_once('/').ok_or(INVALID)?;
        if !scheme.eq_ignore_ascii_case("https") || !host.eq_ignore_ascii_case("gitlab.com") {
            return Err(INVALID);
        }
        path.strip_suffix('/').unwrap_or(path)
    } else {
        value
    };
    let mut parts = path
        .split('/')
        .map(decode_repository_segment)
        .collect::<Option<Vec<_>>>()
        .ok_or(INVALID)?;
    let last = parts.last_mut().ok_or(INVALID)?;
    if let Some(project) = last.strip_suffix(".git") {
        *last = project.to_string();
    }
    if parts.len() < 2
        || parts.iter().any(|part| {
            part.is_empty()
                || matches!(part.as_str(), "." | "..")
                || !part
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        })
    {
        return Err(INVALID);
    }
    Ok(parts.join("/"))
}

fn decode_repository_segment(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'%' {
            let high = repository_hex_digit(*bytes.get(index + 1)?)?;
            let low = repository_hex_digit(*bytes.get(index + 2)?)?;
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(byte);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

const fn repository_hex_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn is_gitlab_repository_url(value: &str) -> bool {
    value.contains("://")
        && ureq::get(value)
            .request_url()
            .is_ok_and(|url| url.as_url().host_str() == Some("gitlab.com"))
}

fn source_repository_error(source: &ModDownloadSource) -> Option<&'static str> {
    match (source.github.as_deref(), source.gitlab.as_deref()) {
        (Some(_), Some(_)) => Some("conflicting GitHub and GitLab repositories"),
        (None, Some(repo)) => {
            if source.kind.as_deref().is_some_and(|kind| kind != "gitlab")
                || !source.exact_github.is_empty()
            {
                return Some("conflicting GitLab provider fields");
            }
            if normalize_gitlab_repository(repo).is_err()
                || (!source.url.is_empty() && normalize_gitlab_repository(&source.url).is_err())
                || source
                    .exact_gitlab
                    .iter()
                    .any(|repo| normalize_gitlab_repository(repo).is_err())
            {
                return Some("invalid GitLab repository location");
            }
            None
        }
        (Some(repo), None) => (source.kind.as_deref() == Some("gitlab")
            || !source.exact_gitlab.is_empty()
            || is_gitlab_repository_url(repo)
            || is_gitlab_repository_url(&source.url))
        .then_some("conflicting GitHub provider fields"),
        (None, None) => (source.kind.as_deref() == Some("gitlab")
            || !source.exact_gitlab.is_empty())
        .then_some("GitLab source is missing its repository"),
    }
}

pub(crate) fn source_is_valid(source: &ModDownloadSource) -> bool {
    !normalize_mod_download_tp2(&source.tp2).is_empty()
        && !source.url.is_empty()
        && source_repository_error(source).is_none()
}

pub(crate) fn normalize_source_id(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

pub(crate) fn sort_sources(sources: &mut [ModDownloadSource]) {
    sources.sort_by(|left, right| {
        normalize_mod_download_tp2(&left.tp2)
            .cmp(&normalize_mod_download_tp2(&right.tp2))
            .then_with(|| right.source_default.cmp(&left.source_default))
            .then_with(|| left.source_label.cmp(&right.source_label))
            .then_with(|| left.source_id.cmp(&right.source_id))
    });
}

pub(crate) fn merge_load_errors(left: Option<String>, right: Option<String>) -> Option<String> {
    match (left, right) {
        (Some(left), Some(right)) => Some(format!("{left} | {right}")),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_source_from_a_file_without_mods_keeps_the_file() {
        let content = "format = 2
names.cdtweaks = \"My Tweaks\"
";
        assert_eq!(
            remove_source_block(content, "cdtweaks", "primary", None),
            content
        );
    }

    fn argent77_source() -> ModDownloadSource {
        ModDownloadSource {
            name: "Improved Archer".to_string(),
            tp2: "a7-improvedarcher".to_string(),
            source_id: "argent77".to_string(),
            source_label: "Argent77".to_string(),
            url: "https://github.com/Argent77/A7-ImprovedArcher".to_string(),
            github: Some("Argent77/A7-ImprovedArcher".to_string()),
            pkg_windows: Some("wzp,zip".to_string()),
            pkg_linux: Some("lin,zip".to_string()),
            pkg_macos: Some("mac,zip".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn complete_source_block_includes_every_field_and_indented_shape() {
        let block = complete_source_block(&argent77_source());

        assert_eq!(
            block,
            "  [[mods.sources]]\n  id = \"argent77\"\n  label = \"Argent77\"\n  type = \"github\"\n  url = \"https://github.com/Argent77/A7-ImprovedArcher\"\n  repo = \"Argent77/A7-ImprovedArcher\"\n  exact_github = []\n  commit = \"\"\n  tag = \"\"\n  branch = \"\"\n  release = \"\"\n  channel = \"\"\n  asset = \"\"\n  subdir_require = \"\"\n  aliases = []\n  config_files = []\n  pkg_windows = \"wzp,zip\"\n  pkg_linux = \"lin,zip\"\n  pkg_macos = \"mac,zip\"\n  default = false"
        );
    }

    #[test]
    fn complete_block_writes_exact_github_as_array() {
        let source = ModDownloadSource {
            name: "Fork Picker".to_string(),
            tp2: "forkpicker".to_string(),
            source_id: "main".to_string(),
            source_label: "Main".to_string(),
            url: "https://github.com/A/B".to_string(),
            github: Some("A/B".to_string()),
            exact_github: vec!["A/B".to_string(), "C/D".to_string()],
            ..Default::default()
        };
        let block = complete_source_block(&source);

        assert!(
            block.contains("exact_github = [\"A/B\", \"C/D\"]"),
            "exact_github must be a TOML array, not repeated string lines; got:\n{block}"
        );
        let mod_block = format!(
            "{}\n\n{block}\n",
            template_mod_header(&source.tp2, &source.name)
        );
        toml::from_str::<ModDownloadsFile>(&mod_block)
            .expect("exact_github as an array must parse");
    }

    #[test]
    fn complete_block_round_trips() {
        let sources = [
            ModDownloadSource {
                name: "GitHub Mod".to_string(),
                tp2: "githubmod".to_string(),
                source_id: "argent77".to_string(),
                source_label: "Argent77".to_string(),
                url: "https://github.com/Argent77/GitHubMod".to_string(),
                github: Some("Argent77/GitHubMod".to_string()),
                kind: Some("github".to_string()),
                exact_github: vec!["Fork/GitHubMod".to_string()],
                release: Some("v1.2.3".to_string()),
                asset: Some("GitHubMod-v1.2.3.zip".to_string()),
                aliases: vec!["oldname".to_string()],
                config_files: vec!["mod.ini".to_string()],
                tp2_rename: Some(ModDownloadTp2Rename {
                    from: "setup-old.tp2".to_string(),
                    to: "githubmod.tp2".to_string(),
                }),
                pkg_windows: Some("wzp,zip".to_string()),
                pkg_linux: Some("lin,zip".to_string()),
                pkg_macos: Some("mac,zip".to_string()),
                source_default: true,
                ..Default::default()
            },
            ModDownloadSource {
                name: "URL Mod".to_string(),
                tp2: "urlmod".to_string(),
                source_id: "direct".to_string(),
                source_label: "Direct".to_string(),
                url: "https://example.com/urlmod.zip".to_string(),
                kind: Some("url".to_string()),
                subdir_require: Some("v2".to_string()),
                source_default: true,
                ..Default::default()
            },
            ModDownloadSource {
                name: "Page Mod".to_string(),
                tp2: "pagemod".to_string(),
                source_id: "weaselmods".to_string(),
                source_label: "Weasel Mods".to_string(),
                url: "https://downloads.weaselmods.net/download/pagemod".to_string(),
                kind: Some("page".to_string()),
                release: Some("v1.1".to_string()),
                asset: Some("PageMod-v1.1.zip".to_string()),
                source_default: true,
                ..Default::default()
            },
        ];

        for source in sources {
            let block = complete_source_block(&source);
            let mod_block = format!(
                "{}\n\n{block}\n",
                template_mod_header(&source.tp2, &source.name)
            );
            let parsed = toml::from_str::<ModDownloadsFile>(&mod_block)
                .unwrap_or_else(|err| panic!("round-trip parse failed for {}: {err}", source.tp2));
            let overlay =
                flatten_mod_overlay_entries(parsed.mods.into_iter().next().expect("one mod block"))
                    .into_iter()
                    .next()
                    .expect("one source overlay");
            let mut round_tripped = ModDownloadSource::default();
            apply_source_overlay(&mut round_tripped, overlay);
            normalize_source(&mut round_tripped);

            assert_eq!(round_tripped.name, source.name);
            assert_eq!(round_tripped.tp2, source.tp2);
            assert_eq!(round_tripped.source_id, source.source_id);
            assert_eq!(round_tripped.source_label, source.source_label);
            assert_eq!(round_tripped.url, source.url);
            assert_eq!(round_tripped.github, source.github);
            assert_eq!(round_tripped.kind, source.kind);
            assert_eq!(round_tripped.exact_github, source.exact_github);
            assert_eq!(round_tripped.commit, source.commit);
            assert_eq!(round_tripped.tag, source.tag);
            assert_eq!(round_tripped.branch, source.branch);
            assert_eq!(round_tripped.release, source.release);
            assert_eq!(round_tripped.channel, source.channel);
            assert_eq!(round_tripped.asset, source.asset);
            assert_eq!(round_tripped.subdir_require, source.subdir_require);
            assert_eq!(round_tripped.aliases, source.aliases);
            assert_eq!(round_tripped.config_files, source.config_files);
            assert_eq!(
                round_tripped.tp2_rename.is_some(),
                source.tp2_rename.is_some()
            );
            assert_eq!(round_tripped.pkg_windows, source.pkg_windows);
            assert_eq!(round_tripped.pkg_linux, source.pkg_linux);
            assert_eq!(round_tripped.pkg_macos, source.pkg_macos);
            assert_eq!(round_tripped.source_default, source.source_default);
        }
    }

    #[test]
    fn template_example_block_is_complete() {
        let template = user_mod_downloads_content();
        let parsed = toml::from_str::<ModDownloadsFile>(template).expect("template parses");
        assert!(parsed.mods.is_empty());
        let example_start = template
            .find("# [[mods]]")
            .expect("commented example mod block");
        let example_end = template
            .find("# BIO download cheat sheet")
            .expect("example block ends before the cheat sheet");
        let example = template[example_start..example_end]
            .lines()
            .map(|line| {
                if line.is_empty() {
                    ""
                } else {
                    line.strip_prefix("# ")
                        .expect("every example line is commented")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let parsed: toml::Table = toml::from_str(&example).unwrap();
        let parent = &parsed["mods"][0];
        assert_eq!(parent["tp2"].as_str(), Some("examplemod"));
        assert_eq!(parent["aliases"].as_array().unwrap().as_slice(), []);
        assert_eq!(parent["config_files"].as_array().unwrap().as_slice(), []);
        let source = parent["sources"][0].as_table().unwrap();
        for key in [
            "id",
            "label",
            "type",
            "url",
            "repo",
            "exact_github",
            "commit",
            "tag",
            "branch",
            "release",
            "channel",
            "asset",
            "subdir_require",
            "default",
        ] {
            assert!(source.contains_key(key), "missing full-schema field {key}");
        }
        assert!(!source.contains_key("aliases"));
        assert!(!source.contains_key("config_files"));
        assert_eq!(source["pkg_windows"].as_str(), Some("wzp,rar,7z,zip"));
        assert_eq!(source["pkg_linux"].as_str(), Some("lin,rar,7z,zip"));
        assert_eq!(source["pkg_macos"].as_str(), Some("mac,rar,7z,zip"));
    }

    #[test]
    fn higher_layer_block_replaces_lower_whole() {
        let default_text = "[[mods]]\nname = \"Test\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/A/B\"\n  repo = \"A/B\"\n  aliases = [\"oldname\"]\n";
        let user_text = "[[mods]]\nname = \"Test\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/A/Fork\"\n  repo = \"A/Fork\"\n";

        let load = load_mod_download_sources_from_texts(default_text, user_text, "");
        let source = load.resolve_source("testmod", None).expect("resolves");

        assert!(
            source.aliases.is_empty(),
            "a higher block must replace the lower block whole, not merge its aliases in"
        );
        assert_eq!(source.url, "https://github.com/A/Fork");
    }

    #[test]
    fn modlist_block_wins_whole_for_config_files() {
        let default_text = "[[mods]]\nname = \"Test\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/A/B\"\n  repo = \"A/B\"\n  config_files = [\"a.ini\"]\n";
        let modlist_text = "[[mods]]\nname = \"Test\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/Me/B\"\n  repo = \"Me/B\"\n";

        let load = load_mod_download_sources_from_texts(default_text, "", modlist_text);
        let source = load
            .resolve_source("testmod", Some("main"))
            .expect("resolves");

        assert_eq!(source.url, "https://github.com/Me/B");
        assert_eq!(source.config_files.len(), 0);
    }

    #[test]
    fn empty_config_files_writes_an_empty_list() {
        let block = complete_source_block(&argent77_source());

        assert!(
            block.lines().any(|line| line.trim() == "config_files = []"),
            "an empty config_files list must still be written; got:\n{block}"
        );
    }

    #[test]
    fn missing_line_means_blank() {
        let default_text = "[[mods]]\nname = \"Test\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/A/B\"\n  repo = \"A/B\"\n  channel = \"preonly\"\n  subdir_require = \"v2\"\n  pkg_windows = \"win.zip\"\n";
        let modlist_text = "[[mods]]\nname = \"Test\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/A/B\"\n  repo = \"A/B\"\n  commit = \"deadbeef\"\n";

        let load = load_mod_download_sources_from_texts(default_text, "", modlist_text);
        let source = load.resolve_source("testmod", None).expect("resolves");

        assert_eq!(source.commit.as_deref(), Some("deadbeef"));
        assert!(
            source.pkg_windows.is_none(),
            "a missing pkg_windows line means blank"
        );
        assert!(
            source.channel.is_none(),
            "a missing channel line means blank"
        );
        assert!(
            source.subdir_require.is_none(),
            "a missing subdir_require line means blank"
        );
    }

    #[test]
    fn blank_repo_clears_github() {
        let overlay = ModDownloadSourceVariantOverlay {
            repo: Some(String::new()),
            ..Default::default()
        };
        let mut target = ModDownloadSourceOverlay {
            github: Some("Owner/Repo".to_string()),
            ..Default::default()
        };

        apply_source_variant_overlay(&mut target, overlay);

        assert!(
            target.github.is_none(),
            "a blank repo line must clear github, not leave it inherited"
        );
    }

    #[test]
    fn release_beats_channel_and_keeps_asset_and_packages() {
        let mut source = ModDownloadSource {
            channel: Some("preonly".to_string()),
            release: Some("  v35.17  ".to_string()),
            asset: Some("win-stratagems-v35.17.exe".to_string()),
            pkg_windows: Some("wzp,zip".to_string()),
            ..Default::default()
        };

        normalize_source(&mut source);

        assert!(source.channel.is_none(), "release must beat channel");
        assert_eq!(source.release.as_deref(), Some("v35.17"));
        assert_eq!(
            source.asset.as_deref(),
            Some("win-stratagems-v35.17.exe"),
            "release keeps asset"
        );
        assert_eq!(
            source.pkg_windows.as_deref(),
            Some("wzp,zip"),
            "release keeps the package lines"
        );
    }

    #[test]
    fn tag_clears_release() {
        let mut source = ModDownloadSource {
            tag: Some("v1.1".to_string()),
            release: Some("v1.2".to_string()),
            ..Default::default()
        };

        normalize_source(&mut source);

        assert_eq!(source.tag.as_deref(), Some("v1.1"));
        assert!(source.release.is_none(), "tag must clear release");
    }

    #[test]
    fn declared_tp2_names_lead_with_the_block_tp2_and_drop_blanks() {
        let source = ModDownloadSource {
            tp2: " d0questpack ".to_string(),
            aliases: vec!["questpack".to_string(), "  ".to_string()],
            ..Default::default()
        };
        assert_eq!(
            source.declared_tp2_names(),
            vec!["d0questpack".to_string(), "questpack".to_string()]
        );
    }

    #[test]
    fn every_embedded_default_block_type_matches_its_url_shape() {
        let load = load_source_overlays_from_str(default_mod_downloads_content(), "default");
        for overlay in load.sources {
            let mut source = ModDownloadSource::default();
            apply_source_overlay(&mut source, overlay);
            normalize_source(&mut source);
            if !source_is_valid(&source) {
                continue;
            }
            let expected = if source.github.is_some() {
                "github"
            } else if source.gitlab.is_some() {
                "gitlab"
            } else if source_is_page_archive_url(&source.url) {
                "page"
            } else {
                "url"
            };
            assert_eq!(
                source.kind.as_deref(),
                Some(expected),
                "{} ({}) declares a type that does not match its url shape",
                source.tp2,
                source.source_id
            );
        }
    }

    #[test]
    fn embedded_defaults_have_no_retired_channel_words() {
        let load = load_source_overlays_from_str(default_mod_downloads_content(), "default");
        for overlay in &load.sources {
            let Some(channel) = overlay.channel.as_deref() else {
                continue;
            };
            let normalized = channel.trim().to_ascii_lowercase();
            assert!(
                matches!(
                    normalized.as_str(),
                    "" | "pre-release" | "preonly" | "master" | "ifeellucky"
                ),
                "{:?} uses unsupported channel {channel:?}",
                overlay.tp2
            );
        }
    }

    struct AmbientGuard(Option<PathBuf>);

    impl AmbientGuard {
        fn acquire() -> Self {
            Self(active_modlist_dir())
        }
    }

    impl Drop for AmbientGuard {
        fn drop(&mut self) {
            set_active_modlist_dir(self.0.take());
        }
    }

    struct ConfigDirGuard(PathBuf);

    impl ConfigDirGuard {
        fn new(label: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "bio_mod_downloads_config_dir_test_{}_{}_{label}",
                std::process::id(),
                id
            ));
            let guard = Self(path);
            std::fs::create_dir_all(&guard.0).unwrap();
            crate::platform_defaults::set_config_dir_override(Some(guard.0.clone()));
            guard
        }
    }

    impl Drop for ConfigDirGuard {
        fn drop(&mut self) {
            crate::platform_defaults::clear_config_dir_override_if(&self.0);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn unique_tmp_dir(label: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "bio_pmd_test_{}_{}_{label}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn write_toml_source(dir: &std::path::Path, tag: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("mod_downloads_user.toml");
        std::fs::write(
            &path,
            format!(
                "[[mods]]\nname = \"TestMod\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/Test/Mod\"\n  repo = \"Test/Mod\"\n  tag = \"{tag}\"\n"
            ),
        )
        .unwrap();
        path
    }

    #[test]
    fn promotion_new_modlist_source_files_include_the_whole_starter_once() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient = AmbientGuard::acquire();
        let root = ConfigDirGuard::new("promotion_template");
        let template = user_mod_downloads_content().replace("\r\n", "\n");
        let bare = "format = 2\n\n# preserve existing bare header\n";
        for existing in [false, true] {
            let path = root
                .0
                .join(format!("modlists/{existing}/mod_downloads_user.toml"));
            if existing {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, bare).unwrap();
            }
            set_active_modlist_dir(Some(path.parent().unwrap().to_path_buf()));
            for tp2 in ["bio-template-first", "bio-template-second"] {
                let source = ModDownloadSource {
                    tp2: tp2.to_string(),
                    name: format!("Named {tp2}"),
                    source_id: "main".to_string(),
                    source_label: "Main".to_string(),
                    kind: Some("url".to_string()),
                    url: format!("https://example.invalid/{tp2}.zip"),
                    ..ModDownloadSource::default()
                };
                save_user_mod_download_source_block(
                    tp2,
                    "Main",
                    "main",
                    false,
                    &format!(
                        "{}\n\n{}",
                        mod_header_with_categories(tp2, &source.name, &[]),
                        complete_source_block(&source)
                    ),
                    Some(&path),
                )
                .unwrap();
                let saved = std::fs::read_to_string(&path)
                    .unwrap()
                    .replace("\r\n", "\n");
                assert!(saved.starts_with(if existing { bare } else { &template }));
                assert_eq!(
                    saved.matches("# BIO download cheat sheet").count(),
                    usize::from(!existing)
                );
                let parsed: ModDownloadsFile = toml::from_str(&saved).unwrap();
                assert_eq!(parsed.format, Some(2));
                assert!(
                    parsed
                        .mods
                        .iter()
                        .all(|entry| entry.source.tp2.as_deref() != Some("examplemod"))
                );
            }
            let parsed: toml::Value =
                toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(parsed["mods"].as_array().unwrap().len(), 2);
        }
    }

    #[test]
    fn promotion_clearing_a_missing_modlist_source_does_not_create_a_template() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ambient = AmbientGuard::acquire();
        let root = ConfigDirGuard::new("promotion_clear_missing");
        let path = root.0.join("modlists/missing/mod_downloads_user.toml");
        save_user_mod_download_source_block("bio-missing", "Main", "main", false, "", Some(&path))
            .unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn promotion_download_fixture_cleans_roots_and_restores_config_after_unwind() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_config = crate::platform_defaults::app_config_dir();
        for unwind in [false, true] {
            let path = std::cell::RefCell::new(None);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let root = ConfigDirGuard::new("promotion_download_unwind");
                *path.borrow_mut() = Some(root.0.clone());
                std::fs::write(root.0.join("partial-output"), "fixture").unwrap();
                assert!(!unwind, "controlled download fixture unwind");
            }));
            assert_eq!(result.is_err(), unwind);
            assert!(!path.into_inner().unwrap().exists());
            assert_eq!(crate::platform_defaults::app_config_dir(), previous_config);
        }
    }

    #[test]
    fn ambient_unset_loader_matches_two_tier() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();
        set_active_modlist_dir(None);

        let two_tier = load_two_tier_sources();
        let three_tier = load_mod_download_sources();

        assert_eq!(
            two_tier.sources.len(),
            three_tier.sources.len(),
            "ambient unset: load_mod_download_sources must equal load_two_tier_sources"
        );
    }

    #[test]
    fn ambient_set_but_file_absent_is_inert() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();

        let nonexistent = unique_tmp_dir("absent");
        set_active_modlist_dir(Some(nonexistent));

        let two_tier = load_two_tier_sources();
        let three_tier = load_mod_download_sources();

        assert_eq!(
            two_tier.sources.len(),
            three_tier.sources.len(),
            "ambient set to nonexistent dir: loader must equal two-tier result"
        );
    }

    #[test]
    fn two_tier_seed_equals_three_tier_when_ambient_unset() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();
        set_active_modlist_dir(None);

        let two = load_two_tier_sources();
        let three = load_mod_download_sources();

        assert_eq!(
            two.sources.len(),
            three.sources.len(),
            "extraction is behavior-neutral when ambient is unset"
        );
    }

    #[test]
    fn writer_per_modlist_path_isolates() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();
        let _config_guard = ConfigDirGuard::new("writer_isolates");
        set_active_modlist_dir(None);

        let tmp_global_dir = unique_tmp_dir("global");
        let tmp_per_dir = unique_tmp_dir("per");
        std::fs::create_dir_all(&tmp_global_dir).unwrap();
        std::fs::create_dir_all(&tmp_per_dir).unwrap();

        let global_path = tmp_global_dir.join("mod_downloads_user.toml");
        let per_path = tmp_per_dir.join("mod_downloads_user.toml");

        std::fs::write(&global_path, "# global sentinel\n").unwrap();

        let source_block = "  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/A/B\"\n  repo = \"A/B\"";
        let result = save_user_mod_download_source_block(
            "testmod",
            "TestMod",
            "main",
            false,
            source_block,
            Some(&per_path),
        );
        drop(result);

        let global_content = std::fs::read_to_string(&global_path).unwrap();
        assert_eq!(
            global_content, "# global sentinel\n",
            "global file must be byte-unchanged when writing to per-modlist path"
        );

        let _ = std::fs::remove_dir_all(&tmp_global_dir);
        let _ = std::fs::remove_dir_all(&tmp_per_dir);
    }

    #[test]
    fn global_seed_ignores_per_modlist_pin() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();

        let tmp_dir = unique_tmp_dir("seed");
        write_toml_source(&tmp_dir, "v16");
        set_active_modlist_dir(Some(tmp_dir.clone()));

        let two_tier = load_two_tier_sources();
        let three_tier = load_mod_download_sources();

        let two_tier_testmod_tag = two_tier
            .sources
            .iter()
            .find(|s| s.tp2 == "testmod")
            .and_then(|s| s.tag.clone());
        let three_tier_testmod_tag = three_tier
            .sources
            .iter()
            .find(|s| s.tp2 == "testmod")
            .and_then(|s| s.tag.clone());

        if three_tier_testmod_tag.as_deref() == Some("v16") {
            assert_ne!(
                two_tier_testmod_tag.as_deref(),
                Some("v16"),
                "GlobalDefault seed must NOT show the per-modlist pin"
            );
        }

        set_active_modlist_dir(None);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    fn overlay_with_branch(branch: &str) -> ModDownloadSourceOverlay {
        ModDownloadSourceOverlay {
            tp2: Some("testmod".to_string()),
            source_id: Some("main".to_string()),
            branch: Some(branch.to_string()),
            ..Default::default()
        }
    }

    fn overlay_with_tag(tag: &str) -> ModDownloadSourceOverlay {
        ModDownloadSourceOverlay {
            tp2: Some("testmod".to_string()),
            source_id: Some("main".to_string()),
            tag: Some(tag.to_string()),
            ..Default::default()
        }
    }

    fn overlay_with_no_selector() -> ModDownloadSourceOverlay {
        ModDownloadSourceOverlay {
            tp2: Some("testmod".to_string()),
            source_id: Some("main".to_string()),
            url: Some("https://github.com/Test/Fork".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn per_modlist_branch_replaces_global_tag() {
        let mut source = ModDownloadSource::default();
        apply_source_overlay(&mut source, overlay_with_branch("master"));
        normalize_source(&mut source);

        assert_eq!(
            source.branch.as_deref(),
            Some("master"),
            "per-modlist branch=master must win"
        );
        assert!(
            source.tag.is_none(),
            "no tag survives a whole-block replace"
        );
        assert!(source.commit.is_none(), "commit must remain clear");
    }

    #[test]
    fn per_modlist_tag_replaces_global_commit() {
        let mut source = ModDownloadSource::default();
        apply_source_overlay(&mut source, overlay_with_tag("v1.0.0"));
        normalize_source(&mut source);

        assert_eq!(
            source.tag.as_deref(),
            Some("v1.0.0"),
            "per-modlist tag=v1.0.0 must win"
        );
        assert!(
            source.commit.is_none(),
            "no commit survives a whole-block replace"
        );
        assert!(source.branch.is_none(), "branch must remain clear");
    }

    #[test]
    fn per_modlist_tag_replaces_global_channel() {
        let mut source = ModDownloadSource::default();
        apply_source_overlay(&mut source, overlay_with_tag("v1.2.0"));
        normalize_source(&mut source);

        assert_eq!(
            source.tag.as_deref(),
            Some("v1.2.0"),
            "per-modlist tag=v1.2.0 must win"
        );
        assert!(
            source.channel.is_none(),
            "no channel survives a whole-block replace"
        );
        assert!(source.branch.is_none(), "branch must remain clear");
        assert!(source.commit.is_none(), "commit must remain clear");
    }

    #[test]
    fn per_modlist_overlay_without_selector_leaves_selector_blank() {
        let mut source = ModDownloadSource::default();
        apply_source_overlay(&mut source, overlay_with_no_selector());
        normalize_source(&mut source);

        assert!(
            source.tag.is_none(),
            "a whole-block replace never inherits a lower tier's tag"
        );
        assert_eq!(
            source.url, "https://github.com/Test/Fork",
            "the field the per-modlist overlay does list must still apply"
        );
    }

    fn write_toml_source_branch(dir: &std::path::Path, branch: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("mod_downloads_user.toml");
        std::fs::write(
            &path,
            format!(
                "[[mods]]\nname = \"TestMod\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/Test/Mod\"\n  repo = \"Test/Mod\"\n  branch = \"{branch}\"\n"
            ),
        )
        .unwrap();
        path
    }

    #[test]
    fn ambient_unset_resolution_unchanged_by_selector_fix() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();
        set_active_modlist_dir(None);

        let two_tier = load_two_tier_sources();
        let three_tier = load_mod_download_sources();

        assert_eq!(
            two_tier.sources.len(),
            three_tier.sources.len(),
            "ambient unset: three-tier result must equal two-tier result"
        );
    }

    #[test]
    fn per_modlist_branch_pin_applied_via_ambient() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();

        let tmp_dir = unique_tmp_dir("branch_pin");
        write_toml_source_branch(&tmp_dir, "next");
        set_active_modlist_dir(Some(tmp_dir.clone()));

        let three_tier = load_mod_download_sources();
        let resolved = three_tier.sources.iter().find(|s| s.tp2 == "testmod");

        if let Some(source) = resolved {
            assert_eq!(
                source.branch.as_deref(),
                Some("next"),
                "per-modlist branch=next must be the resolved selector"
            );
            assert!(
                source.tag.is_none(),
                "no tag must remain when per-modlist pins branch=next"
            );
            assert!(
                source.commit.is_none(),
                "no commit must remain when per-modlist pins branch=next"
            );
        }

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    fn doubled_toml() -> String {
        concat!(
            "[[mods]]\nname = \"cdtweaks\"\ntp2 = \"cdtweaks\"\n\n",
            "  [[mods.sources]]\n  id = \"github\"\n  label = \"GitHub\"\n",
            "  type = \"github\"\n  url = \"https://github.com/Gibberlings3/cdtweaks\"\n",
            "  repo = \"Gibberlings3/cdtweaks\"\n  commit = \"abc123\"\n\n",
            "[[mods]]\nname = \"cdtweaks\"\ntp2 = \"cdtweaks\"\n\n",
            "  [[mods.sources]]\n  id = \"github\"\n  label = \"GitHub\"\n",
            "  type = \"github\"\n  url = \"https://github.com/Gibberlings3/cdtweaks\"\n",
            "  repo = \"Gibberlings3/cdtweaks\"\n  branch = \"master\"\n",
        )
        .to_string()
    }

    fn count_mod_blocks_for_tp2(content: &str, tp2: &str) -> usize {
        let target = normalize_mod_download_tp2(tp2);
        mod_block_ranges(content)
            .iter()
            .filter(|(start, end)| block_tp2_matches(&content[*start..*end], &target))
            .count()
    }

    #[test]
    fn save_preserves_duplicate_parents_and_replaces_last_effective_source() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();
        let config_guard = ConfigDirGuard::new("save_dedup_replace");

        let tmp_dir = config_guard.0.join("list");
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let tmp_path = tmp_dir.join("mod_downloads_user.toml");
        std::fs::write(&tmp_path, doubled_toml()).unwrap();

        let new_source = "  [[mods.sources]]\n  id = \"github\"\n  label = \"GitHub\"\n  type = \"github\"\n  url = \"https://github.com/Gibberlings3/cdtweaks\"\n  repo = \"Gibberlings3/cdtweaks\"\n  commit = \"newcommit999\"";
        let result = save_user_mod_download_source_block(
            "cdtweaks",
            "cdtweaks",
            "github",
            false,
            new_source,
            Some(&tmp_path),
        );
        assert!(result.is_ok(), "save must succeed: {:?}", result.err());

        let saved = std::fs::read_to_string(&tmp_path).unwrap();

        assert_eq!(
            count_mod_blocks_for_tp2(&saved, "cdtweaks"),
            2,
            "save must preserve duplicate parents; got:\n{saved}"
        );
        assert!(
            saved.contains("newcommit999"),
            "new commit pin must be present; got:\n{saved}"
        );
        assert!(
            !saved.contains("branch = \"master\""),
            "stale branch=master duplicate must be gone; got:\n{saved}"
        );
        assert!(
            saved.contains("commit = \"abc123\""),
            "untouched earlier source pin must remain; got:\n{saved}"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn save_dedup_remove_heals_doubled_file() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();
        let _config_guard = ConfigDirGuard::new("save_dedup_remove");

        let tmp_dir = unique_tmp_dir("save_dedup_remove");
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let tmp_path = tmp_dir.join("mod_downloads_user.toml");
        std::fs::write(&tmp_path, doubled_toml()).unwrap();

        let result = save_user_mod_download_source_block(
            "cdtweaks",
            "cdtweaks",
            "github",
            false,
            "",
            Some(&tmp_path),
        );
        assert!(result.is_ok(), "removal must succeed: {:?}", result.err());

        let saved = std::fs::read_to_string(&tmp_path).unwrap();

        assert_eq!(
            count_mod_blocks_for_tp2(&saved, "cdtweaks"),
            0,
            "removal must excise all duplicate blocks; got:\n{saved}"
        );
        assert!(
            !saved.contains("[[mods.sources]]"),
            "removal must excise every duplicate source; got:\n{saved}"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn save_preserves_duplicate_and_unrelated_parents() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();
        let config_guard = ConfigDirGuard::new("save_dedup_others");

        let tmp_dir = config_guard.0.join("list");
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let tmp_path = tmp_dir.join("mod_downloads_user.toml");

        let content = concat!(
            "[[mods]]\nname = \"othermod\"\ntp2 = \"othermod\"\n\n",
            "  [[mods.sources]]\n  id = \"other\"\n  label = \"Other\"\n",
            "  type = \"github\"\n  url = \"https://github.com/X/Other\"\n",
            "  repo = \"X/Other\"\n  tag = \"v5\"\n\n",
            "[[mods]]\nname = \"cdtweaks\"\ntp2 = \"cdtweaks\"\n\n",
            "  [[mods.sources]]\n  id = \"github\"\n  label = \"GitHub\"\n",
            "  type = \"github\"\n  url = \"https://github.com/Gibberlings3/cdtweaks\"\n",
            "  repo = \"Gibberlings3/cdtweaks\"\n  commit = \"abc123\"\n\n",
            "[[mods]]\nname = \"cdtweaks\"\ntp2 = \"cdtweaks\"\n\n",
            "  [[mods.sources]]\n  id = \"github\"\n  label = \"GitHub\"\n",
            "  type = \"github\"\n  url = \"https://github.com/Gibberlings3/cdtweaks\"\n",
            "  repo = \"Gibberlings3/cdtweaks\"\n  branch = \"master\"\n",
        );
        std::fs::write(&tmp_path, content).unwrap();

        let new_source = "  [[mods.sources]]\n  id = \"github\"\n  label = \"GitHub\"\n  type = \"github\"\n  url = \"https://github.com/Gibberlings3/cdtweaks\"\n  repo = \"Gibberlings3/cdtweaks\"\n  tag = \"v18\"";
        let result = save_user_mod_download_source_block(
            "cdtweaks",
            "cdtweaks",
            "github",
            false,
            new_source,
            Some(&tmp_path),
        );
        assert!(result.is_ok(), "save must succeed: {:?}", result.err());

        let saved = std::fs::read_to_string(&tmp_path).unwrap();

        assert_eq!(
            count_mod_blocks_for_tp2(&saved, "cdtweaks"),
            2,
            "cdtweaks duplicate parents must both remain; got:\n{saved}"
        );
        assert!(
            saved.contains("tag = \"v18\""),
            "new tag pin must be present; got:\n{saved}"
        );
        assert!(saved.contains("commit = \"abc123\""));
        let loaded = load_mod_download_sources_from_texts("", &saved, "");
        assert_eq!(
            loaded
                .resolve_source("cdtweaks", Some("github"))
                .unwrap()
                .tag
                .as_deref(),
            Some("v18")
        );

        assert_eq!(
            count_mod_blocks_for_tp2(&saved, "othermod"),
            1,
            "othermod block must be preserved; got:\n{saved}"
        );
        assert!(
            saved.contains("tag = \"v5\""),
            "othermod v5 tag must be intact; got:\n{saved}"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn save_dedup_clean_file_unchanged_behavior() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _guard = AmbientGuard::acquire();
        let _config_guard = ConfigDirGuard::new("save_dedup_clean");

        let tmp_dir = unique_tmp_dir("save_dedup_clean");
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let tmp_path = tmp_dir.join("mod_downloads_user.toml");

        let single = concat!(
            "[[mods]]\nname = \"testmod\"\ntp2 = \"testmod\"\n\n",
            "  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n",
            "  type = \"github\"\n  url = \"https://github.com/T/M\"\n",
            "  repo = \"T/M\"\n  tag = \"v1\"\n",
        );
        std::fs::write(&tmp_path, single).unwrap();

        let new_source = "  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/T/M\"\n  repo = \"T/M\"\n  tag = \"v2\"";
        let result = save_user_mod_download_source_block(
            "testmod",
            "testmod",
            "main",
            false,
            new_source,
            Some(&tmp_path),
        );
        assert!(
            result.is_ok(),
            "clean-file save must succeed: {:?}",
            result.err()
        );

        let saved = std::fs::read_to_string(&tmp_path).unwrap();

        assert_eq!(
            count_mod_blocks_for_tp2(&saved, "testmod"),
            1,
            "clean file must still have exactly one block; got:\n{saved}"
        );
        assert!(
            saved.contains("tag = \"v2\""),
            "new tag v2 must be present; got:\n{saved}"
        );
        assert!(
            !saved.contains("tag = \"v1\""),
            "old tag v1 must be replaced; got:\n{saved}"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    fn overlay_source_toml(tp2: &str, source_id: &str, url: &str) -> String {
        format!(
            "[[mods]]\nname = \"Test\"\ntp2 = \"{tp2}\"\n\n  [[mods.sources]]\n  id = \"{source_id}\"\n  label = \"Test\"\n  type = \"github\"\n  url = \"{url}\"\n"
        )
    }

    #[test]
    fn overlay_text_parses_like_a_file() {
        let text = overlay_source_toml("testmod", "main", "https://github.com/A/B");
        let from_str = load_source_overlays_from_str(&text, "inline");

        let tmp_dir = unique_tmp_dir("overlay_text");
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let path = tmp_dir.join("mod_downloads.toml");
        std::fs::write(&path, &text).unwrap();
        let from_path = load_source_overlays_from_path(&path);

        assert_eq!(from_str.sources.len(), from_path.sources.len());
        assert_eq!(
            from_str.sources[0].tp2.as_deref(),
            from_path.sources[0].tp2.as_deref()
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn tiers_report_default_when_only_the_default_file_names_the_source() {
        let default_text = overlay_source_toml("testmod", "main", "https://github.com/A/B");
        let tiers = source_tiers_from_texts(&default_text, "", "");
        let (source, tier) = tiers.resolve("testmod").expect("resolves");
        assert_eq!(tier, SourceTier::Default);
        assert_eq!(source.url, "https://github.com/A/B");
    }

    #[test]
    fn tiers_report_user_when_the_user_file_overrides_the_same_source() {
        let default_text = overlay_source_toml("testmod", "main", "https://github.com/A/B");
        let user_text = overlay_source_toml("testmod", "main", "https://github.com/A/Fork");
        let tiers = source_tiers_from_texts(&default_text, &user_text, "");
        let (source, tier) = tiers.resolve("testmod").expect("resolves");
        assert_eq!(tier, SourceTier::User);
        assert_eq!(source.url, "https://github.com/A/Fork");
    }

    #[test]
    fn tiers_report_modlist_when_the_code_overrides_the_source() {
        let default_text = overlay_source_toml("testmod", "main", "https://github.com/A/B");
        let modlist_text = overlay_source_toml("testmod", "main", "https://github.com/A/Pin");
        let tiers = source_tiers_from_texts(&default_text, "", &modlist_text);
        let (source, tier) = tiers.resolve("testmod").expect("resolves");
        assert_eq!(tier, SourceTier::Modlist);
        assert_eq!(source.url, "https://github.com/A/Pin");
    }

    #[test]
    fn tiers_resolve_none_for_an_unknown_tp2() {
        let default_text = overlay_source_toml("testmod", "main", "https://github.com/A/B");
        let tiers = source_tiers_from_texts(&default_text, "", "");
        assert!(tiers.resolve("othermod").is_none());
    }

    #[test]
    fn tiers_find_the_same_sources_as_a_full_scan_by_tp2_alias_or_file_path() {
        let user_text = "[[mods]]\nname = \"Test\"\ntp2 = \"testmod\"\n\n  [[mods.sources]]\n  id = \"main\"\n  label = \"Main\"\n  type = \"github\"\n  url = \"https://github.com/A/B\"\n  repo = \"A/B\"\n  aliases = [\"oldname\", \"TESTMOD\"]\n\n  [[mods.sources]]\n  id = \"fork\"\n  label = \"Fork\"\n  type = \"github\"\n  url = \"https://github.com/C/B\"\n  repo = \"C/B\"\n";
        let tiers = source_tiers_from_texts(default_mod_downloads_content(), user_text, "");
        let names = tiers
            .resolved
            .sources
            .iter()
            .flat_map(|source| std::iter::once(&source.tp2).chain(source.aliases.iter()))
            .cloned()
            .chain(
                [
                    "Setup-TestMod.tp2",
                    "mods\\testmod\\oldname.tp2",
                    "unknown",
                    "",
                ]
                .map(str::to_string),
            )
            .collect::<Vec<_>>();
        for name in &names {
            assert_eq!(
                tiers.find_sources(name),
                tiers.resolved.find_sources(name),
                "{name}"
            );
        }
        let by_alias = tiers.find_sources("oldname");
        assert_eq!(by_alias.len(), 1);
        assert_eq!(by_alias[0].source_id, "main");
        assert_eq!(tiers.find_sources("setup-testmod").len(), 2);
    }

    #[test]
    fn empty_modlist_text_adds_no_keys() {
        let default_text = overlay_source_toml("testmod", "main", "https://github.com/A/B");
        let with_empty = source_tiers_from_texts(&default_text, "", "");
        let with_whitespace = source_tiers_from_texts(&default_text, "", "   \n");
        let (source_a, tier_a) = with_empty.resolve("testmod").expect("resolves");
        let (source_b, tier_b) = with_whitespace.resolve("testmod").expect("resolves");
        assert_eq!(tier_a, SourceTier::Default);
        assert_eq!(tier_b, SourceTier::Default);
        assert_eq!(source_a.url, source_b.url);
    }

    #[test]
    fn source_open_url_prefers_the_url_then_the_github_slug() {
        let with_url = ModDownloadSource {
            url: "https://example.com/mod".to_string(),
            github: Some("Owner/Repo".to_string()),
            ..Default::default()
        };
        assert_eq!(
            source_open_url(&with_url).as_deref(),
            Some("https://example.com/mod")
        );

        let slug_only = ModDownloadSource {
            github: Some("Owner/Repo".to_string()),
            ..Default::default()
        };
        assert_eq!(
            source_open_url(&slug_only).as_deref(),
            Some("https://github.com/Owner/Repo")
        );

        let neither = ModDownloadSource::default();
        assert!(source_open_url(&neither).is_none());
    }

    #[test]
    fn source_link_label_strips_the_scheme() {
        assert_eq!(
            source_link_label("https://github.com/Owner/Repo/"),
            "github.com/Owner/Repo"
        );
        assert_eq!(
            source_link_label("http://example.com/mod"),
            "example.com/mod"
        );
    }

    const NAMED_CATALOG: &str = "format = 2\n\n[[mods]]\nname = \"Catalog Name\"\ntp2 = \"bionamed\"\n\n  [[mods.sources]]\n  id = \"primary\"\n  type = \"url\"\n  url = \"https://example.test/primary.zip\"\n\n  [[mods.sources]]\n  id = \"mirror\"\n  type = \"url\"\n  url = \"https://example.test/mirror.zip\"\n";

    fn name_only(name: &str) -> String {
        format!("format = 2\n\n[[mods]]\nname = \"{name}\"\ntp2 = \"bionamed\"\n")
    }

    fn clear_name_source(tp2: &str, aliases: &[&str]) -> ModDownloadSource {
        ModDownloadSource {
            tp2: tp2.to_string(),
            name: String::new(),
            source_id: "primary".to_string(),
            source_label: "Maintainer label".to_string(),
            kind: Some("github".to_string()),
            url: "https://github.com/Owner/ClearName".to_string(),
            github: Some("Owner/ClearName".to_string()),
            commit: Some("edited-pin".to_string()),
            aliases: aliases.iter().map(|alias| (*alias).to_string()).collect(),
            config_files: vec!["config/settings.ini".to_string()],
            ..ModDownloadSource::default()
        }
    }

    fn clear_name_source_block(source: &ModDownloadSource) -> String {
        format!(
            "{}\n\n{}",
            mod_header_with_categories(&source.tp2, "", &["Quest".to_string()]),
            complete_source_block(source)
        )
    }

    fn clear_name_new_parent_case(tp2: &str, global: bool, promoting: bool) {
        let _ambient = AmbientGuard::acquire();
        let root = ConfigDirGuard::new("clear_name_new_parent");
        let user_path = mod_downloads_user_path();
        std::fs::create_dir_all(user_path.parent().unwrap()).unwrap();
        std::fs::write(&user_path, user_mod_downloads_content()).unwrap();
        let list_path = root.0.join("list/mod_downloads_user.toml");
        set_active_modlist_dir(Some(list_path.parent().unwrap().to_path_buf()));
        let source = clear_name_source(tp2, &["bio-clear-new-alias"]);
        let block = clear_name_source_block(&source);
        if promoting {
            std::fs::create_dir_all(list_path.parent().unwrap()).unwrap();
            std::fs::write(&list_path, &block).unwrap();
        }
        save_source_block_with_context(
            tp2,
            &source.source_label,
            &source.source_id,
            false,
            &block,
            (!global).then_some(list_path.as_path()),
            SourceBlockSaveContext {
                global,
                categories: None,
                name: Some(" \t "),
            },
        )
        .unwrap();
        let path = if global { &user_path } else { &list_path };
        let saved = std::fs::read_to_string(path).unwrap();
        let parsed: toml::Value = toml::from_str(&saved).unwrap();
        let parent = parsed["mods"][0].as_table().unwrap();
        let expected = if tp2 == "tdd" {
            load_mod_download_sources_from_texts(default_mod_downloads_content(), "", "")
                .mod_name(tp2)
                .unwrap()
        } else {
            tp2.to_string()
        };
        assert_eq!(parent["name"].as_str(), Some(expected.as_str()));
        assert_eq!(parent["categories"][0].as_str(), Some("Quest"));
        let source = parent["sources"][0].as_table().unwrap();
        let (fields, other) = if promoting || tp2 == "tdd" {
            (source, parent)
        } else {
            (parent, source)
        };
        assert_eq!(fields["aliases"][0].as_str(), Some("bio-clear-new-alias"));
        assert_eq!(
            fields["config_files"][0].as_str(),
            Some("config/settings.ini")
        );
        assert!(!other.contains_key("aliases"));
        assert!(!other.contains_key("config_files"));
        assert!(!source.contains_key("categories"));
        assert_eq!(source["commit"].as_str(), Some("edited-pin"));
        assert_eq!(source["label"].as_str(), Some("Maintainer label"));
        assert!(
            saved
                .replace("\r\n", "\n")
                .starts_with(&user_mod_downloads_content().replace("\r\n", "\n"))
        );
    }

    #[test]
    fn clear_name_new_parent_paths_write_default_names_for_both_destinations() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for global in [false, true] {
            for tp2 in ["tdd", "bio-clear-unknown"] {
                clear_name_new_parent_case(tp2, global, false);
            }
        }
        clear_name_new_parent_case("bio-clear-unknown", true, true);
    }

    fn clear_name_parent_source<'a>(
        parents: &'a [toml::Value],
        tp2: &str,
        id: &str,
    ) -> &'a toml::Value {
        parents
            .iter()
            .filter(|parent| normalize_mod_download_tp2(parent["tp2"].as_str().unwrap()) == tp2)
            .flat_map(|parent| parent["sources"].as_array().unwrap())
            .find(|source| source["id"].as_str() == Some(id))
            .unwrap()
    }

    fn assert_clear_name_preserved_parents(saved: &str, before: &str) {
        let parsed: toml::Value = toml::from_str(saved).unwrap();
        let parents = parsed["mods"].as_array().unwrap();
        assert!(
            parents
                .iter()
                .filter(
                    |parent| ["bionamed", "bio-name-alias", "bio-name-new-alias"].contains(
                        &normalize_mod_download_tp2(parent["tp2"].as_str().unwrap()).as_str()
                    )
                )
                .all(|parent| parent["name"].as_str() == Some("bionamed"))
        );
        let before: toml::Value = toml::from_str(before).unwrap();
        let before = before["mods"].as_array().unwrap();
        assert_eq!(
            parents
                .iter()
                .find(|parent| parent["tp2"].as_str() == Some("bio-unrelated")),
            before
                .iter()
                .find(|parent| parent["tp2"].as_str() == Some("bio-unrelated"))
        );
        for (tp2, id) in [
            ("bionamed", "mirror"),
            ("bionamed", "extra"),
            ("bio-name-alias", "alias"),
            ("bio-name-new-alias", "new-alias"),
        ] {
            assert_eq!(
                clear_name_parent_source(parents, tp2, id),
                clear_name_parent_source(before, tp2, id)
            );
        }
    }

    fn assert_clear_name_persistence(defaults: &str, lower_user: &str, saved: &str, global: bool) {
        let (user, list) = if global {
            (saved, "")
        } else {
            (lower_user, saved)
        };
        let loaded = load_mod_download_sources_from_texts(defaults, user, list);
        assert_eq!(loaded.mod_name("bionamed").as_deref(), Some("bionamed"));
        assert_eq!(
            loaded.mod_name("bio-name-alias").as_deref(),
            Some("bionamed")
        );
        let changed_defaults = defaults.replace("Catalog Name", "Catalog changed");
        let changed_user = lower_user.replace("User lower", "User changed");
        let loaded = if global {
            load_mod_download_sources_from_texts(&changed_defaults, saved, "")
        } else {
            load_mod_download_sources_from_texts(defaults, &changed_user, saved)
        };
        assert_eq!(loaded.mod_name("bionamed").as_deref(), Some("bionamed"));
        assert_eq!(
            loaded
                .resolve_source("bionamed", Some("primary"))
                .unwrap()
                .commit
                .as_deref(),
            Some("edited-pin")
        );
    }

    fn clear_name_alias_case(global: bool) {
        let _ambient = AmbientGuard::acquire();
        let root = ConfigDirGuard::new("clear_name_aliases");
        let defaults = NAMED_CATALOG.replace(
            "tp2 = \"bionamed\"",
            "tp2 = \"bionamed\"\naliases = [\"bio-name-alias\", \"bio-name-new-alias\"]",
        );
        let lower_user = defaults.replace("Catalog Name", "User lower");
        let destination = "format = 2\n[[mods]]\nname = \"Old main\"\ntp2 = \"bionamed\"\naliases = [\"bio-name-alias\"]\n[[mods.sources]]\nid = \"primary\"\ntype = \"url\"\nurl = \"https://example.test/old.zip\"\n[[mods.sources]]\nid = \"mirror\"\ntype = \"url\"\nurl = \"https://example.test/mirror.zip\"\n\n[[mods]]\nname = \"Old duplicate\"\ntp2 = \"bionamed\"\n[[mods.sources]]\nid = \"primary\"\ntype = \"url\"\nurl = \"https://example.test/stale.zip\"\ncommit = \"stale-pin\"\n[[mods.sources]]\nid = \"extra\"\ntype = \"url\"\nurl = \"https://example.test/extra.zip\"\n\n[[mods]]\nname = \"Old alias\"\ntp2 = \"setup-bio-name-alias.tp2\"\n[[mods.sources]]\nid = \"alias\"\ntype = \"url\"\nurl = \"https://example.test/alias.zip\"\n\n[[mods]]\nname = \"Old newly declared alias\"\ntp2 = \"bio-name-new-alias\"\n[[mods.sources]]\nid = \"new-alias\"\ntype = \"url\"\nurl = \"https://example.test/new-alias.zip\"\n\n[[mods]]\nname = \"Unrelated\"\ntp2 = \"bio-unrelated\"\n[[mods.sources]]\nid = \"primary\"\ntype = \"url\"\nurl = \"https://example.test/unrelated.zip\"\n";
        let user_path = mod_downloads_user_path();
        std::fs::create_dir_all(user_path.parent().unwrap()).unwrap();
        std::fs::write(&user_path, if global { destination } else { &lower_user }).unwrap();
        let list_path = root.0.join("list/mod_downloads_user.toml");
        std::fs::create_dir_all(list_path.parent().unwrap()).unwrap();
        std::fs::write(&list_path, destination).unwrap();
        set_active_modlist_dir(Some(list_path.parent().unwrap().to_path_buf()));
        let source = clear_name_source("bionamed", &["bio-name-alias", "bio-name-new-alias"]);
        save_source_block_with_context(
            "bionamed",
            &source.source_label,
            "primary",
            false,
            &clear_name_source_block(&source),
            (!global).then_some(list_path.as_path()),
            SourceBlockSaveContext {
                global,
                categories: None,
                name: Some(""),
            },
        )
        .unwrap();
        let saved = std::fs::read_to_string(if global { &user_path } else { &list_path }).unwrap();
        assert_clear_name_preserved_parents(&saved, destination);
        assert_clear_name_persistence(&defaults, &lower_user, &saved, global);
        if !global {
            assert_eq!(std::fs::read_to_string(&user_path).unwrap(), lower_user);
        }
    }

    #[test]
    fn clear_name_alias_duplicates_persist_default_name_despite_lower_changes() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for global in [false, true] {
            clear_name_alias_case(global);
        }
    }

    fn shown_names(load: &ModDownloadsLoad) -> Vec<String> {
        load.find_sources("bionamed")
            .into_iter()
            .map(|source| source.name)
            .collect()
    }

    fn resolved_shape(load: &ModDownloadsLoad) -> Vec<(String, String, String, String, bool)> {
        load.sources
            .iter()
            .map(|source| {
                (
                    source.tp2.clone(),
                    source.source_id.clone(),
                    source.source_label.clone(),
                    source.url.clone(),
                    source.source_default,
                )
            })
            .collect()
    }

    #[test]
    fn a_user_name_renames_every_source_of_the_mod() {
        let load = load_mod_download_sources_from_texts(NAMED_CATALOG, &name_only("User Name"), "");

        assert_eq!(shown_names(&load), vec!["User Name", "User Name"]);
        assert_eq!(
            load.mod_name("setup-bionamed.tp2").as_deref(),
            Some("User Name")
        );
    }

    #[test]
    fn a_modlist_name_beats_the_user_name_and_the_catalog_name() {
        let load = load_mod_download_sources_from_texts(
            NAMED_CATALOG,
            &name_only("User Name"),
            &name_only("List Name"),
        );

        assert_eq!(shown_names(&load), vec!["List Name", "List Name"]);
        assert_eq!(load.mod_name("bionamed").as_deref(), Some("List Name"));
    }

    #[test]
    fn a_modlist_source_without_a_name_keeps_the_user_name() {
        let modlist_text = "format = 2\n\n[[mods]]\ntp2 = \"bionamed\"\n\n  [[mods.sources]]\n  id = \"primary\"\n  type = \"url\"\n  url = \"https://example.test/list.zip\"\n";
        let load = load_mod_download_sources_from_texts(
            NAMED_CATALOG,
            &name_only("User Name"),
            modlist_text,
        );

        assert_eq!(
            load.resolve_source("bionamed", Some("primary"))
                .map(|source| source.url)
                .as_deref(),
            Some("https://example.test/list.zip")
        );
        assert_eq!(shown_names(&load), vec!["User Name", "User Name"]);
    }

    #[test]
    fn a_name_that_is_only_the_tp2_is_no_rename() {
        let modlist_text = "format = 2\n\n[[mods]]\nname = \"BioNamed\"\ntp2 = \"bionamed\"\n\n  [[mods.sources]]\n  id = \"primary\"\n  type = \"url\"\n  url = \"https://example.test/list.zip\"\n";
        let load = load_mod_download_sources_from_texts(NAMED_CATALOG, "", modlist_text);

        assert_eq!(shown_names(&load), vec!["Catalog Name", "Catalog Name"]);
    }

    #[test]
    fn a_name_only_entry_adds_no_source() {
        let plain = load_mod_download_sources_from_texts(NAMED_CATALOG, "", "");
        let named = name_only("Renamed");
        let catalog_with_name = format!("{NAMED_CATALOG}\n{}", named.replace("format = 2", ""));
        let layered = [
            load_mod_download_sources_from_texts(&catalog_with_name, "", ""),
            load_mod_download_sources_from_texts(NAMED_CATALOG, &named, ""),
            load_mod_download_sources_from_texts(NAMED_CATALOG, "", &named),
            load_mod_download_sources_from_texts(NAMED_CATALOG, &named, &named),
        ];

        for load in &layered {
            assert_eq!(load.error, None);
            assert_eq!(resolved_shape(load), resolved_shape(&plain));
        }
        let tiers = source_tiers_from_texts(NAMED_CATALOG, &named, &named);
        assert_eq!(tiers.tier_of("bionamed", "primary"), SourceTier::Default);
        assert_eq!(tiers.tier_of("bionamed", "mirror"), SourceTier::Default);
    }

    fn preserved_save_text() -> &'static str {
        "format = 2\n[[mods]]\nname = \"First name\"\ntp2 = \"bionamed\"\nconfig_files = [\"first.ini\"]\n[[mods.sources]]\nid = \"primary\"\ntype = \"url\"\nurl = \"https://example.test/first.zip\"\ncommit = \"first-pin\"\n[[mods.sources]]\nid = \"mirror\"\ntype = \"url\"\nurl = \"https://example.test/mirror.zip\"\n\n[[mods]]\nname = \"Last name\"\ntp2 = \"bionamed\"\nconfig_files = [\"last.ini\"]\n[[mods.sources]]\nid = \"primary\"\ntype = \"url\"\nurl = \"https://example.test/last.zip\"\ncommit = \"last-pin\"\n[[mods.sources]]\nid = \"extra\"\ntype = \"url\"\nurl = \"https://example.test/extra.zip\"\ncommit = \"extra-pin\"\n\n[[mods]]\nname = \"Unrelated\"\ntp2 = \"bio-other\"\n[[mods.sources]]\nid = \"primary\"\ntype = \"url\"\nurl = \"https://example.test/other.zip\"\n"
    }

    fn preserving_save_case(global: bool, name: Option<&str>, source_id: &str) {
        let _ambient = AmbientGuard::acquire();
        let root = ConfigDirGuard::new("preserving_all_intents");
        let user_path = mod_downloads_user_path();
        std::fs::create_dir_all(user_path.parent().unwrap()).unwrap();
        let list_path = root.0.join("list/mod_downloads_user.toml");
        std::fs::create_dir_all(list_path.parent().unwrap()).unwrap();
        for path in [&user_path, &list_path] {
            std::fs::write(path, preserved_save_text()).unwrap();
        }
        let mut source = clear_name_source("bionamed", &[]);
        source.source_id = source_id.to_string();
        save_source_block_with_context(
            "bionamed",
            &source.source_label,
            source_id,
            false,
            &clear_name_source_block(&source),
            (!global).then_some(list_path.as_path()),
            SourceBlockSaveContext {
                global,
                categories: None,
                name,
            },
        )
        .unwrap();
        let saved = std::fs::read_to_string(if global { &user_path } else { &list_path }).unwrap();
        let after: toml::Value = toml::from_str(&saved).unwrap();
        let before: toml::Value = toml::from_str(preserved_save_text()).unwrap();
        assert_eq!(after["mods"].as_array().unwrap().len(), 3);
        assert_eq!(after["mods"][2], before["mods"][2]);
        assert_eq!(after["mods"][0]["sources"], before["mods"][0]["sources"]);
        for index in [0, 1] {
            assert_eq!(
                after["mods"][index]["config_files"],
                before["mods"][index]["config_files"]
            );
            assert_eq!(
                after["mods"][index]["name"].as_str(),
                name.or_else(|| before["mods"][index]["name"].as_str())
            );
        }
        let parents = after["mods"].as_array().unwrap();
        assert_eq!(
            clear_name_parent_source(parents, "bionamed", "extra")["commit"].as_str(),
            Some("extra-pin")
        );
        let loaded = load_mod_download_sources_from_texts("", &saved, "");
        assert_eq!(
            loaded
                .resolve_source("bionamed", Some(source_id))
                .unwrap()
                .commit
                .as_deref(),
            Some("edited-pin")
        );
        let last = after["mods"][1]["sources"].as_array().unwrap();
        assert_eq!(
            last.iter()
                .filter(|item| item["id"].as_str() == Some(source_id))
                .count(),
            1
        );
        assert_eq!(last.len(), if source_id == "primary" { 2 } else { 3 });
        assert_eq!(
            std::fs::read_to_string(if global { &list_path } else { &user_path }).unwrap(),
            preserved_save_text()
        );
    }

    #[test]
    fn working_folders_repair_raw_and_nonblank_saves_preserve_duplicate_data() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for global in [false, true] {
            for name in [None, Some("Requested name")] {
                for source_id in ["primary", "new-source"] {
                    preserving_save_case(global, name, source_id);
                }
            }
        }
    }

    fn gitlab_test_source() -> ModDownloadSource {
        ModDownloadSource {
            name: "GitLab Mod".to_string(),
            tp2: "gitlabmod".to_string(),
            source_id: "maintainer".to_string(),
            source_label: "Maintainer".to_string(),
            kind: Some("gitlab".to_string()),
            url: "https://gitlab.com/Team/Subgroup/Mod".to_string(),
            gitlab: Some("Team/Subgroup/Mod".to_string()),
            exact_gitlab: vec!["Other/Nested/Mod".to_string()],
            release: Some("release/1.2".to_string()),
            asset: Some("Mod-1.2.zip".to_string()),
            aliases: vec!["oldgitlabmod".to_string()],
            config_files: vec!["config/mod.ini".to_string()],
            categories: vec!["Quest".to_string()],
            source_default: true,
            ..Default::default()
        }
    }

    #[test]
    fn gitlab_complete_block_round_trips_provider_and_exact_alternatives() {
        let source = gitlab_test_source();
        let block = complete_source_block(&source);
        assert!(block.contains("type = \"gitlab\""));
        assert!(block.contains("repo = \"Team/Subgroup/Mod\""));
        assert!(block.contains("exact_gitlab = [\"Other/Nested/Mod\"]"));
        assert!(!block.contains("exact_github"));
        let text = format!(
            "{}\n\n{block}\n",
            mod_header_with_categories(&source.tp2, &source.name, &source.categories)
        );
        let load = load_mod_download_sources_from_texts(&text, "", "");
        assert!(load.error.is_none(), "{:?}", load.error);
        assert_eq!(load.sources, vec![source]);
    }

    #[test]
    fn gitlab_flat_and_variant_fields_survive_layered_pins_beside_github() {
        let defaults = r#"format = 2
[[mods]]
name = "Repository Mod"
tp2 = "gitlabmod"
  [[mods.sources]]
  id = "gitlab"
  type = "gitlab"
  repo = "Team/Subgroup/Mod"
  url = "https://gitlab.com/Team/Subgroup/Mod"
  exact_gitlab = ["Other/Nested/Mod"]
  branch = "feature/KeepCase"
  [[mods.sources]]
  id = "github"
  type = "github"
  repo = "Team/Mod"
  url = "https://github.com/Team/Mod"
"#;
        let user = r#"format = 2
[[mods]]
name = "User name"
tp2 = "gitlabmod"
  [[mods.sources]]
  id = "gitlab"
  type = "gitlab"
  repo = "Team/Subgroup/Mod"
  url = "https://gitlab.com/Team/Subgroup/Mod"
  exact_gitlab = ["Other/Nested/Mod"]
  tag = "release/2"
"#;
        let load = load_mod_download_sources_from_texts(defaults, user, "");
        assert!(load.error.is_none(), "{:?}", load.error);
        let gitlab = load.resolve_source("gitlabmod", Some("gitlab")).unwrap();
        assert_eq!(gitlab.name, "User name");
        assert_eq!(gitlab.gitlab.as_deref(), Some("Team/Subgroup/Mod"));
        assert!(gitlab.github.is_none());
        assert_eq!(gitlab.exact_gitlab, vec!["Other/Nested/Mod"]);
        assert_eq!(gitlab.tag.as_deref(), Some("release/2"));
        assert!(gitlab.branch.is_none());
        let github = load.resolve_source("gitlabmod", Some("github")).unwrap();
        assert_eq!(github.github.as_deref(), Some("Team/Mod"));
        assert!(github.gitlab.is_none());
        assert_eq!(github.exact_gitlab, Vec::<String>::new());
        let flat = r#"[[mods]]
name = "Flat GitLab"
tp2 = "flatgitlab"
gitlab = "Team/Subgroup/Mod"
url = "https://gitlab.com/Team/Subgroup/Mod"
exact_gitlab = ["Other/Nested/Mod"]
"#;
        let flat_load = load_mod_download_sources_from_texts(flat, "", "");
        let flat_source = flat_load.resolve_source("flatgitlab", None).unwrap();
        assert_eq!(flat_source.gitlab.as_deref(), Some("Team/Subgroup/Mod"));
        assert_eq!(flat_source.exact_gitlab, vec!["Other/Nested/Mod"]);
        assert!(flat_source.github.is_none());
    }

    #[test]
    fn gitlab_repository_normalization_preserves_subgroups_unicode_and_ref_case() {
        for (input, expected) in [
            (
                " https://gitlab.com/Team/Subgroup/Mod.git ",
                "Team/Subgroup/Mod",
            ),
            ("Team/Équipe/Mod", "Team/Équipe/Mod"),
        ] {
            let mut source = gitlab_test_source();
            source.gitlab = Some(input.to_string());
            source.branch = Some("feature/KeepCase".to_string());
            source.release = None;
            normalize_source(&mut source);
            assert_eq!(source.gitlab.as_deref(), Some(expected));
            assert_eq!(source.branch.as_deref(), Some("feature/KeepCase"));
            assert!(source_is_valid(&source), "{input:?}");
            assert!(source_is_auto_resolvable(&source));
        }
    }

    #[test]
    fn gitlab_repository_validation_rejects_ambiguous_or_unsafe_paths() {
        for input in [
            "single",
            "Team//Mod",
            "Team/./Mod",
            "Team/../Mod",
            "https://user:password@gitlab.com/Team/Mod",
            "https://gitlab.com.example/Team/Mod",
            "https://github.com/Team/Mod",
            "http://gitlab.com/Team/Mod",
            "https://gitlab.com/Team/Mod?token=x",
            "https://gitlab.com/Team/Mod#fragment",
            "Team/Mod\nOther",
            "Team/%2e%2e/Mod",
        ] {
            let mut source = gitlab_test_source();
            source.gitlab = Some(input.to_string());
            normalize_source(&mut source);
            assert!(!source_is_valid(&source), "accepted {input:?}");
        }
    }

    #[test]
    fn gitlab_conflicting_provider_declarations_produce_a_load_error() {
        let text = r#"[[mods]]
name = "Conflicting provider"
tp2 = "gitlabmod"
type = "gitlab"
url = "https://gitlab.com/Team/Mod"
github = "Team/Mod"
gitlab = "Team/Mod"
"#;
        let load = load_mod_download_sources_from_texts(text, "", "");
        assert!(load.error.is_some(), "conflicting provider must be visible");
        assert_eq!(load.sources, Vec::<ModDownloadSource>::new());
        let mut source = gitlab_test_source();
        source.github = Some("Team/Mod".to_string());
        normalize_source(&mut source);
        assert!(!source_is_valid(&source));
    }

    #[test]
    fn gitlab_save_retains_identity_name_and_selectors_in_both_destinations() {
        let _lock = AMBIENT_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for global in [false, true] {
            let _ambient = AmbientGuard::acquire();
            let root = ConfigDirGuard::new("gitlab_save_destinations");
            let list_path = root.0.join("list/mod_downloads_user.toml");
            set_active_modlist_dir(Some(list_path.parent().unwrap().to_path_buf()));
            let source = gitlab_test_source();
            let incoming = format!(
                "{}\n\n{}\n",
                mod_header_with_categories(&source.tp2, &source.name, &source.categories),
                complete_source_block(&source)
            );
            save_source_block_with_context(
                &source.tp2,
                &source.source_label,
                &source.source_id,
                false,
                &incoming,
                (!global).then_some(list_path.as_path()),
                SourceBlockSaveContext {
                    global,
                    categories: Some(&source.categories),
                    name: Some("Requested GitLab name"),
                },
            )
            .unwrap();
            let saved = std::fs::read_to_string(if global {
                mod_downloads_user_path()
            } else {
                list_path
            })
            .unwrap();
            let load = load_mod_download_sources_from_texts("", &saved, "");
            let actual = load
                .resolve_source(&source.tp2, Some(&source.source_id))
                .unwrap();
            let mut expected = source;
            expected.name = "Requested GitLab name".to_string();
            assert_eq!(actual, expected);
        }
    }
}
