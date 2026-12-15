use std::{fs, path::PathBuf};

use super::CargoArtifactStore;

impl CargoArtifactStore {
    fn item_dirs(&self) -> anyhow::Result<Vec<PathBuf>> {
        Ok(fs::read_dir(&self.root)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().len() == 64)
            })
            .collect())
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
        Ok(self
            .item_dirs()?
            .iter()
            .flat_map(|d| fs::read_dir(d).into_iter().flatten().filter_map(Result::ok))
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum())
    }
    pub(super) fn evict_oldest(&self) -> anyhow::Result<bool> {
        let oldest = self
            .item_dirs()?
            .into_iter()
            .filter_map(|p| {
                fs::metadata(p.join(".last-used"))
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .or_else(|| fs::metadata(&p).ok().and_then(|m| m.modified().ok()))
                    .map(|t| (t, p))
            })
            .min_by_key(|(t, _)| *t);
        if let Some((_, path)) = oldest {
            let entry_bytes = fs::read_dir(&path)?
                .filter_map(Result::ok)
                .filter_map(|entry| entry.metadata().ok())
                .map(|metadata| metadata.len())
                .sum::<u64>();
            fs::remove_dir_all(path)?;
            eprintln!("cargo_artifact_cache result=evicted bytes={entry_bytes}");
            Ok(true)
        } else {
            Ok(false)
        }
    }
}
