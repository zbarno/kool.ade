use super::has_matching_verification_evidence;

#[test]
fn approved_retry_requires_the_exact_verified_evidence_reference() {
    let hash = "a".repeat(64);
    let evidence_ids = vec!["application-verification-results-v1".to_owned()];
    let matching_refs = vec![format!("verification-sha256:{hash}")];

    assert!(has_matching_verification_evidence(
        &hash,
        &evidence_ids,
        &matching_refs
    ));
    assert!(!has_matching_verification_evidence(
        &hash,
        &evidence_ids,
        &[format!("verification-sha256:{}", "b".repeat(64))]
    ));
    assert!(!has_matching_verification_evidence(
        &hash,
        &[],
        &matching_refs
    ));
}
