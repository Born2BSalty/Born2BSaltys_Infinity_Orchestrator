// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::fs;
use std::path::Path;

use flate2::read::GzDecoder;
use tar::Archive as TarArchive;

#[must_use]
pub fn is_tar_gz_archive(path: &Path) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .is_some_and(|value| {
            value
                .get(value.len().saturating_sub(".tar.gz".len())..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".tar.gz"))
                || value.rsplit_once('.').is_some_and(|(stem, ext)| {
                    ext.eq_ignore_ascii_case("gz")
                        && stem.rsplit_once('.').is_some_and(|(stem, hash)| {
                            crate::install_runtime::archive_store::valid_hash(hash)
                                && stem
                                    .rsplit_once('.')
                                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("tar"))
                        })
                })
                || path
                    .extension()
                    .and_then(|suffix| suffix.to_str())
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case("tgz"))
        })
}

pub(super) fn extract_tar_gz_archive(archive_path: &Path, out_dir: &Path) -> Result<(), String> {
    let file = fs::File::open(archive_path).map_err(|error| {
        format!(
            "open TAR.GZ {} for output {}: {error}",
            archive_path.display(),
            out_dir.display()
        )
    })?;
    let decoder = GzDecoder::new(file);
    let mut archive = TarArchive::new(decoder);
    let entries = archive.entries().map_err(|error| {
        format!(
            "read TAR.GZ {} for output {}: {error}",
            archive_path.display(),
            out_dir.display()
        )
    })?;
    for entry in entries {
        let mut entry = entry.map_err(|error| {
            format!(
                "read TAR.GZ member header in {} for output {}: {error}",
                archive_path.display(),
                out_dir.display()
            )
        })?;
        let relative = entry
            .path()
            .map_err(|error| {
                format!(
                    "read TAR.GZ member name in {} for output {}: {error}",
                    archive_path.display(),
                    out_dir.display()
                )
            })?
            .into_owned();
        crate::mods::member_destination(out_dir, &relative)?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions()
            || kind.is_pax_local_extensions()
            || kind.is_gnu_longname()
            || kind.is_gnu_longlink()
        {
            continue;
        }
        if !kind.is_file() && !kind.is_dir() {
            return Err(format!(
                "unsupported linked/special TAR.GZ member {} in {} under {}",
                relative.display(),
                archive_path.display(),
                out_dir.display()
            ));
        }
        let unpacked = entry.unpack_in(out_dir).map_err(|error| {
            format!(
                "unpack TAR.GZ member {} from {} under {}: {error}",
                relative.display(),
                archive_path.display(),
                out_dir.display()
            )
        })?;
        if !unpacked {
            return Err(format!(
                "TAR.GZ member {} escaped output root {} in {}",
                relative.display(),
                out_dir.display(),
                archive_path.display()
            ));
        }
    }
    Ok(())
}
