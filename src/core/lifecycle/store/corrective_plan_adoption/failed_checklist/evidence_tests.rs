use super::disposition_cycle_matches;
use crate::core::{
    implementation::FailedChecklistAliasProof,
    lifecycle::{CorrectivePlanItemV1, CorrectivePlanV1, FailedChecklistRemediationV1},
};

#[test]
fn disposition_cycle_must_match_the_active_root_cycle_exactly() {
    let active_cycle = "active-cycle";
    let stale_cycle = "historical-cycle";

    assert!(disposition_cycle_matches(
        Some(active_cycle),
        Some(active_cycle)
    ));
    assert!(!disposition_cycle_matches(None, Some(active_cycle)));
    assert!(!disposition_cycle_matches(
        Some(stale_cycle),
        Some(active_cycle)
    ));
    assert!(disposition_cycle_matches(None, None));
    assert!(!disposition_cycle_matches(Some(stale_cycle), None));
}

#[test]
fn nested_recovery_requires_a_failed_item_alias_proof_bound_to_its_plan_item() {
    let plan = nested_prior_plan();
    let proof = FailedChecklistAliasProof {
        item_index: 0,
        item_uid: "00000000-0000-4000-8000-000000000011".into(),
        changed_path: "src/synthetic.rs".into(),
        test_name: "_synthetic_alias".into(),
        source_blob_sha256: "a".repeat(64),
    };

    assert!(
        super::alias_proof::validate_alias_proof(std::slice::from_ref(&proof), &[0], &plan).is_ok()
    );
    assert!(super::alias_proof::validate_alias_proof(&[], &[0], &plan).is_err());

    let mut wrong_item = proof.clone();
    wrong_item.item_index = 1;
    assert!(
        super::alias_proof::validate_alias_proof(std::slice::from_ref(&wrong_item), &[0], &plan)
            .is_err()
    );

    let mut tampered = proof;
    tampered.source_blob_sha256 = "not-a-digest".into();
    assert!(
        super::alias_proof::validate_alias_proof(std::slice::from_ref(&tampered), &[0], &plan)
            .is_err()
    );
}

fn nested_prior_plan() -> CorrectivePlanV1 {
    let mut plan = CorrectivePlanV1 {
        decision_uid: "00000000-0000-4000-8000-000000000001".into(),
        source_message_id: "synthetic-message".into(),
        source_context_sha256: "a".repeat(64),
        direction_sha256: "b".repeat(64),
        task_spec_sha256: "c".repeat(64),
        approved_plan_sha256: "d".repeat(64),
        rejected_head_sha: "1".repeat(40),
        rejected_diff_sha256: "e".repeat(64),
        rejected_subject_sha256: "f".repeat(64),
        rejected_receipt_uid: "00000000-0000-4000-8000-000000000002".into(),
        blocking_finding_ids: vec!["synthetic-finding".into()],
        prior_review_bindings: Vec::new(),
        prior_grant: crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
            task_uid: "00000000-0000-4000-8000-000000000003".into(),
            approved_plan_sha256: "d".repeat(64),
            source_message_id: "synthetic-grant".into(),
            source_context_sha256: "a".repeat(64),
            direction_decision_uid: "00000000-0000-4000-8000-000000000004".into(),
            direction_revision: 1,
            direction_created_at_unix_ms: 1,
            direction_sha256: "b".repeat(64),
            review_receipt_uid: "00000000-0000-4000-8000-000000000005".into(),
            review_subject_sha256: "f".repeat(64),
            review_diff_sha256: "e".repeat(64),
            reviewed_head_sha: "2".repeat(40),
            blocking_finding_ids: vec!["synthetic-finding".into()],
            authorized_at_revision: 1,
            consumed: true,
            prior_review_bindings: Vec::new(),
            corrective_plan: None,
        },
        items: vec![
            CorrectivePlanItemV1 {
                item_uid: "00000000-0000-4000-8000-000000000011".into(),
                instruction: "Synthetic failed item".into(),
            },
            CorrectivePlanItemV1 {
                item_uid: "00000000-0000-4000-8000-000000000012".into(),
                instruction: "Synthetic passed item".into(),
            },
        ],
        failed_checklist: None,
    };
    plan.failed_checklist = Some(Box::new(FailedChecklistRemediationV1 {
        prior_plan: Box::new(plan.clone()),
        prior_decision_uid: plan.decision_uid.clone(),
        rejected_receipt_uid: "00000000-0000-4000-8000-000000000006".into(),
        rejected_head_sha: "3".repeat(40),
        rejected_diff_sha256: "9".repeat(64),
        rejected_subject_sha256: "8".repeat(64),
        blocking_finding_ids: vec!["synthetic-finding".into()],
        review_receipt_sha256: "7".repeat(64),
        revised_decision_uid: "00000000-0000-4000-8000-000000000007".into(),
        revised_direction_text: "Synthetic prior amendment".into(),
        prior_item_uids: Vec::new(),
        failed_item_indexes: vec![0],
        bindings: Vec::new(),
    }));
    plan
}
