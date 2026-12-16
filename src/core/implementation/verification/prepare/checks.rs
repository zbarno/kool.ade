use super::*;

pub(super) struct Run<'a> {
    pub runner: &'a Runner,
    pub activity_root: Option<&'a Path>,
    pub state: &'a Implementation,
    pub dir: &'a Path,
    pub plan: &'a VerificationPlan,
    pub stamp: i64,
    pub evidence: &'a mut Vec<serde_json::Value>,
    pub candidate: &'a mut super::recovery::AcceptedCandidate,
}

pub(super) fn run(input: Run<'_>) -> anyhow::Result<Option<String>> {
    let Run {
        runner,
        activity_root,
        state,
        dir,
        plan,
        stamp,
        evidence,
        candidate,
    } = input;
    let mut report_check_clone = None;
    for command in &plan.commands {
        let revision =
            super::super::checkpoint::workspace_revision(runner, dir, &state.task_repository)
                .map_err(|error| {
                    anyhow::Error::new(
                        crate::core::implementation::runner::VerificationPrelaunchFailure::new(
                            error,
                        ),
                    )
                })?;
        let (require_existing_checkpoint, armed_this_run) =
            candidate.before_check(dir, command, &revision)?;
        runner.update(format!("Verifying: {command}"));
        let result = (|| {
            if plan.application_owned.contains(command) {
                initial_reconciliation::support::generated::verify_checkpointed(
                    runner,
                    activity_root,
                    state,
                    dir,
                    command,
                    require_existing_checkpoint,
                )
            } else {
                if report_check_clone.is_none() {
                    report_check_clone = Some(ReportCheckClone::create(state, dir, runner)?);
                }
                let verification_path = report_check_clone.as_ref().unwrap().path();
                let workspace = runner.workspace_ref_for(state)?;
                let destination_sha = runner.destination_sha_for(state)?;
                let task_context = super::super::checkpoint::report_task_context(state)?;
                runner.verify_checkpointed(crate::core::implementation::runner::VerificationInput {
                    cwd: verification_path,
                    command,
                    workspace: &workspace,
                    destination_sha,
                    cache_context: report_cache_context(command).then_some(
                        crate::core::implementation::runner::CargoCacheContext::ReportScratch {
                            activity_root,
                            state,
                        },
                    ),
                    checkpoint: Some(crate::core::implementation::runner::CheckpointInput {
                        receipt_dir: dir,
                        task_context: &task_context,
                        require_existing_checkpoint,
                        report_scratch: true,
                    }),
                })
            }
        })();
        if result
            .as_ref()
            .is_err_and(|error| should_disarm_marker(armed_this_run, error))
        {
            candidate.reset_prelaunch(dir, command)?;
        }
        if let Ok(outcome) = &result {
            candidate.completed(
                dir,
                command,
                &outcome.output,
                outcome.execution_identity.clone(),
                outcome.input_revision.clone(),
            )?;
        }
        let reused = result.as_ref().is_ok_and(|outcome| outcome.reused);
        evidence.push(serde_json::json!({
            "command": command,
            "output": result.as_ref().ok().map(|outcome| crate::error::redact_secrets(&outcome.output)),
            "reused": reused,
            "error": result.as_ref().err().map(ToString::to_string).map(|text| crate::error::redact_secrets(&text)),
        }));
        crate::artifacts::atomic_write_bytes(
            &dir.join(format!("{stamp}-verification.json")),
            &serde_json::to_vec_pretty(evidence)?,
        )?;
        if let Err(error) = result {
            super::recovery::record_known_test_failure(
                dir,
                state.task_uid.as_deref(),
                candidate,
                command,
                &error,
            );
            if should_propagate_error(
                &error,
                runner.cancel.load(std::sync::atomic::Ordering::SeqCst),
                candidate.has_unresolved_marker(),
            ) {
                return Err(error);
            }
            return Ok(Some(format!(
                "Verification command failed: {command}\n{error}"
            )));
        }
    }
    Ok(None)
}

fn report_cache_context(command: &str) -> bool {
    crate::execution::docker::sandbox::is_report_offline_rust_command(command)
}

fn should_propagate_error(error: &anyhow::Error, cancelled: bool, unresolved_marker: bool) -> bool {
    cancelled
        || unresolved_marker
        || error
            .downcast_ref::<crate::core::implementation::runner::VerificationOutcomeUnknown>()
            .is_some()
        || error
            .downcast_ref::<crate::core::implementation::runner::VerificationPrelaunchFailure>()
            .is_some()
        || error
            .downcast_ref::<crate::core::implementation::runner::VerificationReceiptStale>()
            .is_some()
        || error
            .downcast_ref::<super::recovery::AcceptedInputStale>()
            .is_some()
}

fn is_proven_prelaunch_failure(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<crate::core::implementation::runner::VerificationPrelaunchFailure>()
        .is_some()
}

fn is_confirmed_terminal_failure(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<crate::core::implementation::runner::VerificationCommandFailed>()
        .is_some()
}

fn should_disarm_marker(armed_this_run: bool, error: &anyhow::Error) -> bool {
    armed_this_run && (is_confirmed_terminal_failure(error) || is_proven_prelaunch_failure(error))
}

#[cfg(test)]
mod tests {
    use super::{report_cache_context, should_propagate_error};
    use crate::core::implementation::runner::{
        VerificationCommandFailed, VerificationPrelaunchFailure, VerificationReceiptStale,
    };

    #[test]
    fn prelaunch_failure_remains_typed_for_recovery() {
        let error = anyhow::Error::new(VerificationPrelaunchFailure::new("Docker unavailable"));
        assert!(should_propagate_error(&error, false, false));
        assert!(
            error
                .downcast_ref::<VerificationPrelaunchFailure>()
                .is_some()
        );
    }

    #[test]
    fn report_cache_is_limited_to_exact_offline_commands() {
        assert!(report_cache_context(
            "cargo +1.98.1 check --locked --offline --tests"
        ));
        assert!(report_cache_context(
            "cargo check --locked --offline --tests"
        ));
        assert!(report_cache_context(
            "cargo +1.98.1 test --locked --offline --lib focused"
        ));
        assert!(report_cache_context(
            "cargo test --locked --offline --lib module::test_9"
        ));
        for command in [
            "cargo +1.98.1 test --locked --offline --lib focused -- --ignored",
            "cargo +1.98.1 test --locked --lib focused",
            "cargo test --locked --offline --lib --ignored",
        ] {
            assert!(!report_cache_context(command));
        }
    }

    #[test]
    fn stale_receipt_remains_typed_for_recovery() {
        let error = anyhow::Error::new(VerificationReceiptStale);
        assert!(should_propagate_error(&error, false, false));
        assert!(error.downcast_ref::<VerificationReceiptStale>().is_some());
    }

    #[test]
    fn cancellation_propagates_even_for_an_untyped_command_error() {
        let error = anyhow::anyhow!("verification stopped");
        assert!(should_propagate_error(&error, true, false));
        assert!(!should_propagate_error(&error, false, false));
        assert!(should_propagate_error(&error, false, true));
    }

    #[test]
    fn only_confirmed_command_failure_disarms_an_invocation_marker() {
        let failed = anyhow::Error::msg(VerificationCommandFailed {
            code: 1,
            detail: "command exited unsuccessfully".into(),
        });
        let prelaunch = anyhow::Error::new(VerificationPrelaunchFailure::new("Docker unavailable"));
        let generic = anyhow::anyhow!("evidence I/O failed");
        assert!(super::should_disarm_marker(true, &failed));
        assert!(super::should_disarm_marker(true, &prelaunch));
        assert!(!super::should_disarm_marker(true, &generic));
        assert!(!super::should_disarm_marker(false, &failed));
        assert!(!super::should_disarm_marker(false, &prelaunch));
    }
}
