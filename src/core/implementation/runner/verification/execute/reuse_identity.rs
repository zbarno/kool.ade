use crate::execution::session::ExecutionSession;

pub(super) fn checkpoint_reuse_identity(
    session: &ExecutionSession,
    command: &str,
    isolated_local_rust_gate: bool,
) -> Option<String> {
    session
        .verification_checkpoint_reuse_identity(command, isolated_local_rust_gate)
        .ok()
}
