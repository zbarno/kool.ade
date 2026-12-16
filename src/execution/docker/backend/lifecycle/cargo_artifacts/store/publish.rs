use super::{
    CargoArtifactKeyV1, CargoArtifactStore, FREE_SPACE_RESERVE_BYTES, Header, MAX_ARCHIVE_BYTES,
    MAX_ITEMS, MAX_STORE_BYTES, SCHEMA, has_publication_space,
};
use super::{files, validation::validate_archive};
use sha2::{Digest, Sha256};
use std::fs;

struct PublicationOptions<'a, Space> {
    available_space: &'a Space,
    object: Option<&'a str>,
    scope: &'a str,
    producer: Option<&'a str>,
    protected_entry: Option<&'a str>,
}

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
        let object = format!("{dependency}-{exact}-{digest}");
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        let lock = self.lock()?;
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        let result = self
            .put_validated_locked_with_space(
                &exact,
                archive,
                &digest,
                &guard,
                PublicationOptions {
                    available_space: &available_space,
                    object: Some(&object),
                    scope: &dependency,
                    producer: Some(&exact),
                    protected_entry: None,
                },
            )
            .and_then(|_| {
                self.put_validated_locked_with_space(
                    &dependency,
                    archive,
                    &digest,
                    &guard,
                    PublicationOptions {
                        available_space: &available_space,
                        object: Some(&object),
                        scope: &dependency,
                        producer: None,
                        protected_entry: Some(&exact),
                    },
                )
            });
        if result.is_ok() {
            self.collect_orphan_objects()?;
        }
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
        self.put_validated_locked_with_space(
            id,
            archive,
            archive_sha256,
            guard,
            PublicationOptions {
                available_space: &|| fs2::available_space(&self.root).map_err(Into::into),
                object: None,
                scope: id,
                producer: None,
                protected_entry: None,
            },
        )
    }

    fn put_validated_locked_with_space(
        &self,
        id: &str,
        archive: &[u8],
        archive_sha256: &str,
        guard: &impl Fn() -> bool,
        options: PublicationOptions<'_, impl Fn() -> anyhow::Result<u64>>,
    ) -> anyhow::Result<()> {
        let available_space = options.available_space;
        let object = options.object;
        let scope = options.scope;
        let producer = options.producer;
        let protected_entry = options.protected_entry;
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        self.recover_invalid_manifests()?;
        match self.intact_locked(id, scope, producer) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) if super::has_transient_io_error(&error) => return Err(error),
            Err(_) => {}
        }
        anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
        self.retire_entry(&self.root.join(id))?;
        self.collect_orphan_objects()?;
        let header = Header {
            schema: SCHEMA,
            key: id.into(),
            archive_sha256: archive_sha256.into(),
            archive_bytes: archive.len() as u64,
            archive_object: object.map(str::to_string),
        };
        let manifest = serde_json::to_vec(&header)?;
        let mut object_valid = false;
        if let Some(name) = object
            && self.object_path_exists(name)?
        {
            object_valid = self.valid_object(name, archive_sha256, archive.len() as u64)?;
            if !object_valid {
                self.remove_regular_object(name)?;
            }
        }
        loop {
            let archive_bytes = if object_valid {
                0
            } else {
                archive.len() as u64
            };
            let new_bytes = archive_bytes
                .saturating_add(manifest.len() as u64)
                .saturating_add(b"used".len() as u64);
            let current_size = self.root_size()?;
            let within_store = current_size.saturating_add(new_bytes) <= MAX_STORE_BYTES;
            let within_items = self.item_count()? < MAX_ITEMS;
            let available = available_space()?;
            let enough_space = has_publication_space(available, new_bytes);
            anyhow::ensure!(
                enough_space
                    || available.saturating_add(current_size)
                        >= FREE_SPACE_RESERVE_BYTES.saturating_add(new_bytes),
                "Insufficient space for private Cargo cache entry"
            );
            if within_store && within_items && enough_space {
                break;
            }
            anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
            anyhow::ensure!(
                self.evict_oldest(protected_entry)?,
                "Insufficient space for private Cargo cache entry"
            );
            self.collect_orphan_objects()?;
            if object_valid
                && let Some(name) = object
                && !self.object_path_exists(name)?
            {
                object_valid = false;
            }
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
            if let Some(name) = object {
                let objects = self.root.join("objects");
                if !objects.exists() {
                    fs::create_dir(&objects)?;
                    files::private(&objects, true)?;
                }
                files::real_dir(&objects)?;
                let path = objects.join(name);
                if !self.valid_object(name, archive_sha256, archive.len() as u64)? {
                    if self.object_path_exists(name)? {
                        self.remove_regular_object(name)?;
                    }
                    let stage = objects.join(format!(".stage-{}", uuid::Uuid::new_v4().simple()));
                    files::write_private(&stage, archive)?;
                    fs::rename(stage, path)?;
                }
            } else {
                files::write_private(&staging.join("target.tar.gz"), archive)?;
            }
            files::touch(&staging)?;
            anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
            fs::rename(&staging, self.root.join(id))?;
            Ok(())
        })();
        let _ = fs::remove_dir_all(staging);
        result?;
        while self.root_size()? > MAX_STORE_BYTES {
            anyhow::ensure!(guard(), "Cargo artifact publication authorization expired");
            if !self.evict_oldest(protected_entry)? {
                break;
            }
            self.collect_orphan_objects()?;
        }
        Ok(())
    }
}

fn validate_input(archive: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        archive.len() as u64 <= MAX_ARCHIVE_BYTES,
        "Cargo target archive exceeds limit"
    );
    validate_archive(archive)
}
