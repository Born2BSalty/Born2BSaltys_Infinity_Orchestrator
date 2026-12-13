// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::path::Path;

#[must_use]
pub fn is_seven_zip_archive(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("7z"))
}

pub(super) fn extract_seven_zip_archive(archive_path: &Path, out_dir: &Path) -> Result<(), String> {
    sevenz_rust2::decompress_file_with_extract_fn(
        archive_path,
        out_dir,
        |entry, reader, destination| {
            if entry.name().is_empty() && entry.is_directory() {
                return Ok(true);
            }
            crate::mods::member_destination(out_dir, Path::new(entry.name()))
                .map_err(|error| sevenz_rust2::Error::Other(error.into()))?;
            sevenz_rust2::default_entry_extract_fn(entry, reader, destination).map_err(|error| {
                sevenz_rust2::Error::Other(
                    format!(
                        "extract 7z member {} from {} under {}: {error}",
                        entry.name(),
                        archive_path.display(),
                        out_dir.display()
                    )
                    .into(),
                )
            })
        },
    )
    .map_err(|error| {
        format!(
            "extract 7z {} under {}: {error}",
            archive_path.display(),
            out_dir.display()
        )
    })
}
