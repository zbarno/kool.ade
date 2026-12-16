//! Private bounded storage for app-owned local nextest reports.
use fs2::FileExt;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub(super) const MAX_REPORT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_REPORT_COUNT: usize = 64;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_DIRECTORY_ENTRIES: usize = 256;

pub(super) fn store(staging_root: &Path, execution_id: &str, bytes: &[u8]) -> anyhow::Result<()> {
    crate::execution::contract::validate_identifier(execution_id)?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_REPORT_BYTES,
        "nextest report is too large"
    );
    let staging_metadata = fs::symlink_metadata(staging_root)?;
    anyhow::ensure!(
        staging_metadata.is_dir()
            && !staging_metadata.file_type().is_symlink()
            && staging_metadata.uid() == unsafe { libc::geteuid() }
    );
    let root = staging_root.join("nextest-reports");
    ensure_private_directory(&root)?;
    let lock_path = root.join(".lock");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&lock_path)?;
    let lock_metadata = fs::symlink_metadata(&lock_path)?;
    anyhow::ensure!(
        lock_metadata.is_file()
            && !lock_metadata.file_type().is_symlink()
            && lock_metadata.uid() == unsafe { libc::geteuid() }
            && lock_metadata.permissions().mode() & 0o777 == 0o600
    );
    lock.try_lock_exclusive()?;
    let result = store_locked(&root, execution_id, bytes);
    FileExt::unlock(&lock)?;
    result
}

fn store_locked(root: &Path, execution_id: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let destination = root.join(format!("{execution_id}.xml"));
    anyhow::ensure!(!destination.exists(), "report already retained");
    let mut reports = retained_reports(root)?;
    let mut total: u64 = reports.iter().map(|(_, size, _)| *size).sum();
    while reports.len() >= MAX_REPORT_COUNT
        || total.saturating_add(bytes.len() as u64) > MAX_TOTAL_BYTES
    {
        let (oldest, size, _) = reports.remove(0);
        fs::remove_file(oldest)?;
        total = total.saturating_sub(size);
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&destination)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        let metadata = file.metadata()?;
        anyhow::ensure!(
            metadata.uid() == unsafe { libc::geteuid() }
                && metadata.permissions().mode() & 0o777 == 0o600
        );
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result
}

fn retained_reports(root: &Path) -> anyhow::Result<Vec<(PathBuf, u64, std::time::SystemTime)>> {
    let mut reports = Vec::new();
    for (index, entry) in fs::read_dir(root)?.enumerate() {
        anyhow::ensure!(
            index < MAX_DIRECTORY_ENTRIES,
            "nextest report store has too many directory entries"
        );
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(id) = name.strip_suffix(".xml") else {
            continue;
        };
        if crate::execution::contract::validate_identifier(id).is_err() {
            continue;
        }
        let metadata = fs::symlink_metadata(entry.path())?;
        anyhow::ensure!(metadata.is_file() && !metadata.file_type().is_symlink());
        anyhow::ensure!(
            metadata.uid() == unsafe { libc::geteuid() }
                && metadata.permissions().mode() & 0o777 == 0o600
        );
        anyhow::ensure!(metadata.len() <= MAX_REPORT_BYTES);
        reports.push((entry.path(), metadata.len(), metadata.modified()?));
    }
    reports.sort_by_key(|(_, _, modified)| *modified);
    Ok(reports)
}

fn ensure_private_directory(path: &Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            anyhow::ensure!(metadata.is_dir() && !metadata.file_type().is_symlink());
            anyhow::ensure!(
                metadata.uid() == unsafe { libc::geteuid() }
                    && metadata.permissions().mode() & 0o777 == 0o700
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(false).mode(0o700);
            builder.create(path)?;
        }
        Err(error) => return Err(error.into()),
    }
    let metadata = fs::symlink_metadata(path)?;
    anyhow::ensure!(
        metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.permissions().mode() & 0o777 == 0o700
    );
    Ok(())
}

#[cfg(test)]
#[path = "nextest_report_store/tests.rs"]
mod tests;
