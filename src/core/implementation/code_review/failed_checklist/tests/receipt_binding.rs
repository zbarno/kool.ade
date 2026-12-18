#[test]
fn receipt_feature_binding_uses_ticket_feature_id_instead_of_lifecycle_identity() {
    assert_eq!(
        super::super::helpers::feature_uid("# Synthetic task\n\nFeature: F77\n"),
        Some("F77".into())
    );
    assert_eq!(super::super::helpers::feature_uid("Feature: missing"), None);
}

#[test]
fn receipt_validation_rejects_tampered_reviewer_role_and_subject() {
    let mut candidate = crate::core::implementation::code_review::tests::receipt();
    candidate.prompt.role_version = "unrecognized-role-v1".into();
    assert!(super::super::super::validate_receipt(&candidate).is_err());

    let mut candidate = crate::core::implementation::code_review::tests::receipt();
    candidate.verdict.subject_hash = "9".repeat(64);
    assert!(super::super::super::validate_receipt(&candidate).is_err());
}
