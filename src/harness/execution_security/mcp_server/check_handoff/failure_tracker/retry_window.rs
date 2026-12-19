use super::{FailedTest, FailureEvidence, Handoff, tracked_test_filter};

pub(super) fn new_failure(
    name: String,
    filter: &str,
    strategy_digest: Option<[u8; 32]>,
    source_digest: Option<[u8; 32]>,
    request_sequence: Option<u64>,
    session_id: Option<&str>,
) -> FailedTest {
    let mut failed = FailedTest {
        name,
        filter: filter.to_owned(),
        failures: 1,
        diagnostic_strategy: strategy_digest,
        accepted_strategies: strategy_digest.into_iter().collect(),
        pending_strategies: Vec::new(),
        validated_source_digest: None,
        validated_request_sequence: None,
        validated_session_id: None,
        validated_failures: 0,
        retry_digest: None,
        retry_session_id: None,
        retry_filter: None,
        retry_spent: false,
        spent_digest: None,
    };
    record_validated_failure(&mut failed, source_digest, request_sequence, session_id);
    failed
}

pub(super) fn clear_validated_proof(failed: &mut FailedTest) {
    failed.validated_source_digest = None;
    failed.validated_request_sequence = None;
    failed.validated_session_id = None;
    failed.validated_failures = 0;
}

pub(super) fn record_validated_failure(
    failed: &mut FailedTest,
    source_digest: Option<[u8; 32]>,
    request_sequence: Option<u64>,
    session_id: Option<&str>,
) {
    let (Some(digest), Some(sequence), Some(session)) =
        (source_digest, request_sequence, session_id)
    else {
        return;
    };
    if failed.validated_session_id.as_deref() == Some(session)
        && failed
            .validated_request_sequence
            .is_some_and(|previous| sequence <= previous)
    {
        return;
    }
    failed.validated_failures = if failed.validated_session_id.as_deref() == Some(session)
        && failed
            .validated_request_sequence
            .is_some_and(|previous| sequence > previous)
    {
        failed.validated_failures.saturating_add(1).min(2)
    } else {
        1
    };
    failed.validated_source_digest = Some(digest);
    failed.validated_request_sequence = Some(sequence);
    failed.validated_session_id = Some(session.to_owned());
}

pub(in super::super::super) fn record_failed_focused_test_with_source_for_session(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    evidence: FailureEvidence<'_>,
) -> Option<String> {
    super::record::record_failure(buffer, command, stdout, stderr, evidence)
}

pub(super) fn consume(
    failures: &mut [FailedTest],
    affected: &[String],
    session_id: Option<&str>,
    filter: &str,
) -> bool {
    if affected.is_empty()
        || !failures
            .iter()
            .filter(|failed| affected.contains(&failed.name))
            .all(|failed| {
                !failed.retry_spent
                    && failed.retry_digest.is_some()
                    && failed.retry_session_id.as_deref() == session_id
                    && failed
                        .retry_filter
                        .as_deref()
                        .is_none_or(|retry| retry == filter)
            })
    {
        return false;
    }
    for failed in failures {
        if affected.contains(&failed.name) {
            failed.spent_digest = failed.retry_digest.take();
            failed.retry_session_id = None;
            failed.retry_filter = None;
            failed.retry_spent = true;
        }
    }
    true
}

pub(super) fn expire_matching(failures: &mut [FailedTest], affected: &[String]) {
    for failed in failures {
        if affected.contains(&failed.name) {
            expire_one(failed);
        }
    }
}

pub(super) fn expire_all(failures: &mut [FailedTest]) {
    for failed in failures {
        expire_one(failed);
    }
}

#[cfg(test)]
pub(in super::super) fn expire(buffer: &Handoff, command: Option<&str>) {
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    expire_locked(&mut state.failures, command);
}

pub(super) fn expire_for_session(buffer: &Handoff, command: Option<&str>, session_id: &str) {
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if state.active_bridge_session_id.as_deref() != Some(session_id) {
        return;
    }
    expire_locked(&mut state.failures, command);
}

fn expire_locked(failures: &mut [FailedTest], command: Option<&str>) {
    let filter = command.and_then(tracked_test_filter);
    for failed in failures {
        let same_filter = filter.is_some_and(|filter| {
            failed
                .retry_filter
                .as_deref()
                .map_or_else(|| failed.name.contains(filter), |retry| retry == filter)
        });
        if !same_filter {
            expire_one(failed);
        }
    }
}

fn expire_one(failed: &mut FailedTest) {
    if failed.retry_digest.take().is_some() {
        failed.retry_spent = true;
    }
    failed.retry_session_id = None;
    failed.retry_filter = None;
}

pub(in super::super::super) fn arm_for_session(
    buffer: &Handoff,
    source_digest: [u8; 32],
    request_sequence: u64,
    session_id: &str,
) {
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if state.active_bridge_session_id.as_deref() != Some(session_id) {
        return;
    }
    for failed in &mut state.failures {
        if failed.failures >= 2
            && failed.validated_failures >= 2
            && !failed.retry_spent
            && failed.validated_session_id.as_deref() == Some(session_id)
            && failed.spent_digest != Some(source_digest)
            && failed
                .validated_source_digest
                .is_some_and(|previous| previous != source_digest)
            && failed
                .validated_request_sequence
                .is_some_and(|previous| request_sequence > previous)
        {
            failed.retry_digest = Some(source_digest);
            failed.retry_session_id = Some(session_id.to_owned());
            failed.retry_filter = Some(failed.filter.clone());
        }
    }
}
