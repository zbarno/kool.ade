use std::{fs, path::Path};

pub(super) fn real_dir(path: &Path) -> anyhow::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    anyhow::ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "Cargo cache directory is not private real storage"
    );
    Ok(())
}

pub(super) fn read_limited(path: &Path, max: usize) -> anyhow::Result<Vec<u8>> {
    let file = open_existing_private(path)?;
    let metadata = file.metadata()?;
    anyhow::ensure!(
        metadata.is_file() && metadata.len() <= max as u64,
        "Cargo cache file invalid or oversized"
    );
    use std::io::Read;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= max, "Cargo cache file oversized");
    Ok(bytes)
}

pub(super) fn open_existing_private(path: &Path) -> anyhow::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    anyhow::ensure!(metadata.is_file(), "Cargo cache file is not regular");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        anyhow::ensure!(metadata.nlink() == 1, "Cargo cache file has hard links");
    }
    Ok(file)
}

pub(super) fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    let result: anyhow::Result<()> = (|| {
        private_file(&file)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

pub(super) fn private_file(file: &fs::File) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let metadata = file.metadata()?;
        anyhow::ensure!(
            metadata.is_file() && metadata.nlink() == 1,
            "Cargo cache file is linked"
        );
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

#[cfg(unix)]
pub(super) fn private(path: &Path, dir: bool) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let metadata = fs::symlink_metadata(path)?;
    anyhow::ensure!(
        !metadata.file_type().is_symlink() && (dir == metadata.is_dir()),
        "Cargo cache path type changed"
    );
    if !dir {
        use std::os::unix::fs::MetadataExt;
        anyhow::ensure!(metadata.nlink() == 1, "Cargo cache file has hard links");
    }
    fs::set_permissions(
        path,
        fs::Permissions::from_mode(if dir { 0o700 } else { 0o600 }),
    )?;
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn private(_: &Path, _: bool) -> anyhow::Result<()> {
    Ok(())
}

pub(super) fn touch(path: &Path) -> anyhow::Result<()> {
    let marker = path.join(".last-used");
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = options.open(&marker)?;
    let metadata = file.metadata()?;
    anyhow::ensure!(metadata.is_file(), "Cargo cache marker is not regular");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        anyhow::ensure!(metadata.nlink() == 1, "Cargo cache marker has hard links");
    }
    use std::io::Write;
    file.set_len(0)?;
    (&file).write_all(b"used")?;
    Ok(())
}
