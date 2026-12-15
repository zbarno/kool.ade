use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const DIRECTORY: &str = "verification-recovery";
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub(super) fn write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Recovery candidate has no parent"))?;
    private_directory(directory)?;
    let identity = directory_identity(directory)?;
    let (temp, mut file) = create_private_temp(path)?;
    let result = (|| -> anyhow::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        ensure_directory_identity(directory, &identity)?;
        fs::rename(&temp, path)?;
        #[cfg(unix)]
        fs::File::open(directory)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub(super) fn read(path: &Path, limit: usize) -> anyhow::Result<Option<Vec<u8>>> {
    let Some(directory) = path.parent() else {
        anyhow::bail!("Recovery candidate has no parent")
    };
    if !validate_directory(directory)? {
        return Ok(None);
    }
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > limit as u64 {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Ok(None);
        }
    }
    Ok(Some(fs::read(path)?))
}

pub(super) fn remove(path: &Path) -> anyhow::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Recovery candidate has no parent"))?;
    if !validate_directory(directory)? {
        return Ok(());
    }
    let identity = directory_identity(directory)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() || metadata.file_type().is_symlink() => {
            ensure_directory_identity(directory, &identity)?;
            fs::remove_file(path)?
        }
        Ok(_) => anyhow::bail!("Recovery candidate path is not a regular file"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn create_private_temp(path: &Path) -> anyhow::Result<(PathBuf, fs::File)> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Recovery candidate has no parent"))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    for _ in 0..128 {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".{name}.{}-{id}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temp) {
            Ok(file) => return Ok((temp, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    anyhow::bail!("Could not allocate private verification recovery file")
}

#[derive(Debug)]
struct DirectoryIdentity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

fn directory_identity(directory: &Path) -> anyhow::Result<DirectoryIdentity> {
    let metadata = fs::symlink_metadata(directory)?;
    anyhow::ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "Recovery directory changed"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(DirectoryIdentity {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
    #[cfg(not(unix))]
    Ok(DirectoryIdentity {})
}

fn ensure_directory_identity(directory: &Path, expected: &DirectoryIdentity) -> anyhow::Result<()> {
    let current = directory_identity(directory)?;
    #[cfg(unix)]
    anyhow::ensure!(
        current.device == expected.device && current.inode == expected.inode,
        "Recovery directory changed during operation"
    );
    #[cfg(not(unix))]
    let _ = (current, expected);
    Ok(())
}

fn validate_directory(directory: &Path) -> anyhow::Result<bool> {
    match fs::symlink_metadata(directory) {
        Ok(metadata) => {
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Ok(false);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o077 != 0 {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn private_directory(directory: &Path) -> anyhow::Result<()> {
    if !validate_directory(directory)? {
        if directory.exists() {
            anyhow::bail!("Verification recovery path is not a private directory");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700).create(directory)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(directory)?;
    }
    anyhow::ensure!(
        directory.file_name().and_then(|name| name.to_str()) == Some(DIRECTORY),
        "Unexpected recovery directory"
    );
    anyhow::ensure!(
        validate_directory(directory)?,
        "Verification recovery directory permissions are not private"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn writes_recovery_file_with_exact_private_mode() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(DIRECTORY);
        let path = directory.join("accepted-report.json");
        write(&path, b"private").unwrap();
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_recovery_directory_is_never_read_written_or_removed_through() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        fs::create_dir(&target).unwrap();
        let file = target.join("accepted-report.json");
        fs::write(&file, b"keep").unwrap();
        let recovery = root.path().join(DIRECTORY);
        symlink(&target, &recovery).unwrap();
        let candidate = recovery.join("accepted-report.json");

        assert!(read(&candidate, 100).unwrap().is_none());
        assert!(write(&candidate, b"replace").is_err());
        remove(&candidate).unwrap();
        assert_eq!(fs::read(file).unwrap(), b"keep");
    }
}
