// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::fs;
use std::io;
use std::path::Path;

use zip::read::ZipArchive;

#[must_use]
pub fn is_zip_archive(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("zip"))
}

pub(super) fn extract_zip_archive(archive_path: &Path, out_dir: &Path) -> Result<(), String> {
    let file = fs::File::open(archive_path).map_err(|error| {
        format!(
            "open ZIP {} for output {}: {error}",
            archive_path.display(),
            out_dir.display()
        )
    })?;
    let mut archive = ZipArchive::new(file).map_err(|error| {
        format!(
            "read ZIP {} for output {}: {error}",
            archive_path.display(),
            out_dir.display()
        )
    })?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| {
            format!(
                "read ZIP member {index} in {} for output {}: {error}",
                archive_path.display(),
                out_dir.display()
            )
        })?;
        let Some(relative) = entry.enclosed_name() else {
            let name = entry.name().map_err(|error| {
                format!(
                    "read ZIP member {index} name in {} for output {}: {error}",
                    archive_path.display(),
                    out_dir.display()
                )
            })?;
            return Err(format!(
                "ZIP member {name} escapes output root {} in {}",
                out_dir.display(),
                archive_path.display()
            ));
        };
        let destination = crate::mods::member_destination(out_dir, &relative)?;
        let context = |operation: &str, error: &io::Error| {
            format!(
                "{operation} ZIP member {} from {} under {}: {error}",
                relative.display(),
                archive_path.display(),
                out_dir.display()
            )
        };
        if entry.is_dir() {
            fs::create_dir_all(&destination)
                .map_err(|error| context("create directory", &error))?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|error| context("create parent", &error))?;
        }
        let mut out =
            fs::File::create(&destination).map_err(|error| context("create file", &error))?;
        io::copy(&mut entry, &mut out).map_err(|error| context("write", &error))?;
    }
    Ok(())
}
