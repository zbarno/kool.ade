use super::*;

#[test]
fn independent_review_receipts_require_a_current_prompt_and_artifact_hash() {
    let mut receipt = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &id(),
    );
    assert!(receipt.validate().is_ok());
    receipt.subject_sha256 = "not-a-digest".into();
    assert!(receipt.validate().is_err());
    receipt.subject_sha256 = "a".repeat(64);
    receipt.prompt_sha256 = None;
    assert!(receipt.validate().is_err());
    set_prompt_role(
        &mut receipt,
        crate::harness::prompt_catalog::PromptRole::CodeReviewer,
    );
    receipt.prompt_manifest.as_mut().unwrap().role_version = "code_review/v99".into();
    assert!(receipt.validate().is_err());
}

#[test]
fn assigned_v3_resilient_plan_review_is_validated_as_a_plan_reviewer() {
    use sha2::Digest as _;

    let mut receipt = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &id(),
    );
    let mut manifest =
        review_prompt_manifest(crate::harness::prompt_catalog::PromptRole::PlanReviewer);
    let system = format!(
        "{}\nASSIGNED REPOSITORY SOURCE GUIDANCE\nFor repository source reads, omit the optional timeout_seconds so Kool.ad/e uses its bounded 300-second default; do not set a shorter timeout. Read economically: inspect the repository layout and relevant files, then use focused searches and targeted reads instead of repeatedly scanning the whole repository. If a repository source read fails transiently, retry that same read once within this approved review. Do not request broader access or another approval.",
        crate::harness::prompt_catalog::PromptRole::PlanReviewer
            .system()
            .trim_end()
    );
    manifest.system_template_sha256 = format!("{:x}", sha2::Sha256::digest(system.as_bytes()));
    manifest.privilege_profile =
        "read_only_assigned_repository; isolated_fresh_review_context; source_read_resilience_v1"
            .into();
    receipt.prompt_sha256 = Some(manifest.identity_sha256());
    receipt.prompt_manifest = Some(manifest);
    assert!(
        receipt
            .prompt_manifest
            .as_ref()
            .unwrap()
            .system_template_sha256
            .starts_with("d32971cc")
    );
    assert_eq!(
        receipt.prompt_role(),
        Some(crate::harness::prompt_catalog::PromptRole::PlanReviewer)
    );
    assert!(receipt.has_plan_reviewer_manifest());
    assert!(receipt.validate().is_ok());
}

#[test]
fn historical_v4_plan_approval_receipts_validate_only_with_the_exact_manifest() {
    let mut receipt = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &id(),
    );
    super::use_historical_v4_plan_review(&mut receipt);
    assert_eq!(
        receipt.prompt_role(),
        Some(crate::harness::prompt_catalog::PromptRole::PlanReviewerV4Historical)
    );
    assert!(receipt.has_plan_reviewer_manifest());
    assert!(receipt.validate().is_ok());

    let mut tampered = receipt.clone();
    tampered
        .prompt_manifest
        .as_mut()
        .unwrap()
        .system_template_sha256 = "0".repeat(64);
    assert!(tampered.prompt_role().is_none());
    assert!(tampered.validate().is_err());

    let mut privilege_spoof = receipt;
    privilege_spoof
        .prompt_manifest
        .as_mut()
        .unwrap()
        .privilege_profile = "read_write_assigned_repository; source_read_resilience_v1".into();
    privilege_spoof.prompt_sha256 = Some(
        privilege_spoof
            .prompt_manifest
            .as_ref()
            .unwrap()
            .identity_sha256(),
    );
    assert!(privilege_spoof.prompt_role().is_none());
    assert!(privilege_spoof.validate().is_err());
}
