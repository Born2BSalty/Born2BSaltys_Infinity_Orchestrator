use std::path::{Component, Path, PathBuf};

const FOLDERS: [(&str, &str); 3] = [
    ("global_mods_folder", "Mods folder"),
    ("mods_archive_folder", "Mods archive"),
    ("mods_backup_folder", "Mods backup"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderConflict {
    pub(crate) fields: [&'static str; 2],
    pub(crate) reason: String,
}

pub(crate) fn destination_key(path: &Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    let mut prefix = normalized.as_path();
    let mut missing = Vec::new();
    let mut resolved = loop {
        if let Ok(existing) = prefix.canonicalize() {
            break existing;
        }
        if let (Some(name), Some(parent)) = (prefix.file_name(), prefix.parent()) {
            missing.push(name.to_os_string());
            prefix = parent;
        } else {
            break prefix.to_path_buf();
        }
    };
    for name in missing.into_iter().rev() {
        resolved.push(name);
    }
    let key = resolved.to_string_lossy().replace('\\', "/").to_lowercase();
    let key = key.trim_end_matches('/');
    if key.is_empty() {
        "/".to_string()
    } else if let Some(unc) = key.strip_prefix("//?/unc/") {
        format!("//{unc}")
    } else {
        key.strip_prefix("//?/").unwrap_or(key).to_string()
    }
}

pub(crate) fn destinations_overlap(left: &str, right: &str) -> bool {
    left == right || contains_path(left, right) || contains_path(right, left)
}

fn contains_path(parent: &str, child: &str) -> bool {
    child
        .strip_prefix(parent)
        .is_some_and(|suffix| suffix.starts_with('/') || (parent == "/" && !suffix.is_empty()))
}

pub(crate) fn conflicts(mods: &str, archives: &str, backups: &str) -> Vec<FolderConflict> {
    path_conflicts([
        Path::new(mods.trim()),
        Path::new(archives.trim()),
        Path::new(backups.trim()),
    ])
}

fn path_conflicts(paths: [&Path; 3]) -> Vec<FolderConflict> {
    let keys = paths.map(|path| (!path.as_os_str().is_empty()).then(|| destination_key(path)));
    let mut conflicts = Vec::new();
    for left in 0..keys.len() {
        for right in (left + 1)..keys.len() {
            if let (Some(left_key), Some(right_key)) = (&keys[left], &keys[right])
                && destinations_overlap(left_key, right_key)
            {
                conflicts.push(FolderConflict {
                    fields: [FOLDERS[left].0, FOLDERS[right].0],
                    reason: format!(
                        "{} and {} must be separate; neither may be inside the other.",
                        FOLDERS[left].1, FOLDERS[right].1,
                    ),
                });
            }
        }
    }
    conflicts
}

pub(crate) fn validate(mods: &str, archives: &str, backups: &str) -> Result<(), String> {
    validate_paths([
        Path::new(mods.trim()),
        Path::new(archives.trim()),
        Path::new(backups.trim()),
    ])
}

pub(crate) fn validate_paths(paths: [&Path; 3]) -> Result<(), String> {
    let errors = path_conflicts(paths);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} Correct the working folders in Settings / Paths before saving or running BIO.",
            errors
                .into_iter()
                .map(|error| error.reason)
                .collect::<Vec<_>>()
                .join(" "),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unused_root() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "bio_working_folders_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    struct OwnedRoot(PathBuf);

    impl Drop for OwnedRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn siblings(root: &Path) -> [PathBuf; 3] {
        [root.join("Mods"), root.join("Archive"), root.join("Backup")]
    }

    fn assert_pair_conflict(paths: &[PathBuf; 3], left: usize, right: usize) {
        let errors = path_conflicts(paths.each_ref().map(PathBuf::as_path));
        assert_eq!(errors.len(), 1, "{paths:?}");
        assert_eq!(errors[0].fields, [FOLDERS[left].0, FOLDERS[right].0]);
        for field in [left, right] {
            assert!(errors[0].reason.contains(FOLDERS[field].1));
        }
        let message = validate_paths(paths.each_ref().map(PathBuf::as_path)).unwrap_err();
        assert!(message.contains("before saving or running BIO"));
    }

    #[test]
    fn working_folders_accept_siblings_parallel_children_and_textual_prefixes() {
        let root = unused_root();
        for paths in [
            siblings(&root),
            siblings(&root).map(|path| path.join("Barbabee")),
            [
                root.join("Mods"),
                root.join("Mods-old"),
                root.join("Mods-backup"),
            ],
        ] {
            assert!(validate_paths(paths.each_ref().map(PathBuf::as_path)).is_ok());
        }
        assert!(!root.exists());
    }

    #[test]
    fn working_folders_reject_every_equal_pair_and_both_nesting_directions() {
        let root = unused_root();
        for [left, right] in [[0, 1], [0, 2], [1, 2]] {
            let mut equal = siblings(&root);
            equal[right] = equal[left].clone();
            assert_pair_conflict(&equal, left, right);
            for (parent, child) in [(left, right), (right, left)] {
                let mut nested = siblings(&root);
                nested[child] = nested[parent].join("nested");
                assert_pair_conflict(&nested, left, right);
            }
        }
        assert!(!root.exists());
    }

    #[test]
    fn working_folders_reject_all_three_equal_and_compare_populated_fields() {
        let root = unused_root();
        let text = root.to_string_lossy();
        assert_eq!(conflicts(&text, &text, &text).len(), 3);
        assert!(validate("", " ", &text).is_ok());
        assert_eq!(conflicts("", &text, &format!(" {text} ")).len(), 1);
        assert!(!root.exists());
    }

    #[test]
    fn working_folders_normalize_relative_dot_segments_and_missing_suffixes() {
        let relative = PathBuf::from("bio_working_folders_relative")
            .join("Mods")
            .join("discarded")
            .join("..")
            .join(".");
        let absolute = std::env::current_dir().unwrap().join(&relative);
        assert_eq!(destination_key(&relative), destination_key(&absolute));
        let root = unused_root();
        assert_eq!(
            destination_key(&root.join("Mods/unused/../.")),
            destination_key(&root.join("Mods"))
        );
        assert!(!root.exists());
    }

    #[cfg(windows)]
    #[test]
    fn working_folders_normalize_windows_case_separators_and_extended_prefixes() {
        let root = unused_root();
        let path = root.join("Mods");
        let key = destination_key(&path);
        let text = path.to_string_lossy();
        for equivalent in [
            format!("{}\\", text.to_uppercase()),
            format!("{}/", text.replace('\\', "/")),
            format!("{text}\\discarded\\..\\."),
            format!("\\\\?\\{text}"),
        ] {
            assert_eq!(destination_key(Path::new(&equivalent)), key, "{equivalent}");
        }
        assert!(!root.exists());
    }

    #[test]
    fn working_folders_resolve_existing_ancestors_without_creating_missing_children() {
        let root = OwnedRoot(unused_root());
        std::fs::create_dir_all(root.0.join("existing")).unwrap();
        let path = root.0.join("existing/missing/Mods");
        let canonical = root.0.join("existing").canonicalize().unwrap();
        assert_eq!(
            destination_key(&path),
            destination_key(&canonical.join("missing/Mods"))
        );
        assert!(!root.0.join("existing/missing").exists());
        let owned_path = root.0.clone();
        drop(root);
        assert!(!owned_path.exists());
    }

    #[test]
    fn working_folders_overlap_requires_component_boundaries_and_includes_roots() {
        for (parent, child) in [
            ("/", "/mods"),
            ("c:", "c:/mods"),
            ("//server/share", "//server/share/mods"),
            ("/mods", "/mods/archive"),
        ] {
            assert!(destinations_overlap(parent, child));
            assert!(destinations_overlap(child, parent));
        }
        for (left, right) in [("/mods", "/mods-old"), ("c:", "d:"), ("/a/mods", "/b/mods")] {
            assert!(!destinations_overlap(left, right));
        }
    }

    #[test]
    fn working_folders_owned_fixture_cleans_after_error_and_unwind() {
        let failed = unused_root();
        let result = (|| -> std::io::Result<()> {
            let root = OwnedRoot(failed.clone());
            std::fs::create_dir(&root.0)?;
            std::fs::write(root.0.join("blocker"), b"not a directory")?;
            std::fs::create_dir(root.0.join("blocker/child"))
        })();
        assert!(result.is_err());
        assert!(!failed.exists());
        let unwound = unused_root();
        let result = std::panic::catch_unwind(|| {
            let root = OwnedRoot(unwound.clone());
            std::fs::create_dir(&root.0).unwrap();
            std::fs::write(root.0.join("owned"), b"fixture").unwrap();
            panic!("controlled owned-folder unwind");
        });
        assert!(result.is_err());
        assert!(!unwound.exists());
    }
}
