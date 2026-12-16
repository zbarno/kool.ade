use super::{
    CargoArtifactKeyV1, CargoArtifactStore, Header, MAX_ARCHIVE_BYTES, SCHEMA,
    files::{open_existing_private, read_limited, real_dir},
};

impl CargoArtifactStore {
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn contains_available(
        &self,
        key: &CargoArtifactKeyV1,
    ) -> anyhow::Result<bool> {
        let id = key.id()?;
        let scope = key.dependency_id()?;
        let lock = self.lock()?;
        let result = self
            .available_header(&id, &scope, Some(&id))
            .map(|header| header.is_some());
        let _ = fs2::FileExt::unlock(&lock);
        result
    }

    /// Checks metadata for both entries in a successful publication pair.
    /// Full archive validation remains part of each restore. A dependency
    /// fallback alone is not a hit.
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn contains_available_pair(
        &self,
        key: &CargoArtifactKeyV1,
    ) -> anyhow::Result<bool> {
        let exact = key.id()?;
        let dependency = key.dependency_id()?;
        let lock = self.lock()?;
        let result = (|| {
            let exact_header = self.available_header(&exact, &dependency, Some(&exact))?;
            let dependency_header = self.available_header(&dependency, &dependency, None)?;
            let (Some(exact_header), Some(dependency_header)) = (exact_header, dependency_header)
            else {
                return Ok(false);
            };
            Ok(exact_header.archive_object.is_some()
                && exact_header.archive_object == dependency_header.archive_object
                && exact_header.archive_sha256 == dependency_header.archive_sha256
                && exact_header.archive_bytes == dependency_header.archive_bytes)
        })();
        let _ = fs2::FileExt::unlock(&lock);
        result
    }

    fn available_header(
        &self,
        id: &str,
        scope: &str,
        producer: Option<&str>,
    ) -> anyhow::Result<Option<Header>> {
        let dir = self.root.join(id);
        if !dir.exists() {
            return Ok(None);
        }
        real_dir(&dir)?;
        let header: Header =
            serde_json::from_slice(&read_limited(&dir.join("manifest.json"), 16 * 1024)?)?;
        anyhow::ensure!(
            header.schema == SCHEMA
                && header.key == id
                && header.archive_bytes <= MAX_ARCHIVE_BYTES,
            "Cargo cache header mismatch"
        );
        if let Some(object) = &header.archive_object {
            anyhow::ensure!(
                object.starts_with(&format!("{scope}-"))
                    && producer.is_none_or(|producer| {
                        object.starts_with(&format!("{scope}-{producer}-"))
                    })
                    && object.ends_with(&format!("-{}", header.archive_sha256)),
                "Cargo cache object scope mismatch"
            );
        }
        let archive_file = open_existing_private(&self.archive_path(&dir, &header)?)?;
        let metadata = archive_file.metadata()?;
        anyhow::ensure!(
            metadata.is_file()
                && !metadata.file_type().is_symlink()
                && metadata.len() == header.archive_bytes,
            "Cargo cache archive size mismatch"
        );
        Ok(Some(header))
    }
}
