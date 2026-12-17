use super::super::super::Runner;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
};

const MAX_STATUS_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DIFF_BYTES: u64 = 256 * 1024 * 1024;
const MAX_INPUT_BYTES: u64 = 256 * 1024 * 1024;
const MAX_UNTRACKED_FILES: usize = 100_000;

pub(in crate::core::implementation) fn revision(
    runner: &Runner,
    temp_dir: &Path,
    repository: &Path,
) -> anyhow::Result<String> {
    let head = runner.git(repository, &["rev-parse", "HEAD"])?;
    let suffix = uuid::Uuid::new_v4();
    let status_path = temp_dir.join(format!(".verification-status-{suffix}.tmp"));
    let diff_path = temp_dir.join(format!(".verification-diff-{suffix}.tmp"));
    let _cleanup = TemporaryFiles([status_path.clone(), diff_path.clone()]);
    runner.git_to_file_bounded(
        repository,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
        ],
        &status_path,
        MAX_STATUS_BYTES,
    )?;
    runner.git_to_file_bounded(
        repository,
        &[
            "-c",
            "diff.autoRefreshIndex=false",
            "--no-optional-locks",
            "diff",
            "--binary",
            "HEAD",
        ],
        &diff_path,
        MAX_DIFF_BYTES,
    )?;
    let status = fs::read(&status_path)?;
    let mut hash = Sha256::new();
    hash_field(&mut hash, b"accepted-verification-input-v1");
    hash_field(&mut hash, head.as_bytes());
    hash_field(&mut hash, &status);
    hash_file(&mut hash, &diff_path, MAX_DIFF_BYTES)?;
    let mut total_bytes = fs::metadata(&diff_path)?.len();
    let mut entries = 0;
    for record in status.split(|byte| *byte == 0) {
        if let Some(path_bytes) = record.strip_prefix(b"?? ") {
            entries += 1;
            anyhow::ensure!(
                entries <= MAX_UNTRACKED_FILES,
                "Task changes exceed verification recovery file limit"
            );
            let path = relative_path(path_bytes)?;
            let full_path = repository.join(path);
            let metadata = fs::symlink_metadata(&full_path)?;
            hash_field(&mut hash, path_bytes);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                hash_field(&mut hash, &metadata.permissions().mode().to_be_bytes());
            }
            if metadata.file_type().is_symlink() {
                hash_field(&mut hash, b"symlink");
                let target = fs::read_link(full_path)?;
                #[cfg(unix)]
                {
                    use std::os::unix::ffi::OsStrExt;
                    hash_field(&mut hash, target.as_os_str().as_bytes());
                }
                #[cfg(not(unix))]
                hash_field(&mut hash, target.to_string_lossy().as_bytes());
            } else if metadata.is_file() {
                hash_field(&mut hash, b"file");
                total_bytes = total_bytes.saturating_add(metadata.len());
                anyhow::ensure!(
                    total_bytes <= MAX_INPUT_BYTES,
                    "Task changes exceed verification recovery byte limit"
                );
                hash_file(&mut hash, &full_path, MAX_INPUT_BYTES)?;
            } else {
                anyhow::bail!("Unsupported untracked input in verification recovery binding");
            }
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn relative_path(bytes: &[u8]) -> anyhow::Result<PathBuf> {
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    };
    #[cfg(not(unix))]
    let path = PathBuf::from(std::str::from_utf8(bytes)?);
    anyhow::ensure!(
        !path.as_os_str().is_empty()
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "Invalid untracked path in verification recovery binding"
    );
    Ok(path)
}

fn hash_file(hash: &mut Sha256, path: &Path, limit: u64) -> anyhow::Result<()> {
    let metadata = fs::metadata(path)?;
    anyhow::ensure!(
        metadata.is_file() && metadata.len() <= limit,
        "Verification recovery input file exceeds limit"
    );
    hash_field(hash, &metadata.len().to_be_bytes());
    let mut file = File::open(path)?;
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(())
}

fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

struct TemporaryFiles([PathBuf; 2]);

impl Drop for TemporaryFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}
