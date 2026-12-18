use super::*;
use crate::execution::{
    contract::{ExecutionPhaseTimingsV1, ExecutionResultV1, ResourceMetricsV1},
    errors::{ExecutionError, ExecutionErrorKind},
};

fn result(exit_code: i32, failure: Option<ExecutionError>) -> ExecutionResultV1 {
    ExecutionResultV1 {
        schema_version: 1,
        execution_id: "fixture-execution".into(),
        exit_code: Some(exit_code),
        signal: None,
        timed_out: false,
        cancelled: false,
        metrics: ResourceMetricsV1 {
            cpu_millis: 0,
            peak_memory_bytes: 0,
            process_count: 0,
            disk_bytes: 0,
        },
        phase_timings: ExecutionPhaseTimingsV1::default(),
        artifacts: Vec::new(),
        failure,
    }
}

fn stage_out_failure(message: &str) -> ExecutionError {
    ExecutionError::new(ExecutionErrorKind::ExecutionFailed, message, false)
}

#[test]
fn stage_out_limit_diagnostic_precedes_and_preserves_large_stdout() {
    let stdout = "command output ".repeat(20_000);
    for exit_code in [0, 1, 101] {
        let response = add_stage_out_diagnostic(
            stdout.clone(),
            result(
                exit_code,
                Some(stage_out_failure(STAGE_OUT_ARCHIVE_LIMIT_FAILURE)),
            )
            .failure
            .as_ref(),
        );

        assert!(response.starts_with(STAGE_OUT_DIAGNOSTIC));
        assert!(response.ends_with(&stdout));
    }
}

#[test]
fn stage_out_diagnostic_requires_exact_failure_kind_message_and_presence() {
    let stdout = "existing output".to_owned();
    let cases = [
        result(101, None),
        result(
            101,
            Some(ExecutionError::new(
                ExecutionErrorKind::PolicyDenied,
                STAGE_OUT_ARCHIVE_LIMIT_FAILURE,
                false,
            )),
        ),
        result(
            101,
            Some(stage_out_failure("private arbitrary failure detail")),
        ),
    ];

    for result in cases {
        assert_eq!(
            add_stage_out_diagnostic(stdout.clone(), result.failure.as_ref()),
            stdout
        );
    }
}
