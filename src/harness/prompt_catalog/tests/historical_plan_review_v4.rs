use super::*;

fn v4_receipt() -> PromptManifest {
    PromptManifest {
        role_version: "plan_reviewer/v4".into(),
        system_template_sha256:
            "fcedaaefe16dfc0da744829637fa91547e991926da2bcc2a13e7a1676da2f4a9".into(),
        policy_template_sha256:
            "7d883b0198159f09d1f87d2f3ca4e3c09683d06617eb6082aa22e5147b4e871a".into(),
        user_template_sha256:
            "b7f6c4d93ac19a59431c846cff28ff0136b79ff89db307424c45085b7794294d".into(),
        output_schema_version: "ReviewVerdictV1".into(),
        privilege_profile:
            "read_only_assigned_repository; isolated_fresh_review_context; source_read_resilience_v1"
                .into(),
        confirmed_full_suite_gates: Vec::new(),
    }
}

fn assigned_v3_resilient_receipt() -> PromptManifest {
    let mut manifest = render(&base(
        PromptRole::PlanReviewer,
        RolePayloadV1::Review {
            subject_revision: "synthetic-revision".into(),
            subject_hash: "a".repeat(64),
            author_run_id: "author-run".into(),
            reviewer_run_id: "reviewer-run".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
            requirements_matrix: vec!["REQ-1: synthetic requirement".into()],
            explicit_exclusions: vec![],
        },
    ))
    .unwrap()
    .manifest;
    let assigned_system = format!(
        "{}\nASSIGNED REPOSITORY SOURCE GUIDANCE\n{}",
        PromptRole::PlanReviewer.system().trim_end(),
        super::super::render::ASSIGNED_PLAN_REVIEW_GUIDANCE
    );
    manifest.system_template_sha256 = template_hash(&assigned_system);
    manifest.privilege_profile =
        super::super::render::ASSIGNED_PLAN_REVIEW_RESILIENT_PRIVILEGES.into();
    manifest
}

#[test]
fn assigned_v3_source_read_resilience_is_exact_and_ordinary_v3_is_unchanged() {
    let assigned = assigned_v3_resilient_receipt();
    assert!(assigned.system_template_sha256.starts_with("d32971cc"));
    assert_eq!(
        assigned.identity_sha256(),
        "14da2d20d074d026d9aa5c8e545eaf46ce7749e3ab101639c6e4d0550df76d5c"
    );
    assert_eq!(
        validate_prompt_manifest(&assigned),
        Ok(PromptRole::PlanReviewer)
    );

    let ordinary = render(&base(
        PromptRole::PlanReviewer,
        RolePayloadV1::Review {
            subject_revision: "synthetic-revision".into(),
            subject_hash: "a".repeat(64),
            author_run_id: "author-run".into(),
            reviewer_run_id: "reviewer-run".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
            requirements_matrix: vec!["REQ-1: synthetic requirement".into()],
            explicit_exclusions: vec![],
        },
    ))
    .unwrap()
    .manifest;
    assert!(ordinary.system_template_sha256.starts_with("d72dfc0e"));
    assert_eq!(
        validate_prompt_manifest(&ordinary),
        Ok(PromptRole::PlanReviewer)
    );

    let mut tampered = assigned;
    tampered.system_template_sha256 = ordinary.system_template_sha256;
    assert!(validate_prompt_manifest(&tampered).is_err());
    let mut spoofed = assigned_v3_resilient_receipt();
    spoofed.privilege_profile = "read_write_assigned_repository; source_read_resilience_v1".into();
    assert!(validate_prompt_manifest(&spoofed).is_err());
}

#[test]
fn historical_v4_assigned_receipt_and_review_outputs_validate() {
    let manifest = v4_receipt();
    assert_eq!(
        manifest.identity_sha256(),
        "67beeacb1e633a68a520452f5b84e22c826cc72c0e90c74c74a6b20d4eb66b34"
    );
    assert_eq!(
        validate_prompt_manifest(&manifest),
        Ok(PromptRole::PlanReviewerV4Historical)
    );

    let subject_hash = "a".repeat(64);
    let context = schemas::OutputValidationContext {
        expected_subject_hash: Some(&subject_hash),
        evidence_ids: ["plan:evidence".to_owned()].into(),
        required_requirements: vec!["REQ-1".into()],
        ..Default::default()
    };
    let pass = format!(
        r#"{{"subject_hash":"{}","pass":true,"outcome":"pass","coverage":[{{"requirement":"REQ-1","status":"pass","evidence":["plan:evidence"]}}],"findings":[],"untested":[]}}"#,
        subject_hash
    );
    assert!(matches!(
        schemas::validate_output_with_manifest(&manifest, &pass, &context),
        Ok(schemas::RoleOutputV1::Review(_))
    ));

    for limitation in [
        "The required baseline observation was unavailable.",
        "The assigned source read failed within its bounded retry.",
    ] {
        let unable = format!(
            r#"{{"subject_hash":"{subject_hash}","pass":false,"outcome":"review_unable","coverage":[{{"requirement":"REQ-1","status":"untested","evidence":[]}}],"findings":[],"untested":["{limitation}"]}}"#
        );
        assert!(matches!(
            schemas::validate_output_with_manifest(&manifest, &unable, &context),
            Ok(schemas::RoleOutputV1::Review(_))
        ));
    }

    let input = base(
        PromptRole::PlanReviewerV4Historical,
        RolePayloadV1::Review {
            subject_revision: "plan-1".into(),
            subject_hash,
            author_run_id: "author-run".into(),
            reviewer_run_id: "reviewer-run".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
            requirements_matrix: vec!["REQ-1: synthetic requirement".into()],
            explicit_exclusions: vec![],
        },
    );
    assert!(render(&input).unwrap_err().contains("cannot be issued"));
    assert!(render_assigned_plan_review(&input).is_err());
}

#[test]
fn historical_v4_assigned_receipt_rejects_tampering_and_profile_swaps() {
    let manifest = v4_receipt();
    for mutate in [0, 1, 2, 3, 4, 5] {
        let mut tampered = manifest.clone();
        match mutate {
            0 => tampered.system_template_sha256 = "0".repeat(64),
            1 => tampered.policy_template_sha256 = "0".repeat(64),
            2 => tampered.user_template_sha256 = "0".repeat(64),
            3 => tampered.output_schema_version = "ReviewVerdictV2".into(),
            4 => {
                tampered.privilege_profile =
                    "read_only_assigned_repository; isolated_fresh_review_context".into()
            }
            _ => tampered.role_version = "plan_reviewer/v3".into(),
        }
        assert!(validate_prompt_manifest(&tampered).is_err());
    }

    let mut swapped_profile = manifest;
    swapped_profile.privilege_profile =
        "read_only_assigned_repository; isolated_fresh_review_context".into();
    assert!(validate_prompt_manifest(&swapped_profile).is_err());
}
