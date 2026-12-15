use std::{fs, path::PathBuf};

use super::CargoArtifactStore;
const MAX_OBJECTS: usize = 96;

impl CargoArtifactStore {
    pub(super) fn recover_invalid_manifests(&self) -> anyhow::Result<()> {
        let mut invalid = Vec::new();
        for dir in self.item_dirs()? {
            super::files::real_dir(&dir)?;
            let manifest = dir.join("manifest.json");
            let metadata = match fs::symlink_metadata(&manifest) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    self.validate_entry_files(&dir)?;
                    invalid.push(dir);
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            anyhow::ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                "Cargo cache manifest is not a regular file"
            );
            let manifest_file = super::files::open_existing_private(&manifest)?;
            if manifest_file.metadata()?.len() > 16 * 1024 {
                self.validate_entry_files(&dir)?;
                invalid.push(dir);
                continue;
            }
            let bytes = super::files::read_limited(&manifest, 16 * 1024)?;
            let parsed = serde_json::from_slice::<super::Header>(&bytes);
            let valid = parsed.is_ok_and(|header| {
                header.schema == super::SCHEMA
                    && dir
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy() == header.key.as_str())
                    && header.archive_bytes <= super::MAX_ARCHIVE_BYTES
                    && header.archive_sha256.len() == 64
                    && header
                        .archive_sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit())
                    && header
                        .archive_object
                        .as_deref()
                        .is_none_or(valid_object_name)
            });
            if !valid {
                self.validate_entry_files(&dir)?;
                invalid.push(dir);
            }
        }
        for dir in invalid {
            self.retire_entry(&dir)?;
        }
        Ok(())
    }

    pub(super) fn retire_entry(&self, path: &std::path::Path) -> anyhow::Result<()> {
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
            Ok(_) => super::files::real_dir(path)?,
        }
        let tombstone = self
            .root
            .join(format!(".stage-retired-{}", uuid::Uuid::new_v4().simple()));
        fs::rename(path, &tombstone)?;
        fs::remove_dir_all(tombstone)?;
        Ok(())
    }

    fn validate_entry_files(&self, dir: &std::path::Path) -> anyhow::Result<()> {
        super::files::real_dir(dir)?;
        for entry in fs::read_dir(dir)? {
            let _ = super::files::open_existing_private(&entry?.path())?;
        }
        Ok(())
    }

    fn item_dirs(&self) -> anyhow::Result<Vec<PathBuf>> {
        let mut dirs = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let path = entry?.path();
            if path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().len() == 64)
            {
                super::files::real_dir(&path)?;
                dirs.push(path);
                anyhow::ensure!(
                    dirs.len() <= super::MAX_ITEMS,
                    "Cargo cache entry count exceeds limit"
                );
            }
        }
        Ok(dirs)
    }
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn item_count(
        &self,
    ) -> anyhow::Result<usize> {
        Ok(self.item_dirs()?.len())
    }
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn usage_bytes(
        &self,
    ) -> anyhow::Result<u64> {
        let lock = self.lock()?;
        let result = self.root_size();
        let _ = fs2::FileExt::unlock(&lock);
        result
    }
    pub(super) fn root_size(&self) -> anyhow::Result<u64> {
        let mut entry_bytes = 0u64;
        for dir in self.item_dirs()? {
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                let file = super::files::open_existing_private(&path)?;
                entry_bytes = entry_bytes.saturating_add(file.metadata()?.len());
            }
        }
        let objects = match self.object_directory()? {
            Some(path) => path,
            None => return Ok(entry_bytes),
        };
        let object_entries = bounded_object_entries(&objects)?;
        let object_bytes = object_entries
            .iter()
            .map(|entry| {
                let file = super::files::open_existing_private(&entry.path())?;
                Ok::<u64, anyhow::Error>(file.metadata()?.len())
            })
            .collect::<anyhow::Result<Vec<_>>>()?
            .into_iter()
            .sum::<u64>();
        Ok(entry_bytes.saturating_add(object_bytes))
    }

    pub(super) fn collect_orphan_objects(&self) -> anyhow::Result<()> {
        let objects = match self.object_directory()? {
            Some(path) => path,
            None => return Ok(()),
        };
        let mut referenced = std::collections::HashSet::new();
        for dir in self.item_dirs()? {
            super::files::real_dir(&dir)?;
            let bytes = super::files::read_limited(&dir.join("manifest.json"), 16 * 1024)?;
            let header = serde_json::from_slice::<super::Header>(&bytes)?;
            if let Some(name) = header.archive_object {
                anyhow::ensure!(
                    valid_object_name(&name),
                    "Invalid Cargo cache object reference"
                );
                referenced.insert(name);
            }
        }
        let entries = bounded_object_entries(&objects)?;
        for entry in &entries {
            let path = entry.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with(".stage-") {
                let metadata = fs::symlink_metadata(&path)?;
                anyhow::ensure!(
                    metadata.is_file() && !metadata.file_type().is_symlink(),
                    "Cargo cache object stage is not a regular file"
                );
            } else {
                anyhow::ensure!(valid_object_name(&name), "Invalid Cargo cache object name");
            }
            let _ = super::files::open_existing_private(&path)?;
        }
        for entry in entries {
            let path = entry.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with(".stage-") {
                fs::remove_file(path)?;
            } else {
                if referenced.contains(name.as_ref()) {
                    continue;
                }
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }
    pub(super) fn evict_oldest(&self, protected_entry: Option<&str>) -> anyhow::Result<bool> {
        let mut oldest: Option<(std::time::SystemTime, PathBuf)> = None;
        for path in self.item_dirs()? {
            super::files::real_dir(&path)?;
            if path.file_name().is_some_and(|name| {
                protected_entry.is_some_and(|protected| name.to_string_lossy() == protected)
            }) {
                continue;
            }
            let marker = path.join(".last-used");
            let used = match super::files::open_existing_private(&marker) {
                Ok(file) => file.metadata()?.modified()?,
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
                {
                    fs::symlink_metadata(&path)?.modified()?
                }
                Err(error) => return Err(error),
            };
            if oldest.as_ref().is_none_or(|(time, _)| used < *time) {
                oldest = Some((used, path));
            }
        }
        if let Some((_, path)) = oldest {
            super::files::real_dir(&path)?;
            let mut entry_bytes = 0u64;
            for entry in fs::read_dir(&path)? {
                let file = super::files::open_existing_private(&entry?.path())?;
                entry_bytes = entry_bytes.saturating_add(file.metadata()?.len());
            }
            self.retire_entry(&path)?;
            eprintln!("cargo_artifact_cache result=evicted bytes={entry_bytes}");
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn object_directory(&self) -> anyhow::Result<Option<PathBuf>> {
        let path = self.root.join("objects");
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                super::files::real_dir(&path)?;
                Ok(Some(path))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

fn bounded_object_entries(objects: &std::path::Path) -> anyhow::Result<Vec<fs::DirEntry>> {
    let entries = fs::read_dir(objects)?
        .take(MAX_OBJECTS + 1)
        .collect::<Result<Vec<_>, _>>()?;
    anyhow::ensure!(
        entries.len() <= MAX_OBJECTS,
        "Cargo cache object directory exceeds limit"
    );
    Ok(entries)
}

fn valid_object_name(name: &str) -> bool {
    name.len() == 194
        && name.as_bytes()[64] == b'-'
        && name.as_bytes()[129] == b'-'
        && name
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 64 || i == 129 || b.is_ascii_hexdigit())
}
