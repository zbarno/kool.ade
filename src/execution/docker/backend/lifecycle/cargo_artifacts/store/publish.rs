use super::{
    CargoArtifactStore, FREE_SPACE_RESERVE_BYTES, Header, MAX_ITEMS, MAX_STORE_BYTES, SCHEMA,
    has_publication_space,
};
use super::{PublicationGuards, files};
use std::fs;
mod paired;
mod single;

struct PublicationOptions<'a, Space> {
    available_space: &'a Space,
    object: Option<&'a str>,
    scope: &'a str,
    producer: Option<&'a str>,
    protected_entry: Option<&'a str>,
    recover: bool,
}

impl CargoArtifactStore {
    #[cfg(test)]
    pub(super) fn put_validated_locked(
        &self,
        id: &str,
        archive: &[u8],
        archive_sha256: &str,
        guard: &impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        let guards = PublicationGuards {
            full: guard,
            poll: guard,
        };
        self.put_validated_locked_with_guards(id, archive, archive_sha256, &guards)
    }

    pub(super) fn put_validated_locked_with_guards(
        &self,
        id: &str,
        archive: &[u8],
        archive_sha256: &str,
        guards: &PublicationGuards<'_>,
    ) -> anyhow::Result<()> {
        self.put_validated_locked_with_space(
            id,
            archive,
            archive_sha256,
            guards,
            PublicationOptions {
                available_space: &|| fs2::available_space(&self.root).map_err(Into::into),
                object: None,
                scope: id,
                producer: None,
                protected_entry: None,
                recover: true,
            },
        )
    }

    fn put_validated_locked_with_space(
        &self,
        id: &str,
        archive: &[u8],
        archive_sha256: &str,
        guards: &PublicationGuards<'_>,
        options: PublicationOptions<'_, impl Fn() -> anyhow::Result<u64>>,
    ) -> anyhow::Result<()> {
        let available_space = options.available_space;
        let object = options.object;
        let scope = options.scope;
        let producer = options.producer;
        let protected_entry = options.protected_entry;
        let recover = options.recover;
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        if recover {
            self.recover_invalid_manifests(guards)?;
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
        }
        match self.intact_locked(id, scope, producer) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) if super::has_transient_io_error(&error) => return Err(error),
            Err(_) => {}
        }
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        self.retire_entry(&self.root.join(id))?;
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        if recover {
            self.collect_orphan_objects_with_guards(guards)?;
        }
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
            object_valid = self.valid_object(name, archive_sha256, archive.len() as u64, guards)?;
            if !object_valid {
                anyhow::ensure!(
                    guards.verify(),
                    "Cargo artifact publication authorization expired"
                );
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
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
            anyhow::ensure!(
                self.evict_oldest(protected_entry, guards)?,
                "Insufficient space for private Cargo cache entry"
            );
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
            self.collect_orphan_objects_with_guards(guards)?;
            if object_valid
                && let Some(name) = object
                && !self.object_path_exists(name)?
            {
                object_valid = false;
            }
        }
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        let staging = self.root.join(format!(
            ".stage-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir(&staging)?;
        let result: anyhow::Result<()> = (|| {
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
            files::private(&staging, true)?;
            files::write_private(
                &staging.join("manifest.json"),
                &serde_json::to_vec(&header)?,
            )?;
            if let Some(name) = object {
                let objects = self.root.join("objects");
                if !objects.exists() {
                    anyhow::ensure!(
                        guards.verify(),
                        "Cargo artifact publication authorization expired"
                    );
                    fs::create_dir(&objects)?;
                    anyhow::ensure!(
                        guards.verify(),
                        "Cargo artifact publication authorization expired"
                    );
                    files::private(&objects, true)?;
                }
                files::real_dir(&objects)?;
                let path = objects.join(name);
                let object_valid =
                    if object_valid && self.object_metadata_matches(name, archive.len() as u64)? {
                        true
                    } else {
                        self.valid_object(name, archive_sha256, archive.len() as u64, guards)?
                    };
                if !object_valid {
                    if self.object_path_exists(name)? {
                        anyhow::ensure!(
                            guards.verify(),
                            "Cargo artifact publication authorization expired"
                        );
                        self.remove_regular_object(name)?;
                    }
                    let stage = objects.join(format!(".stage-{}", uuid::Uuid::new_v4().simple()));
                    anyhow::ensure!(
                        guards.verify(),
                        "Cargo artifact publication authorization expired"
                    );
                    files::write_private(&stage, archive)?;
                    let promotion = (|| {
                        anyhow::ensure!(
                            guards.verify(),
                            "Cargo artifact publication authorization expired"
                        );
                        fs::rename(&stage, path)?;
                        Ok(())
                    })();
                    if promotion.is_err() {
                        let _ = fs::remove_file(&stage);
                    }
                    promotion?;
                }
            } else {
                anyhow::ensure!(
                    guards.verify(),
                    "Cargo artifact publication authorization expired"
                );
                files::write_private(&staging.join("target.tar.gz"), archive)?;
            }
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
            files::touch(&staging)?;
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
            fs::rename(&staging, self.root.join(id))?;
            Ok(())
        })();
        let _ = fs::remove_dir_all(staging);
        result?;
        while self.root_size()? > MAX_STORE_BYTES {
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
            if !self.evict_oldest(protected_entry, guards)? {
                break;
            }
            self.collect_orphan_objects_with_guards(guards)?;
        }
        Ok(())
    }
}
