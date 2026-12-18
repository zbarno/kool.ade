use super::CargoArtifactKeyV1;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
mod files;
use files::{open_existing_private, private, private_file, read_limited, real_dir, touch};
mod availability;
mod objects;
mod recovery;
mod validation;
pub(super) use validation::validate_archive;
#[cfg(test)]
pub(super) use validation::validate_archive_with_guards;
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

pub(super) struct PublicationGuards<'a> {
    pub(super) full: &'a dyn Fn() -> bool,
    pub(super) poll: &'a dyn Fn() -> bool,
}

impl PublicationGuards<'_> {
    pub(super) fn verify(&self) -> bool {
        (self.full)() && (self.poll)()
    }

    pub(super) fn poll(&self) -> bool {
        (self.poll)()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    schema: u16,
    key: String,
    archive_sha256: String,
    archive_bytes: u64,
    #[serde(default)]
    archive_object: Option<String>,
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
        let scope = key.dependency_id()?;
        let lock = self.lock()?;
        let result = self.get_locked(&id, Some(&scope), Some(&id));
        let output = match result {
            Ok(value) => Ok(value),
            Err(error) if !has_transient_io_error(&error) => {
                let _ = self.retire_entry(&self.root.join(&id));
                let _ = self.collect_orphan_objects();
                Ok(None)
            }
            Err(_) => Ok(None),
        };
        let _ = fs2::FileExt::unlock(&lock);
        output
    }

    pub(super) fn has_valid_dependency_layer(
        &self,
        key: &CargoArtifactKeyV1,
    ) -> anyhow::Result<bool> {
        let id = key.dependency_id()?;
        let lock = self.lock()?;
        let result = self.intact_locked(&id, &id, None);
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
        if let Some(producer) = key.exact_nextest_producer()
            && let Some(archive) = self.get(&producer)?
        {
            return Ok(Some((archive, false)));
        }
        if let Some(producer) = super::report_handoff::lookup(&self.root, key)
            && let Some(archive) = self.get(&producer)?
        {
            return Ok(Some((archive, false)));
        }
        let id = key.dependency_id()?;
        let lock = self.lock()?;
        let alias = self.get_locked(&id, Some(&id), None);
        let clean_alias_miss = match alias {
            Ok(Some(archive)) => {
                let _ = fs2::FileExt::unlock(&lock);
                return Ok(Some((archive, false)));
            }
            Ok(None) => match self.recent_exact_producer_locked(&id) {
                Ok(Some(recovered)) => {
                    let _ = fs2::FileExt::unlock(&lock);
                    return Ok(Some(recovered));
                }
                Ok(None) => true,
                Err(_) => {
                    let _ = fs2::FileExt::unlock(&lock);
                    return Ok(None);
                }
            },
            Err(error) => {
                // Retire a permanently invalid dependency alias before failing closed.
                if !has_transient_io_error(&error) {
                    let _ = self.retire_entry(&self.root.join(&id));
                    let _ = self.collect_orphan_objects();
                }
                let _ = fs2::FileExt::unlock(&lock);
                return Ok(None);
            }
        };
        let _ = fs2::FileExt::unlock(&lock);
        debug_assert!(clean_alias_miss);
        let Some(producer) = key.focused_test_nextest_producer() else {
            return Ok(None);
        };
        self.get(&producer)
            .map(|archive| archive.map(|archive| (archive, false)))
    }

    fn get_locked(
        &self,
        id: &str,
        scope: Option<&str>,
        producer: Option<&str>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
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
                scope.is_some_and(|scope| object.starts_with(&format!("{scope}-")))
                    && producer.is_none_or(|producer| {
                        scope.is_some_and(|scope| {
                            object.starts_with(&format!("{scope}-{producer}-"))
                        })
                    })
                    && object.ends_with(&format!("-{}", header.archive_sha256)),
                "Cargo cache object scope mismatch"
            );
        }
        let archive = read_limited(
            &self.archive_path(&dir, &header)?,
            MAX_ARCHIVE_BYTES as usize,
        )?;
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
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(".stage-"))
                    && let Ok(metadata) = fs::symlink_metadata(&path)
                {
                    if metadata.is_dir() && !metadata.file_type().is_symlink() {
                        let _ = fs::remove_dir_all(path);
                    } else {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
        Ok(file)
    }

    fn archive_path(&self, dir: &std::path::Path, header: &Header) -> anyhow::Result<PathBuf> {
        match &header.archive_object {
            Some(name) => {
                anyhow::ensure!(
                    name.len() == 194
                        && name.as_bytes()[64] == b'-'
                        && name.as_bytes()[129] == b'-'
                        && name
                            .bytes()
                            .enumerate()
                            .all(|(i, b)| i == 64 || i == 129 || b.is_ascii_hexdigit()),
                    "Invalid Cargo cache object reference"
                );
                let objects = self.root.join("objects");
                real_dir(&objects)?;
                Ok(objects.join(name))
            }
            None => Ok(dir.join("target.tar.gz")),
        }
    }
}

fn has_transient_io_error(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() != std::io::ErrorKind::NotFound)
    })
}
