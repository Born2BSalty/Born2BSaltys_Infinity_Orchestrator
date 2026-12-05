// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::path::Path;

use unrar::Archive;

#[must_use]
pub fn is_rar_archive(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("rar"))
}

pub(super) fn extract_rar_archive(archive_path: &Path, out_dir: &Path) -> Result<(), String> {
    let mut archive = Archive::new(archive_path)
        .open_for_processing()
        .map_err(|error| {
            format!(
                "open RAR {} for output {}: {error}",
                archive_path.display(),
                out_dir.display()
            )
        })?;
    let mut previous = std::path::PathBuf::from("<first header>");
    loop {
        let Some(entry) = archive.read_header().map_err(|error| {
            format!(
                "read RAR header after {} in {} for output {}: {error}",
                previous.display(),
                archive_path.display(),
                out_dir.display()
            )
        })?
        else {
            break;
        };
        let relative = entry.entry().filename.clone();
        crate::mods::member_destination(out_dir, &relative)?;
        archive = entry.extract_with_base(out_dir).map_err(|error| {
            format!(
                "extract RAR member {} from {} under {}: {error}",
                relative.display(),
                archive_path.display(),
                out_dir.display()
            )
        })?;
        previous = relative;
    }
    Ok(())
}

#[cfg(test)]
#[path = "rar_extract_tests.rs"]
mod tests;
