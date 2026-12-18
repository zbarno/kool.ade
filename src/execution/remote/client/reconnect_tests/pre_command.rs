use super::*;
use crate::execution::{
    backend::ExecutionHandleV1,
    contract::{ExecutionLifecycleV1, ExecutionTarget, WorkspaceRef},
    remote::protocol::EnvelopeKindV1 as Kind,
};

struct RecoveryProbeTransport {
    proof: crate::execution::remote::protocol::PreCommandFailureProofV1,
    responses: VecDeque<EnvelopeV1>,
}

impl RemoteRpcTransport for RecoveryProbeTransport {
    fn send(&mut self, request: &EnvelopeV1) -> std::io::Result<()> {
        let payload = match request.kind {
            Kind::Health => serde_json::json!({
                "wire_version": PROTOCOL_VERSION_V2,
                "authenticated_principal": "builder",
                "probe": healthy_probe(),
            }),
            Kind::InspectPreCommandFailure => serde_json::to_value(&self.proof).unwrap(),
            _ => serde_json::Value::Null,
        };
        self.responses.push_back(EnvelopeV1 {
            version: PROTOCOL_VERSION_V2,
            request_id: request.request_id.clone(),
            execution_id: request.execution_id.clone(),
            sequence: request.sequence,
            kind: Kind::Acknowledge,
            payload,
        });
        Ok(())
    }

    fn receive(&mut self) -> std::io::Result<Option<EnvelopeV1>> {
        Ok(self.responses.pop_front())
    }

    fn terminate(&mut self) -> std::io::Result<()> {
        Ok(())
    }

    fn diagnostic_stderr(&self) -> String {
        String::new()
    }
}

/// Production boundary: a health-only reconnect followed by the worker's
/// pre-command recovery response. The deterministic worker fixture builds its
/// proof through production record and event validation; the real client handles
/// handshake and proof transport. No SSH, Docker, or network setup is needed.
#[test]
fn reconnect_probe_accepts_queued_preparing_failed_with_completed_cleanup() {
    let worker_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let handle = ExecutionHandleV1 {
        execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        task_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        target: ExecutionTarget::remote(worker_id.clone()),
        request_sequence: 1,
    };
    let workspace = WorkspaceRef {
        project_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        task_id: handle.task_id.clone(),
        source_sha: "a".repeat(40),
    };
    let generation = uuid::Uuid::new_v4().hyphenated().to_string();
    let proof = crate::core::executable_workflow::feature::group::recovery_test_support::pre_command_proof_with_lifecycle(
        &handle,
        &generation,
        &workspace,
        &[
            ExecutionLifecycleV1::Queued,
            ExecutionLifecycleV1::Preparing,
            ExecutionLifecycleV1::Failed,
        ],
    )
    .unwrap();
    assert_eq!(proof.event_cursor, 3);
    assert_eq!(
        proof.cleanup,
        crate::persistence::execution_records::ExecutionCleanupStateV1::Complete
    );

    let mut client = RemoteWorkerClient {
        config: crate::execution::remote::ssh::SshWorkerConfig {
            stable_id: worker_id.clone(),
            host_alias: "worker".into(),
            ssh_principal: "builder".into(),
            verified_host_key_fingerprint: "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                .into(),
            known_hosts_path: std::path::PathBuf::new(),
            ssh_binary: std::path::PathBuf::new(),
        },
        transport: Box::new(RecoveryProbeTransport {
            proof: proof.clone(),
            responses: VecDeque::new(),
        }),
        worker_id,
        probe: unavailable_probe(),
        sequences: HashMap::new(),
        last_health_check: Instant::now(),
        system_image_capability_key: zeroize::Zeroizing::new([0x22; 32]),
    };
    client
        .reconnect_and_negotiate_with(
            || {
                Ok(Box::new(RecoveryProbeTransport {
                    proof: proof.clone(),
                    responses: VecDeque::new(),
                }))
            },
            false,
        )
        .unwrap();
    let response = client
        .request(
            Kind::InspectPreCommandFailure,
            &handle.execution_id,
            serde_json::json!({
                "handle": handle,
                "authorization_generation": generation,
                "workspace": workspace,
            }),
        )
        .unwrap();
    let received: crate::execution::remote::protocol::PreCommandFailureProofV1 =
        serde_json::from_value(response.payload).unwrap();
    received
        .validate_for(&handle, &generation, &workspace)
        .unwrap();
    assert_eq!(received, proof);
}
