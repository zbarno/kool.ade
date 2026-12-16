use super::{CargoArtifactStore, Header, MAX_ARCHIVE_BYTES, PublicationGuards, SCHEMA, files};
use sha2::{Digest, Sha256};
use std::fs;

impl CargoArtifactStore {
    pub(super) fn intact_locked(
        &self,
        id: &str,
        scope: &str,
        producer: Option<&str>,
    ) -> anyhow::Result<bool> {
        let dir = self.root.join(id);
        if !dir.exists() {
            return Ok(false);
        }
        files::real_dir(&dir)?;
        let header: Header =
            serde_json::from_slice(&files::read_limited(&dir.join("manifest.json"), 16 * 1024)?)?;
        anyhow::ensure!(
            header.schema == SCHEMA
                && header.key == id
                && header.archive_bytes <= MAX_ARCHIVE_BYTES,
            "Cargo cache header mismatch"
        );
        if let Some(object) = &header.archive_object {
            anyhow::ensure!(
                object.starts_with(&format!("{scope}-")),
                "Cargo cache object scope mismatch"
            );
            if let Some(producer) = producer {
                anyhow::ensure!(
                    object.starts_with(&format!("{scope}-{producer}-")),
                    "Cargo cache object producer mismatch"
                );
            }
            anyhow::ensure!(
                object.ends_with(&format!("-{}", header.archive_sha256)),
                "Cargo cache object digest mismatch"
            );
        }
        let archive = files::read_limited(
            &self.archive_path(&dir, &header)?,
            MAX_ARCHIVE_BYTES as usize,
        )?;
        anyhow::ensure!(
            header.archive_bytes == archive.len() as u64,
            "Cargo cache header mismatch"
        );
        Ok(format!("{:x}", Sha256::digest(&archive)) == header.archive_sha256)
    }

    pub(super) fn object_metadata_matches(&self, name: &str, bytes: u64) -> anyhow::Result<bool> {
        if !self.object_path_exists(name)? {
            return Ok(false);
        }
        let path = self.root.join("objects").join(name);
        let metadata = fs::symlink_metadata(&path)?;
        anyhow::ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Cargo cache object is not a regular file"
        );
        let file = files::open_existing_private(&path)?;
        Ok(file.metadata()?.len() == bytes)
    }

    pub(super) fn object_path_exists(&self, name: &str) -> anyhow::Result<bool> {
        let objects = self.root.join("objects");
        match fs::symlink_metadata(&objects) {
            Ok(_) => files::real_dir(&objects)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        }
        match fs::symlink_metadata(objects.join(name)) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn valid_object(
        &self,
        name: &str,
        digest: &str,
        bytes: u64,
        guards: &PublicationGuards<'_>,
    ) -> anyhow::Result<bool> {
        const POLL_INTERVAL: u64 = 16 * 1024 * 1024;
        const FULL_GUARD_INTERVAL: u64 = 256 * 1024 * 1024;
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        if !self.object_path_exists(name)? {
            return Ok(false);
        }
        let path = self.root.join("objects").join(name);
        let metadata = fs::symlink_metadata(&path)?;
        anyhow::ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Cargo cache object is not a regular file"
        );
        let file = files::open_existing_private(&path)?;
        let length = file.metadata()?.len();
        if length > MAX_ARCHIVE_BYTES || length != bytes {
            return Ok(false);
        }
        let mut file = file;
        let mut hasher = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        let mut read_total = 0_u64;
        let mut next_poll = POLL_INTERVAL;
        let mut next_full_guard = FULL_GUARD_INTERVAL;
        loop {
            let read = std::io::Read::read(&mut file, &mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            read_total = read_total.saturating_add(read as u64);
            anyhow::ensure!(
                read_total <= MAX_ARCHIVE_BYTES,
                "Cargo cache object exceeds archive limit"
            );
            if read_total >= next_poll {
                anyhow::ensure!(
                    guards.poll(),
                    "Cargo artifact publication authorization expired"
                );
                next_poll = next_poll.saturating_add(POLL_INTERVAL);
            }
            if read_total >= next_full_guard {
                anyhow::ensure!(
                    guards.verify(),
                    "Cargo artifact publication authorization expired"
                );
                next_full_guard = next_full_guard.saturating_add(FULL_GUARD_INTERVAL);
            }
        }
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        Ok(read_total == bytes && format!("{:x}", hasher.finalize()) == digest)
    }

    pub(super) fn remove_regular_object(&self, name: &str) -> anyhow::Result<()> {
        let path = self.root.join("objects").join(name);
        let metadata = fs::symlink_metadata(&path)?;
        anyhow::ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Cargo cache object is not a regular file"
        );
        let _ = files::open_existing_private(&path)?;
        fs::remove_file(path)?;
        Ok(())
    }
}
