use serde::{Deserialize, Serialize};

/// Compact worker-authenticated attestation for a durable pre-command failure.
/// It contains no request body, workspace path, stdin, environment, or manifest.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PreCommandFailureProofV1 {
    pub schema_version: u8,
    pub execution_id: String,
    pub task_id: String,
    pub authorization_generation: String,
    pub cancellation_generation: u64,
    pub destination_sha: Option<String>,
    pub canonical_request_sha256: String,
    pub record_sha256: String,
    pub state: crate::persistence::execution_records::ExecutionRecordStateV1,
    pub cleanup: crate::persistence::execution_records::ExecutionCleanupStateV1,
    pub command_started: bool,
    pub command_id: Option<String>,
    pub output_bytes: u64,
    pub artifacts_empty: bool,
    pub failure_present: bool,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub event_cursor: u64,
}

impl PreCommandFailureProofV1 {
    pub fn validate_for(
        &self,
        handle: &crate::execution::backend::ExecutionHandleV1,
        authorization_generation: &str,
        workspace: &crate::execution::contract::WorkspaceRef,
    ) -> anyhow::Result<()> {
        use crate::persistence::execution_records::{
            ExecutionCleanupStateV1, ExecutionRecordStateV1,
        };
        anyhow::ensure!(
            self.schema_version == 1
                && self.execution_id == handle.execution_id
                && self.task_id == handle.task_id
                && self.authorization_generation == authorization_generation,
            "pre-command proof identifies another worker attempt"
        );
        anyhow::ensure!(
            matches!(
                &handle.target.location,
                crate::execution::contract::TargetLocation::Remote { .. }
            ),
            "pre-command proof requires an enrolled remote worker handle"
        );
        anyhow::ensure!(
            self.state == ExecutionRecordStateV1::Failed
                && self.cleanup == ExecutionCleanupStateV1::Complete
                && !self.command_started
                && self.command_id.is_none()
                && self.output_bytes == 0
                && self.artifacts_empty
                && self.failure_present
                && self.exit_code.is_none()
                && self.signal.is_none()
                && !self.timed_out
                && !self.cancelled
                && self.event_cursor > 0
                && self.cancellation_generation > 0
                && valid_sha256(&self.canonical_request_sha256)
                && valid_sha256(&self.record_sha256)
                && self
                    .destination_sha
                    .as_deref()
                    .is_none_or(crate::execution::contract::is_valid_sha)
                && self.task_id == workspace.task_id
                && self.execution_id == handle.execution_id,
            "pre-command proof does not match the exact failed execution scope"
        );
        Ok(())
    }
}

pub(crate) fn from_worker_evidence(
    record: &crate::persistence::execution_records::ExecutionRecordV1,
    events: &[crate::execution::contract::ExecutionEventV1],
    handle: &crate::execution::backend::ExecutionHandleV1,
    authorization_generation: &str,
    workspace: &crate::execution::contract::WorkspaceRef,
) -> anyhow::Result<PreCommandFailureProofV1> {
    use crate::execution::contract::{
        EventStreamValidator, ExecutionEventKindV1, ExecutionLifecycleV1,
    };
    use crate::persistence::execution_records::{ExecutionCleanupStateV1, ExecutionRecordStateV1};
    use sha2::Digest;
    anyhow::ensure!(events.len() >= 3, "pre-command event journal is incomplete");
    let mut validator = EventStreamValidator::default();
    for event in events {
        anyhow::ensure!(
            !matches!(
                &event.event,
                ExecutionEventKindV1::Lifecycle {
                    state: ExecutionLifecycleV1::Collecting
                }
            ),
            "pre-command event journal reached collection"
        );
        anyhow::ensure!(
            matches!(&event.event, ExecutionEventKindV1::Lifecycle { .. }),
            "pre-command event journal contains output or collection evidence"
        );
        validator.accept(event)?;
    }
    let final_event = events.last().expect("minimum journal length checked");
    anyhow::ensure!(
        final_event.event
            == (ExecutionEventKindV1::Lifecycle {
                state: ExecutionLifecycleV1::Failed,
            })
            && record.event_cursor == final_event.sequence
            && record.event_cursor == events.len() as u64,
        "pre-command event journal does not end at the recorded failure"
    );
    let execution_request = record
        .request
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("worker execution request is missing"))?;
    record.validate().map_err(anyhow::Error::msg)?;
    execution_request.validate_at(record.started_at_unix_ms)?;
    anyhow::ensure!(
        record.state == ExecutionRecordStateV1::Failed
            && !record.command_started
            && record.command_id.is_none()
            && record.cleanup == ExecutionCleanupStateV1::Complete
            && record.output_bytes == 0
            && record.artifacts.is_empty()
            && record.result.as_ref().is_some_and(|result| {
                result.failure.is_some()
                    && result.failure.as_ref().is_some_and(|failure| {
                        !matches!(
                            failure.kind,
                            crate::execution::errors::ExecutionErrorKind::Cancelled
                                | crate::execution::errors::ExecutionErrorKind::DeadlineExceeded
                        )
                    })
                    && result.exit_code.is_none()
                    && result.signal.is_none()
                    && !result.timed_out
                    && !result.cancelled
                    && result.artifacts.is_empty()
            })
            && execution_request.workspace == *workspace
            && execution_request.execution_id == handle.execution_id
            && execution_request.project_id == workspace.project_id
            && execution_request.task_id == handle.task_id
            && execution_request.authorization_generation == authorization_generation
            && execution_request.target == crate::execution::contract::ExecutionTarget::local()
            && execution_request.controller_target_id.as_deref()
                == Some(handle.target.target_id.as_str())
            && !execution_request.private_files_attached
            && execution_request.request_sequence == handle.request_sequence
            && record.attempt == u32::try_from(handle.request_sequence).unwrap_or(0)
            && record.destination_sha == execution_request.destination_sha,
        "worker failure is not a proven pre-command failure"
    );
    let canonical_request_sha256 =
        canonical_request_sha256(execution_request, &handle.target.target_id)?;
    let result = record
        .result
        .as_ref()
        .expect("validated failed record result");
    let proof = PreCommandFailureProofV1 {
        schema_version: 1,
        execution_id: handle.execution_id.clone(),
        task_id: handle.task_id.clone(),
        authorization_generation: authorization_generation.to_owned(),
        cancellation_generation: execution_request.cancellation_generation,
        destination_sha: record.destination_sha.clone(),
        canonical_request_sha256,
        record_sha256: format!("{:x}", sha2::Sha256::digest(serde_json::to_vec(record)?)),
        state: record.state,
        cleanup: record.cleanup,
        command_started: record.command_started,
        command_id: record.command_id.clone(),
        output_bytes: record.output_bytes,
        artifacts_empty: record.artifacts.is_empty() && result.artifacts.is_empty(),
        failure_present: result.failure.is_some(),
        exit_code: result.exit_code,
        signal: result.signal,
        timed_out: result.timed_out,
        cancelled: result.cancelled,
        event_cursor: record.event_cursor,
    };
    proof.validate_for(handle, authorization_generation, workspace)?;
    Ok(proof)
}

pub fn canonical_request_sha256(
    request: &crate::execution::contract::ExecutionRequestV1,
    controller_target_id: &str,
) -> anyhow::Result<String> {
    use sha2::Digest;
    let mut canonical = request.clone();
    canonical.target = crate::execution::contract::ExecutionTarget::local();
    canonical.controller_target_id = Some(controller_target_id.to_owned());
    let bytes = serde_json::to_vec(&canonical)?;
    Ok(format!("{:x}", sha2::Sha256::digest(bytes)))
}

pub(crate) fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
