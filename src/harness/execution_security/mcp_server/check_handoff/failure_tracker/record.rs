use super::super::tracked_test_filter;
use super::{
    CompilerFailure, FailureEvidence, Handoff, MAX_TRACKED_TESTS, compiler_diagnostic,
    libtest_output::failed_libtest_names, retry_window, strategy,
};

#[cfg(test)]
pub(in super::super) fn record_failed_focused_test(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) -> Option<String> {
    record_failed_focused_test_with_strategy_digest(buffer, command, stdout, stderr, None)
}

#[cfg(test)]
pub(in super::super) fn record_failed_focused_test_with_strategy_digest(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    strategy_digest: Option<[u8; 32]>,
) -> Option<String> {
    record_failure(
        buffer,
        command,
        stdout,
        stderr,
        FailureEvidence {
            strategy_digest,
            source_digest: None,
            request_sequence: None,
            session_id: None,
        },
    )
}

pub(in super::super) fn record_failed_focused_test_with_strategy_digest_for_session(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    strategy_digest: Option<[u8; 32]>,
    session_id: &str,
) -> Option<String> {
    record_failure(
        buffer,
        command,
        stdout,
        stderr,
        FailureEvidence {
            strategy_digest,
            source_digest: None,
            request_sequence: None,
            session_id: Some(session_id),
        },
    )
}

pub(super) fn record_failure(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    evidence: FailureEvidence<'_>,
) -> Option<String> {
    let FailureEvidence {
        strategy_digest,
        source_digest,
        request_sequence,
        session_id,
    } = evidence;
    let filter = tracked_test_filter(command)?;
    let compiler =
        compiler_diagnostic::repeated(stdout).or_else(|| compiler_diagnostic::repeated(stderr));
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if session_id
        .is_some_and(|session_id| state.active_bridge_session_id.as_deref() != Some(session_id))
    {
        return None;
    }
    let tracked = state
        .failures
        .iter()
        .map(|failure| failure.name.clone())
        .collect::<Vec<_>>();
    let names = failed_libtest_names([stdout, stderr], &tracked, filter);
    if names.is_empty() && compiler.is_none() {
        return None;
    }
    let mut compiler_repeated = false;
    if let Some(digest) = compiler {
        let same_failure = state.compiler_failure.as_ref().is_some_and(|failure| {
            failure.digest == digest
                && (failure.filter.contains(filter) || filter.contains(failure.filter.as_str()))
        });
        if same_failure {
            if let Some(failure) = &mut state.compiler_failure {
                let changed_strategy = strategy::changes(failure.strategy_digest, strategy_digest)
                    && strategy_digest.is_some_and(|digest| {
                        failure.pending_strategies.contains(&digest)
                            || (failure.accepted_strategies.len() < super::MAX_ACCEPTED_STRATEGIES
                                && !failure.accepted_strategies.contains(&digest))
                    });
                if changed_strategy {
                    failure.attempts = 1;
                    failure.strategy_digest = strategy_digest;
                    if let Some(digest) = strategy_digest {
                        failure
                            .pending_strategies
                            .retain(|pending| *pending != digest);
                    }
                    if let Some(digest) = strategy_digest
                        && failure.accepted_strategies.len() < super::MAX_ACCEPTED_STRATEGIES
                        && !failure.accepted_strategies.contains(&digest)
                    {
                        failure.accepted_strategies.push(digest);
                    }
                } else {
                    failure.attempts = failure.attempts.saturating_add(1).min(2);
                }
                compiler_repeated = failure.attempts >= 2;
            }
        } else {
            state.compiler_failure = Some(CompilerFailure {
                digest,
                attempts: 1,
                filter: filter.to_owned(),
                strategy_digest,
                accepted_strategies: strategy_digest.into_iter().collect(),
                pending_strategies: Vec::new(),
            });
        }
    }
    let mut repeated = false;
    for name in names {
        if let Some(failed) = state.failures.iter_mut().find(|failed| failed.name == name) {
            let changed_strategy = strategy::changes(failed.diagnostic_strategy, strategy_digest)
                && strategy_digest.is_some_and(|digest| {
                    failed.pending_strategies.contains(&digest)
                        || (failed.accepted_strategies.len() < super::MAX_ACCEPTED_STRATEGIES
                            && !failed.accepted_strategies.contains(&digest))
                });
            if changed_strategy {
                failed.failures = 1;
                failed.diagnostic_strategy = strategy_digest;
                if let Some(digest) = strategy_digest
                    && failed.accepted_strategies.len() < super::MAX_ACCEPTED_STRATEGIES
                    && !failed.accepted_strategies.contains(&digest)
                {
                    failed.accepted_strategies.push(digest);
                }
                if let Some(digest) = strategy_digest {
                    failed
                        .pending_strategies
                        .retain(|pending| *pending != digest);
                }
            } else {
                failed.failures = failed.failures.saturating_add(1).min(2);
            }
            failed.filter = filter.to_owned();
            if changed_strategy {
                retry_window::clear_validated_proof(failed);
            }
            retry_window::record_validated_failure(
                failed,
                source_digest,
                request_sequence,
                session_id,
            );
            if source_digest.is_some() && session_id.is_some() {
                if failed.retry_digest.take().is_some() {
                    failed.retry_spent = true;
                }
                failed.retry_session_id = None;
                failed.retry_filter = None;
            }
            repeated |= failed.failures >= 2;
        } else if state.failures.len() < MAX_TRACKED_TESTS {
            state.failures.push(retry_window::new_failure(
                name,
                filter,
                strategy_digest,
                source_digest,
                request_sequence,
                session_id,
            ));
        }
    }
    if compiler.is_some() {
        return Some(if compiler_repeated {
            "Repeated Rust compiler error: verify the exact formatted source, assert the intended replacement matches, and inspect the resulting lines before another compile. Batch outstanding edits; a matching retry is blocked until a genuinely changed diagnostic strategy is supplied.".into()
        } else {
            "Actionable Rust compiler failure recorded. Before another compile, inspect the exact formatted source, assert the intended replacement matches, verify the resulting lines, and batch outstanding edits.".into()
        });
    }
    repeated.then(|| {
        "The same focused libtest cases failed in two runs. Stop tuning constants: inspect the failure, verify that the intended edits actually applied, inspect the boundary, and derive representative inputs from the contract before retrying.".into()
    })
}
