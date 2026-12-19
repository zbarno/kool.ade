pub(super) fn diagnose_session_error(error: anyhow::Error, timeout: u64) -> String {
    if error
        .downcast_ref::<super::super::super::SessionResponseReadTimeout>()
        .is_some()
    {
        format!(
            "Docker command response timed out after the {timeout}s command budget plus {}s bridge response grace. The command may have completed, so its outcome is unknown; inspect the task clone and command effects before deciding whether to retry. Never blindly replay a write. This timeout does not establish that Docker is unavailable.",
            crate::harness::execution_security::BRIDGE_RESPONSE_GRACE_SECONDS
        )
    } else {
        format!("Docker execution session is unavailable: {error:#}")
    }
}

pub(super) fn with_expiry_diagnostic(guidance: &str, expiry: Result<(), String>) -> String {
    match expiry {
        Ok(()) => guidance.to_owned(),
        Err(error) => {
            format!("{guidance}\nAdditionally, the focused retry could not be expired: {error}")
        }
    }
}
