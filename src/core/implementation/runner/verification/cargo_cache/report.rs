use crate::harness::{
    DependencyAuthorizationSource, DependencyDecision, DependencyPreparationStatus,
    DependencyRequest, DependencyRequestStatus,
};
use std::path::Path;

pub(super) fn validate_user_restore_authorization(
    request: &DependencyRequest,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        request.decision == DependencyDecision::UserAuthorizeForTask,
        "Selected cache request lacks task-scoped user authorization"
    );
    anyhow::ensure!(
        request.status == DependencyRequestStatus::Prepared,
        "Selected cache request was not prepared successfully"
    );
    let preparation = request
        .preparation
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Selected request has no preparation evidence"))?;
    anyhow::ensure!(
        matches!(
            preparation.status,
            Some(
                DependencyPreparationStatus::Prepared
                    | DependencyPreparationStatus::AlreadyAvailable
            )
        ) && preparation.authorization_source == Some(DependencyAuthorizationSource::User),
        "Selected cache request preparation or authorization evidence is invalid"
    );
    Ok(())
}

pub(super) struct ValidatedCargoLock {
    pub(super) bytes: Vec<u8>,
}

pub(super) fn read_validated_report_locks(
    scratch: &Path,
    original: &Path,
) -> anyhow::Result<ValidatedCargoLock> {
    let scratch_lock = read_validated_cargo_lock(scratch)?;
    let original_lock = read_validated_cargo_lock(original)?;
    anyhow::ensure!(
        scratch_lock.bytes == original_lock.bytes,
        "Report verification scratch Cargo.lock differs from the original task repository"
    );
    Ok(scratch_lock)
}

pub(super) fn read_validated_cargo_lock(root: &Path) -> anyhow::Result<ValidatedCargoLock> {
    #[cfg(unix)]
    use std::io::Read;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(unix)]
    const MAX_LOCK_BYTES: u64 = 32 * 1024 * 1024;
    #[cfg(unix)]
    let path = root.join("Cargo.lock");
    #[cfg(not(unix))]
    {
        let _ = root;
        anyhow::bail!("Safe report Cargo.lock validation is unavailable on this platform");
    }
    #[cfg(unix)]
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    #[cfg(unix)]
    {
        let metadata = file.metadata()?;
        anyhow::ensure!(
            metadata.is_file() && metadata.len() <= MAX_LOCK_BYTES,
            "Cargo.lock must be a bounded regular file"
        );
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        let mut limited = file.take(MAX_LOCK_BYTES + 1);
        limited.read_to_end(&mut bytes)?;
        anyhow::ensure!(
            bytes.len() as u64 == metadata.len() && bytes.len() as u64 <= MAX_LOCK_BYTES,
            "Cargo.lock changed or exceeded its read limit"
        );
        Ok(ValidatedCargoLock { bytes })
    }
}
