use super::{
    CargoArtifactKeyV1, CargoArtifactStore, Header, MAX_ARCHIVE_BYTES, MAX_ITEMS, MAX_STORE_BYTES,
    SCHEMA, has_publication_space,
};
use super::{files, validation::validate_archive};
use sha2::{Digest, Sha256};
use std::fs;

impl CargoArtifactStore {
    #[cfg(test)]
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_pair(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
    ) -> anyhow::Result<()> {
        self.put_pair_with_guard(key, archive, || true)
    }

    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_pair_with_guard(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        guard: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        self.put_pair_with_guard_and_space(key, archive, guard, || {
            fs2::available_space(&self.root).map_err(Into::into)
        })
    }

    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_pair_with_guard_and_space(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        guard: impl Fn() -> bool,
        available_space: impl Fn() -> anyhow::Result<u64>,
    ) -> anyhow::Result<()> {
        validate_input(archive)?;
        let exact = key.id()?;
        let dependency = key.dependency_id()?;
        let digest = format!("{:x}", Sha256::digest(archive));
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        let lock = self.lock()?;
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        let result = self
            .put_validated_locked_with_space(&exact, archive, &digest, &guard, &available_space)
            .and_then(|_| {
                self.put_validated_locked_with_space(
                    &dependency,
                    archive,
                    &digest,
                    &guard,
                    &available_space,
                )
            });
        let _ = fs2::FileExt::unlock(&lock);
        result
    }

    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_dependency_with_guard(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        guard: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        validate_input(archive)?;
        let id = key.dependency_id()?;
        let digest = format!("{:x}", Sha256::digest(archive));
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        let lock = self.lock()?;
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        let result = self.put_validated_locked(&id, archive, &digest, &guard);
        let _ = fs2::FileExt::unlock(&lock);
        result
    }

    #[cfg(test)]
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
    ) -> anyhow::Result<()> {
        validate_input(archive)?;
        let id = key.id()?;
        let digest = format!("{:x}", Sha256::digest(archive));
        let lock = self.lock()?;
        let result = self.put_validated_locked(&id, archive, &digest, &|| true);
        let _ = fs2::FileExt::unlock(&lock);
        result
    }

    pub(super) fn put_validated_locked(
        &self,
        id: &str,
        archive: &[u8],
        archive_sha256: &str,
        guard: &impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        self.put_validated_locked_with_space(id, archive, archive_sha256, guard, &|| {
            fs2::available_space(&self.root).map_err(Into::into)
        })
    }

    fn put_validated_locked_with_space(
        &self,
        id: &str,
        archive: &[u8],
        archive_sha256: &str,
        guard: &impl Fn() -> bool,
        available_space: &impl Fn() -> anyhow::Result<u64>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        if self.intact_locked(id).unwrap_or(false) {
            return Ok(());
        }
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        let _ = fs::remove_dir_all(self.root.join(id));
        let header = Header {
            schema: SCHEMA,
            key: id.into(),
            archive_sha256: archive_sha256.into(),
            archive_bytes: archive.len() as u64,
        };
        loop {
            let within_store =
                self.root_size()?.saturating_add(archive.len() as u64) <= MAX_STORE_BYTES;
            let within_items = self.item_count()? < MAX_ITEMS;
            let enough_space = has_publication_space(available_space()?, archive.len() as u64);
            if within_store && within_items && enough_space {
                break;
            }
            anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
            anyhow::ensure!(
                self.evict_oldest()?,
                "Insufficient space for private Cargo cache entry"
            );
        }
        let staging = self.root.join(format!(
            ".stage-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir(&staging)?;
        files::private(&staging, true)?;
        let result: anyhow::Result<()> = (|| {
            files::write_private(
                &staging.join("manifest.json"),
                &serde_json::to_vec(&header)?,
            )?;
            files::write_private(&staging.join("target.tar.gz"), archive)?;
            files::touch(&staging)?;
            anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
            fs::rename(&staging, self.root.join(id))?;
            Ok(())
        })();
        let _ = fs::remove_dir_all(staging);
        result?;
        while self.root_size()? > MAX_STORE_BYTES {
            anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
            if !self.evict_oldest()? {
                break;
            }
        }
        Ok(())
    }

    fn intact_locked(&self, id: &str) -> anyhow::Result<bool> {
        let dir = self.root.join(id);
        if !dir.exists() {
            return Ok(false);
        }
        files::real_dir(&dir)?;
        let header: Header =
            serde_json::from_slice(&files::read_limited(&dir.join("manifest.json"), 16 * 1024)?)?;
        let archive = files::read_limited(&dir.join("target.tar.gz"), MAX_ARCHIVE_BYTES as usize)?;
        anyhow::ensure!(
            header.schema == SCHEMA
                && header.key == id
                && header.archive_bytes == archive.len() as u64,
            "Cargo cache header mismatch"
        );
        Ok(format!("{:x}", Sha256::digest(&archive)) == header.archive_sha256)
    }
}

fn validate_input(archive: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        archive.len() as u64 <= MAX_ARCHIVE_BYTES,
        "Cargo target archive exceeds limit"
    );
    validate_archive(archive)
}
