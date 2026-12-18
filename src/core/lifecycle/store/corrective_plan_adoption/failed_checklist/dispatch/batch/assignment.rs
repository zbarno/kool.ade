pub(super) fn assignment_matches(
    context: (Option<&str>, &str, &str, &str),
    fingerprint: &str,
    evidence: &str,
    reason: &str,
    record: &str,
) -> bool {
    let (context_fingerprint, context_evidence, context_reason, context_record) = context;
    context_fingerprint == Some(fingerprint)
        && context_evidence == evidence
        && context_reason == reason
        && context_record == record
}
