use super::super::*;
use fs2::FileExt;
use std::io::Read;

const MAX_INTERRUPTED_RESUMES: u32 = 3;

#[cfg(test)]
pub(crate) fn mark_resume_started(
    repo: &Path,
    ticket: &str,
) -> anyhow::Result<Option<Implementation>> {
    mark_resume_started_for_action(repo, ticket, true)
}

pub(crate) fn mark_resume_started_for_action_with_verification_recovery(
    repo: &Path,
    ticket: &str,
    explicit_user_action: bool,
    previous_failure: Option<&Failure>,
) -> anyhow::Result<Option<Implementation>> {
    let Some(initial) = super::super::load(repo, ticket) else {
        return Ok(None);
    };
    let dir = super::super::state_dir_for_task(repo, ticket, initial.task_uid.as_deref())?;
    let lock = open_regular_state_file(&dir.join("interrupted-resume.lock"), true)?
        .expect("created state lock is present");
    lock.lock_exclusive()?;
    let Some(mut state) = super::super::load(repo, ticket) else {
        return Ok(None);
    };
    if !matches!(
        state.status,
        ImplementationStatus::Blocked | ImplementationStatus::Interrupted
    ) {
        return Ok(Some(state));
    }
    let dir = super::super::state_dir_for_task(repo, ticket, state.task_uid.as_deref())?;
    let budget = read_interrupted_resume_budget(&dir)?;
    let interrupted_retry = state.status == ImplementationStatus::Interrupted || budget.is_some();
    let verification_deadline_recovery = previous_failure.is_some_and(|failure| {
        failure.kind == FailureKind::Other
            && failure.recovery == RecoveryDisposition::ExplicitResume
    });
    anyhow::ensure!(
        explicit_user_action || !interrupted_retry,
        "Automatic queue retry is disabled for interrupted tasks; use Resume to review and retry the preserved workspace."
    );
    anyhow::ensure!(
        !verification_deadline_recovery || explicit_user_action,
        "Verification deadline recovery requires an explicit operator Resume."
    );
    if explicit_user_action && interrupted_retry {
        increment_interrupted_resume_budget(&dir, budget)?;
    }
    let interrupted_local_verification = explicit_user_action
        && state.status == ImplementationStatus::Blocked
        && super::super::verification::arm_explicit_local_verification_resume(&dir, &state)?;
    if verification_deadline_recovery
        && explicit_user_action
        && state.status == ImplementationStatus::Blocked
        && !interrupted_local_verification
    {
        let _ = super::super::verification::arm_explicit_deadline_resume(&dir)?;
    }
    if explicit_user_action {
        crate::core::implementation::verification::clear_known_test_failure(&dir);
    }
    let stamp = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let history_name = format!("{stamp}-resume-context.txt");
    crate::artifacts::atomic_write(&dir.join(&history_name), &state.detail)?;
    if explicit_user_action {
        crate::artifacts::atomic_write_bytes(
            &dir.join(format!("{stamp}-explicit-resume-intent")),
            b"operator-resume-v1",
        )?;
    }
    let previous = crate::core::context_build::clip(&state.detail, 3000);
    state.status = ImplementationStatus::Preparing;
    state.detail = format!(
        "Resume accepted; the previous failure is preserved in {history_name}.\nPrevious failure detail:\n{previous}"
    );
    super::super::save(&dir, &state)?;
    Ok(Some(state))
}

#[cfg(test)]
pub(crate) fn mark_resume_started_for_action(
    repo: &Path,
    ticket: &str,
    explicit_user_action: bool,
) -> anyhow::Result<Option<Implementation>> {
    mark_resume_started_for_action_with_verification_recovery(
        repo,
        ticket,
        explicit_user_action,
        None,
    )
}

fn read_interrupted_resume_budget(dir: &Path) -> anyhow::Result<Option<u32>> {
    let path = dir.join("interrupted-resumes.json");
    let Some(file) = open_regular_state_file(&path, false)? else {
        return Ok(None);
    };
    let metadata = file.metadata()?;
    anyhow::ensure!(
        metadata.len() <= 16,
        "Interrupted retry history is too large"
    );
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(17).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 16, "Interrupted retry history is too large");
    serde_json::from_slice::<u32>(&bytes)
        .map(Some)
        .map_err(|error| anyhow::anyhow!("Interrupted retry history is invalid: {error}"))
}

fn increment_interrupted_resume_budget(dir: &Path, previous: Option<u32>) -> anyhow::Result<()> {
    let path = dir.join("interrupted-resumes.json");
    let count = previous.unwrap_or_default();
    anyhow::ensure!(
        count < MAX_INTERRUPTED_RESUMES,
        "Interrupted task retry limit ({MAX_INTERRUPTED_RESUMES}) reached; its workspace is preserved for inspection."
    );
    crate::artifacts::atomic_write_bytes(&path, &serde_json::to_vec(&(count + 1))?)?;
    Ok(())
}

fn open_regular_state_file(path: &Path, create: bool) -> anyhow::Result<Option<std::fs::File>> {
    use std::fs::OpenOptions;

    match std::fs::symlink_metadata(path) {
        Ok(metadata) => anyhow::ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Interrupted retry state is not a regular file"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(create)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if !create && error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata()?;
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "Interrupted retry state is not a regular file"
    );
    Ok(Some(file))
}

pub(crate) fn record_failed_attempt(
    repo: &Path,
    ticket: &str,
    detail: &str,
    resume_context: Option<&str>,
) -> anyhow::Result<Option<Implementation>> {
    let Some(mut state) = super::super::load(repo, ticket) else {
        return Ok(None);
    };
    state.status = ImplementationStatus::Blocked;
    state.detail = resume_context.map_or_else(
        || detail.to_owned(),
        |context| render_resume_detail(detail, context),
    );
    let dir = super::super::state_dir_for_task(repo, ticket, state.task_uid.as_deref())?;
    super::super::save(&dir, &state)?;
    Ok(Some(state))
}

pub(crate) fn terminal_failure_detail(error: &anyhow::Error) -> String {
    let detail = format!("{error:#}");
    let Some(context) = error
        .downcast_ref::<crate::core::implementation::status::FailureCause>()
        .and_then(|cause| cause.0.resume_context.as_deref())
    else {
        return detail;
    };
    render_resume_detail(&detail, context)
}

pub(crate) fn render_resume_detail(detail: &str, context: &str) -> String {
    let context = crate::error::redact_secrets(context);
    crate::core::context_build::clip(&format!("{detail}\n\n{context}"), 4_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_failure_detail_keeps_bounded_redacted_resume_context_private() {
        let mut failure = crate::core::implementation::Failure::new(
            crate::core::implementation::FailureKind::ProviderCapabilityMismatch,
            crate::core::implementation::RecoveryDisposition::UserAction,
            "CLI proof expired before dispatch.",
        );
        failure.resume_context = Some(
            "Remaining: resume repair. https://synthetic-user:synthetic-secret@example.test/"
                .into(),
        );
        let error = anyhow::Error::new(crate::core::implementation::status::FailureCause(failure));

        let detail = terminal_failure_detail(&error);
        assert!(detail.contains("Remaining: resume repair."));
        assert!(!detail.contains("synthetic-secret"));
        assert!(!error.to_string().contains("Remaining: resume repair."));
        assert!(detail.chars().count() <= 4_000);
    }
}
