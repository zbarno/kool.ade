use super::super::{CargoArtifactStore, PublicationGuards};
use std::{fs, path::PathBuf};

impl CargoArtifactStore {
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts::store) fn evict_oldest(
        &self,
        protected_entry: Option<&str>,
        guards: &PublicationGuards<'_>,
    ) -> anyhow::Result<bool> {
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        let mut oldest: Option<(std::time::SystemTime, PathBuf)> = None;
        for path in self.item_dirs()? {
            anyhow::ensure!(
                guards.poll(),
                "Cargo artifact publication authorization expired"
            );
            super::super::files::real_dir(&path)?;
            if path.file_name().is_some_and(|name| {
                protected_entry.is_some_and(|protected| name.to_string_lossy() == protected)
            }) {
                continue;
            }
            let marker = path.join(".last-used");
            let used = match super::super::files::open_existing_private(&marker) {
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
            super::super::files::real_dir(&path)?;
            let mut entry_bytes = 0u64;
            for entry in fs::read_dir(&path)? {
                anyhow::ensure!(
                    guards.poll(),
                    "Cargo artifact publication authorization expired"
                );
                let file = super::super::files::open_existing_private(&entry?.path())?;
                entry_bytes = entry_bytes.saturating_add(file.metadata()?.len());
            }
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
            self.retire_entry(&path)?;
            eprintln!("cargo_artifact_cache result=evicted bytes={entry_bytes}");
            Ok(true)
        } else {
            Ok(false)
        }
    }
}
