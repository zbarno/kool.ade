use std::path::Path;

use crate::execution::errors::ExecutionError;

use super::denied;

pub(super) fn normalize_snapshot_times(root: &Path) -> Result<(), ExecutionError> {
    use std::time::{Duration, UNIX_EPOCH};
    let stable = UNIX_EPOCH + Duration::from_secs(1);
    fn normalize_time(path: &Path, stable: std::time::SystemTime) -> Result<(), ExecutionError> {
        use std::os::unix::fs::OpenOptionsExt;
        let metadata = std::fs::symlink_metadata(path)
            .map_err(|_| denied("Cargo Git metadata timestamps could not be normalized"))?;
        if metadata.file_type().is_symlink() || (!metadata.is_dir() && !metadata.is_file()) {
            return Err(denied("Cargo Git metadata staging is unsafe"));
        }
        let mut options = std::fs::OpenOptions::new();
        options
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
        if metadata.is_dir() {
            options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY);
        }
        let file = options
            .open(path)
            .map_err(|_| denied("Cargo Git metadata timestamps could not be normalized"))?;
        let times = std::fs::FileTimes::new().set_modified(stable);
        file.set_times(times)
            .map_err(|_| denied("Cargo Git metadata timestamps could not be normalized"))
    }
    for relative in [
        "",
        "git",
        "git/objects",
        "git/refs",
        "git/refs/heads",
        "git/refs/tags",
        "git/HEAD",
        "git/index",
        "git/packed-refs",
    ] {
        normalize_time(&root.join(relative), stable)?;
    }
    Ok(())
}
