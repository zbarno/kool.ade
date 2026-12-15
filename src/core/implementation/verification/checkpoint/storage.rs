use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub(super) fn save(root: &Path, key: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let directory = private_checkpoint_directory(root)?;
    let target = directory.join(format!("{key}.json"));
    for _ in 0..128 {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(".{key}.{}-{id}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match options.open(&temporary) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        };
        let result = (|| -> anyhow::Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            private_checkpoint_directory(root)?;
            fs::rename(&temporary, &target)?;
            #[cfg(unix)]
            fs::File::open(&directory)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        return result;
    }
    anyhow::bail!("Could not allocate a private verification checkpoint receipt")
}

fn private_checkpoint_directory(root: &Path) -> anyhow::Result<PathBuf> {
    let directory = root.join("verification-checkpoints");
    match fs::symlink_metadata(&directory) {
        Ok(metadata) => {
            anyhow::ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "Verification checkpoint path is not a private directory"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                anyhow::ensure!(
                    metadata.permissions().mode() & 0o077 == 0,
                    "Verification checkpoint directory permissions are not private"
                );
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = fs::DirBuilder::new();
                builder.mode(0o700).create(&directory)?;
            }
            #[cfg(not(unix))]
            fs::create_dir(&directory)?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(directory)
}
