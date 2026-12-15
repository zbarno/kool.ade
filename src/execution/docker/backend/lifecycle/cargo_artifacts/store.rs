use super::CargoArtifactKeyV1;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
mod files;
use files::{open_existing_private, private, private_file, read_limited, real_dir, touch};
mod validation;
pub(super) use validation::validate_archive;
mod publish;
mod retention;
#[cfg(test)]
mod tests;

pub(super) const MAX_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const SCHEMA: u16 = 1;
const MAX_STORE_BYTES: u64 = 24 * 1024 * 1024 * 1024;
const FREE_SPACE_SAFETY_HEADROOM_BYTES: u64 = 1024 * 1024 * 1024;
const FREE_SPACE_RESERVE_BYTES: u64 =
    crate::execution::docker::prerequisites::DEFAULT_MINIMUM_FREE_BYTES
        + FREE_SPACE_SAFETY_HEADROOM_BYTES;
const MAX_ITEMS: usize = 48;

fn has_publication_space(available_bytes: u64, archive_bytes: u64) -> bool {
    available_bytes >= FREE_SPACE_RESERVE_BYTES.saturating_add(archive_bytes)
}

#[derive(Clone, Debug)]
pub(super) struct CargoArtifactStore {
    pub(super) root: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    schema: u16,
    key: String,
    archive_sha256: String,
    archive_bytes: u64,
}

impl CargoArtifactStore {
    pub(super) fn app_default() -> Self {
        Self {
            root: crate::persistence::state_root().join("cargo-artifacts"),
        }
    }

    #[cfg(test)]
    pub(super) fn at(root: PathBuf) -> Self {
        Self { root }
    }

    pub(super) fn get(&self, key: &CargoArtifactKeyV1) -> anyhow::Result<Option<Vec<u8>>> {
        let id = key.id()?;
        let lock = self.lock()?;
        let result = self.get_locked(&id);
        let output = match result {
            Ok(value) => Ok(value),
            Err(_) => {
                let _ = fs::remove_dir_all(self.root.join(&id));
                Ok(None)
            }
        };
        let _ = fs2::FileExt::unlock(&lock);
        output
    }

    pub(super) fn contains_available(&self, key: &CargoArtifactKeyV1) -> anyhow::Result<bool> {
        let id = key.id()?;
        let lock = self.lock()?;
        let result: anyhow::Result<bool> = (|| {
            let dir = self.root.join(&id);
            if !dir.exists() {
                return Ok(false);
            }
            real_dir(&dir)?;
            let header: Header =
                serde_json::from_slice(&read_limited(&dir.join("manifest.json"), 16 * 1024)?)?;
            let archive = dir.join("target.tar.gz");
            let metadata = fs::symlink_metadata(&archive)?;
            anyhow::ensure!(
                metadata.is_file()
                    && !metadata.file_type().is_symlink()
                    && header.schema == SCHEMA
                    && header.key == id
                    && header.archive_bytes == metadata.len()
                    && metadata.len() <= MAX_ARCHIVE_BYTES,
                "Cargo cache header mismatch"
            );
            Ok(true)
        })();
        let _ = fs2::FileExt::unlock(&lock);
        result
    }

    /// Exact-source entries retain workspace outputs. Dependency-layer
    /// entries refresh workspace source mtimes before the user command.
    pub(super) fn get_reusable(
        &self,
        key: &CargoArtifactKeyV1,
    ) -> anyhow::Result<Option<(Vec<u8>, bool)>> {
        if let Some(archive) = self.get(key)? {
            return Ok(Some((archive, true)));
        }
        let id = key.dependency_id()?;
        let lock = self.lock()?;
        let result = self.get_locked(&id);
        let output = match result {
            Ok(Some(archive)) => Ok(Some((archive, false))),
            Ok(None) => Ok(None),
            Err(_) => {
                let _ = fs::remove_dir_all(self.root.join(id));
                Ok(None)
            }
        };
        let _ = fs2::FileExt::unlock(&lock);
        output
    }

    fn get_locked(&self, id: &str) -> anyhow::Result<Option<Vec<u8>>> {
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
        let archive = read_limited(&dir.join("target.tar.gz"), MAX_ARCHIVE_BYTES as usize)?;
        anyhow::ensure!(
            archive.len() as u64 == header.archive_bytes
                && format!("{:x}", Sha256::digest(&archive)) == header.archive_sha256,
            "Cargo cache archive integrity mismatch"
        );
        validate_archive(&archive)?;
        touch(&dir)?;
        Ok(Some(archive))
    }

    fn lock(&self) -> anyhow::Result<fs::File> {
        anyhow::ensure!(
            !crate::persistence::is_inside_git_worktree(&self.root),
            "Cargo artifact cache cannot be inside a Git worktree"
        );
        if self.root.exists() {
            real_dir(&self.root)?;
        } else {
            fs::create_dir_all(&self.root)?;
        }
        private(&self.root, true)?;
        let path = self.root.join(".lock");
        let file = match open_existing_private(&path) {
            Ok(file) => file,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
            {
                let mut options = fs::OpenOptions::new();
                options.create_new(true).read(true).write(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options
                        .mode(0o600)
                        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
                }
                match options.open(&path) {
                    Ok(file) => file,
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        open_existing_private(&path)?
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Err(error) => return Err(error),
        };
        private_file(&file)?;
        fs2::FileExt::lock_exclusive(&file)?;
        for entry in fs::read_dir(&self.root)? {
            let path = entry?.path();
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(".stage-"))
            {
                let metadata = fs::symlink_metadata(&path)?;
                if metadata.is_dir() && !metadata.file_type().is_symlink() {
                    fs::remove_dir_all(path)?;
                } else {
                    fs::remove_file(path)?;
                }
            }
        }
        Ok(file)
    }
}
