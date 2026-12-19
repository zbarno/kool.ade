use super::{ExecutionRequestV1, ExecutionSession, RequestParameters};
use std::{collections::BTreeSet, time::Duration};

impl ExecutionSession {
    pub(crate) fn retryguard_test_request(
        &self,
        command: &str,
        request_sequence: u64,
    ) -> ExecutionRequestV1 {
        self.request(RequestParameters {
            argv: vec!["sh".into(), "-s".into()],
            stdin: Some(command.into()),
            working_directory_relative: ".".into(),
            environment_allowlist: BTreeSet::new(),
            timeout: Duration::from_secs(60),
            request_sequence,
            cancellation_generation: 1,
            policy_override: None,
            artifact_paths: Vec::new(),
        })
        .expect("test request must satisfy production request validation")
    }
}
