use super::{Handoff, tracked_test_filter};

mod compiler_diagnostic;
mod libtest_output;
mod record;
mod retry_window;
mod source_inspection;
mod strategy;
#[cfg(test)]
mod test_support;

use sha2::Digest;

const MAX_TRACKED_TESTS: usize = 16;
const MAX_ACCEPTED_STRATEGIES: usize = 8;

pub(super) type CommandDeferral = (String, Option<[u8; 32]>, Option<Vec<String>>);

pub(super) struct FailedTest {
    name: String,
    filter: String,
    failures: u8,
    diagnostic_strategy: Option<[u8; 32]>,
    accepted_strategies: Vec<[u8; 32]>,
    pending_strategies: Vec<[u8; 32]>,
    validated_source_digest: Option<[u8; 32]>,
    validated_request_sequence: Option<u64>,
    validated_session_id: Option<String>,
    validated_failures: u8,
    retry_digest: Option<[u8; 32]>,
    retry_session_id: Option<String>,
    retry_filter: Option<String>,
    retry_spent: bool,
    spent_digest: Option<[u8; 32]>,
}
#[cfg(test)]
pub(super) use test_support::focused_failure_snapshot as test_focused_failure_snapshot;

pub(super) struct CompilerFailure {
    digest: [u8; 32],
    attempts: u8,
    filter: String,
    strategy_digest: Option<[u8; 32]>,
    accepted_strategies: Vec<[u8; 32]>,
    pending_strategies: Vec<[u8; 32]>,
}

pub(crate) struct FailureEvidence<'a> {
    pub(crate) strategy_digest: Option<[u8; 32]>,
    pub(crate) source_digest: Option<[u8; 32]>,
    pub(crate) request_sequence: Option<u64>,
    pub(crate) session_id: Option<&'a str>,
}

impl<'a> FailureEvidence<'a> {
    pub(crate) fn validated(
        strategy_digest: Option<[u8; 32]>,
        source_digest: [u8; 32],
        request_sequence: u64,
        session_id: &'a str,
    ) -> Self {
        Self {
            strategy_digest,
            source_digest: Some(source_digest),
            request_sequence: Some(request_sequence),
            session_id: Some(session_id),
        }
    }
}

#[cfg(test)]
pub(super) fn check_before_command(
    buffer: &Handoff,
    command: &str,
    diagnostic_strategy: Option<&str>,
) -> Option<String> {
    check_before_command_for_session(buffer, command, diagnostic_strategy, None)
}

#[cfg(test)]
pub(super) fn check_before_command_for_session(
    buffer: &Handoff,
    command: &str,
    diagnostic_strategy: Option<&str>,
    session_id: Option<&str>,
) -> Option<String> {
    check_before_command_with_deferral(buffer, command, diagnostic_strategy, session_id)
        .map(|(message, _, _)| message)
}

pub(super) fn check_before_command_with_deferral(
    buffer: &Handoff,
    command: &str,
    diagnostic_strategy: Option<&str>,
    session_id: Option<&str>,
) -> Option<CommandDeferral> {
    let filter = tracked_test_filter(command);
    if filter.is_none() {
        #[cfg(test)]
        if session_id.is_none() {
            retry_window::expire(buffer, None);
        }
        let session_id = session_id?;
        retry_window::expire_for_session(buffer, None, session_id);
        return None;
    }
    let filter = filter?;
    let strategy_digest = diagnostic_strategy.and_then(strategy::digest);
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if session_id
        .is_some_and(|session_id| state.active_bridge_session_id.as_deref() != Some(session_id))
    {
        return None;
    }
    let retry_session_is_active = session_id
        .is_none_or(|session_id| state.active_bridge_session_id.as_deref() == Some(session_id));
    let mut strategy_changed_at_dispatch = Vec::new();
    let mut strategy_replay_at_dispatch = Vec::new();
    let compiler_strategy_replay = state.compiler_failure.as_ref().is_some_and(|failure| {
        (failure.filter.contains(filter) || filter.contains(failure.filter.as_str()))
            && strategy_digest.is_some_and(|digest| failure.accepted_strategies.contains(&digest))
            && failure.strategy_digest != strategy_digest
            && strategy_digest.is_some_and(|digest| !failure.pending_strategies.contains(&digest))
    });
    let compiler_strategy_changed_at_dispatch =
        state.compiler_failure.as_ref().is_some_and(|failure| {
            failure.attempts >= 2
                && (failure.filter.contains(filter) || filter.contains(failure.filter.as_str()))
                && strategy::changes(failure.strategy_digest, strategy_digest)
                && strategy_digest.is_some_and(|digest| {
                    failure.pending_strategies.contains(&digest)
                        || failure.accepted_strategies.len() < MAX_ACCEPTED_STRATEGIES
                })
        });
    for failed in &state.failures {
        if failed.name.contains(filter)
            && strategy::changes(failed.diagnostic_strategy, strategy_digest)
            && strategy_digest.is_some_and(|digest| failed.accepted_strategies.contains(&digest))
        {
            strategy_replay_at_dispatch.push(failed.name.clone());
        } else if failed.name.contains(filter)
            && failed.failures >= 2
            && strategy::changes(failed.diagnostic_strategy, strategy_digest)
            && strategy_digest.is_some_and(|digest| {
                failed.pending_strategies.contains(&digest)
                    || (failed.accepted_strategies.len() < MAX_ACCEPTED_STRATEGIES
                        && !failed.accepted_strategies.contains(&digest))
            })
        {
            strategy_changed_at_dispatch.push(failed.name.clone());
        }
    }
    let affected = state
        .failures
        .iter()
        .filter(|failed| {
            failed.name.contains(filter)
                && (strategy_replay_at_dispatch.contains(&failed.name)
                    || (failed.failures >= 2
                        && !strategy_changed_at_dispatch.contains(&failed.name)))
        })
        .map(|failed| failed.name.clone())
        .collect::<Vec<_>>();
    let compiler_repeated = compiler_strategy_replay
        || state.compiler_failure.as_ref().is_some_and(|failure| {
            let pending_strategy = strategy::changes(failure.strategy_digest, strategy_digest)
                && strategy_digest
                    .is_some_and(|digest| failure.pending_strategies.contains(&digest));
            failure.attempts >= 2
                && (failure.filter.contains(filter) || filter.contains(failure.filter.as_str()))
                && !compiler_strategy_changed_at_dispatch
                && !pending_strategy
                && (!strategy::changes(failure.strategy_digest, strategy_digest)
                    || failure.accepted_strategies.len() >= MAX_ACCEPTED_STRATEGIES)
        });
    if compiler_repeated {
        retry_window::expire_all(&mut state.failures);
        Some(("Deferred by Kool.ad/e: the same focused Rust compiler diagnostic recurred. Inspect the exact formatted source, assert that the intended replacement matches, and verify the resulting lines before compiling again; batch the outstanding edits. Check the diagnostic's code, source, and offending statement. After choosing a genuinely changed diagnostic strategy, include it in `diagnostic_strategy` with the next focused command. This command was not run and is not a test result.".into(), None, None))
    } else {
        if retry_session_is_active
            && retry_window::consume(&mut state.failures, &affected, session_id, filter)
        {
            return None;
        }
        retry_window::expire_matching(&mut state.failures, &affected);
        if affected.is_empty() {
            if compiler_strategy_changed_at_dispatch
                && let (Some(failure), Some(strategy_digest)) =
                    (&mut state.compiler_failure, strategy_digest)
            {
                if !failure.accepted_strategies.contains(&strategy_digest)
                    && failure.accepted_strategies.len() < MAX_ACCEPTED_STRATEGIES
                {
                    failure.accepted_strategies.push(strategy_digest);
                }
                if !failure.pending_strategies.contains(&strategy_digest) {
                    failure.pending_strategies.push(strategy_digest);
                }
            }
            for failed in &mut state.failures {
                if strategy_changed_at_dispatch.contains(&failed.name) {
                    if failed.retry_digest.take().is_some() {
                        failed.retry_spent = true;
                    }
                    failed.retry_session_id = None;
                    failed.retry_filter = None;
                    if let Some(strategy_digest) = strategy_digest {
                        if !failed.accepted_strategies.contains(&strategy_digest)
                            && failed.accepted_strategies.len() < MAX_ACCEPTED_STRATEGIES
                        {
                            failed.accepted_strategies.push(strategy_digest);
                        }
                        if !failed.pending_strategies.contains(&strategy_digest) {
                            failed.pending_strategies.push(strategy_digest);
                        }
                    }
                }
            }
        }
        (!affected.is_empty()).then(|| {
            let digest = focused_deferral_digest(&affected);
            let deferred_names = digest.map(|_| {
                let mut names = affected.clone();
                names.sort();
                names.dedup();
                names
            });
            ("Deferred by Kool.ad/e: this focused test filter intersects the same failed libtest cases from two earlier failed focused runs. Inspect the failure and verify that the intended edits actually applied. Inspect the relevant source boundary and derive expected inputs from the contract before retrying; do not continue tuning constants. After changing the source, run a successful standalone `cargo check --locked --offline --tests`, then immediately issue exactly one focused test retry using the exact filter from the most recent failed focused test command, with no intervening command. Do not narrow that filter: a narrower filter consumes the one-time retry opportunity without running a test and is deferred. Include a genuinely changed diagnostic strategy in `diagnostic_strategy` with that retry when applicable. This command was not run and is not a test result.".into(), digest, deferred_names)
        })
    }
}

fn focused_deferral_digest(names: &[String]) -> Option<[u8; 32]> {
    if names.is_empty() || names.len() > MAX_TRACKED_TESTS {
        return None;
    }
    let mut names = names.to_vec();
    names.sort();
    names.dedup();
    if names.is_empty() || names.len() > MAX_TRACKED_TESTS {
        return None;
    }
    let mut hash = sha2::Sha256::new();
    hash.update(b"koolade-focused-libtest-deferral-v1\0");
    for name in names {
        if name.is_empty() || name.len() > 160 || !name.is_ascii() {
            return None;
        }
        hash.update((name.len() as u16).to_be_bytes());
        hash.update(name.as_bytes());
    }
    Some(hash.finalize().into())
}

#[cfg(test)]
pub(super) use record::record_failed_focused_test;
#[cfg(test)]
pub(super) use record::record_failed_focused_test_with_strategy_digest;
pub(super) use record::record_failed_focused_test_with_strategy_digest_for_session;

#[cfg(test)]
pub(super) fn clear_passed_focused_tests(buffer: &Handoff, command: &str, out: &str, err: &str) {
    source_inspection::clear_passed_focused_tests(buffer, command, out, err);
}

pub(super) fn clear_passed_focused_tests_for_session(
    buffer: &Handoff,
    command: &str,
    out: &str,
    err: &str,
    session_id: &str,
) {
    source_inspection::clear_passed_focused_tests_for_session(
        buffer, command, out, err, session_id,
    );
}

#[cfg(test)]
pub(in super::super) use source_inspection::record_successful as record_successful_source_inspection;
pub(in super::super) use source_inspection::record_successful_for_session as record_successful_source_inspection_for_session;

pub(in super::super) use retry_window::arm_for_session as arm_changed_source_retry_for_session;
#[cfg(test)]
pub(super) use retry_window::expire as expire_retry_window;
pub(in super::super) use retry_window::record_failed_focused_test_with_source_for_session;

pub(super) fn expire_retry_window_for_session(
    buffer: &Handoff,
    command: Option<&str>,
    session_id: &str,
) {
    retry_window::expire_for_session(buffer, command, session_id);
}

pub(super) fn expire_all_retries(failures: &mut [FailedTest]) {
    retry_window::expire_all(failures);
}

pub(in super::super) use strategy::digest as strategy_digest;

#[cfg(test)]
#[path = "failure_tracker/tests.rs"]
mod tests;
