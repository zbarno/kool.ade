use super::*;
use crate::core::lifecycle::{
    ConsolidatedRepairAuthorizationV1, CorrectivePlanAnchorV1, CorrectivePlanItemV1,
    CorrectivePlanV1, GateActor, GateDecision, GateReceipt, TaskPhase, TaskRecord,
};
use sha2::Digest as _;

fn hash(value: &str) -> String {
    format!("{:x}", sha2::Sha256::digest(value.as_bytes()))
}

#[test]
fn fresh_corrective_review_binds_planning_and_feature_labels_separately_from_lifecycle_ids() {
    let lifecycle_task_uid = "00000000-0000-4000-8000-000000000091";
    let planning_item_uid = "00000000-0000-4000-8000-000000000092";
    let lifecycle_feature_uid = "00000000-0000-4000-8000-000000000093";
    let approved_plan_sha256 = "a".repeat(64);
    let task_spec_sha256 = "b".repeat(64);
    let mut receipt = crate::core::implementation::code_review::tests::receipt();
    receipt.task_uid = planning_item_uid.into();
    receipt.feature_uid = "F-94".into();
    receipt.head_sha = "c".repeat(40);
    receipt.diff_hash = "d".repeat(64);
    receipt.subject_hash = "e".repeat(64);
    receipt.verdict.subject_hash = receipt.subject_hash.clone();
    receipt.verdict.pass = false;
    receipt.verdict.outcome =
        Some(crate::harness::prompt_catalog::ReviewOutcomeV1::BlockingFindings);
    receipt.verdict.findings = vec![
        serde_json::from_value(serde_json::json!({
            "id": "finding-synthetic",
            "requirement": "AC-1",
            "severity": "high",
            "category": "correctness",
            "location": "src/lib.rs",
            "evidence": ["synthetic evidence"],
            "repro": "reproduces",
            "proposed_correction": "correct the issue"
        }))
        .unwrap(),
    ];

    let prompt_sha256 = receipt.prompt.identity_sha256();
    let gate = |receipt_uid: &str, diff: &str, recorded_at_unix_ms| GateReceipt {
        receipt_uid: receipt_uid.into(),
        subject_uid: lifecycle_task_uid.into(),
        subject_sha256: diff.into(),
        actor: GateActor::IndependentReviewer,
        decision: GateDecision::ChangesRequested,
        recorded_at_unix_ms,
        evidence_refs: vec!["synthetic-review-evidence".into()],
        prompt_sha256: Some(prompt_sha256.clone()),
        prompt_manifest: Some(receipt.prompt.clone()),
        reviewer_run_id: Some(receipt.reviewer_run_id.clone()),
        author_run_id: Some(receipt.author_run_id.clone()),
        reviewer_session_id: Some(receipt.reviewer_session_id.clone()),
        author_session_id: Some(receipt.author_session_id.clone()),
    };
    let prior_gate = gate("00000000-0000-4000-8000-000000000094", &"f".repeat(64), 10);
    let rejected_gate = gate(
        "00000000-0000-4000-8000-000000000095",
        &receipt.diff_hash,
        20,
    );
    let prior_grant = ConsolidatedRepairAuthorizationV1 {
        task_uid: lifecycle_task_uid.into(),
        approved_plan_sha256: approved_plan_sha256.clone(),
        source_message_id: "prior-message".into(),
        source_context_sha256: "1".repeat(64),
        direction_decision_uid: "00000000-0000-4000-8000-000000000096".into(),
        direction_revision: 1,
        direction_created_at_unix_ms: 5,
        direction_sha256: "2".repeat(64),
        review_receipt_uid: prior_gate.receipt_uid.clone(),
        review_subject_sha256: "3".repeat(64),
        review_diff_sha256: prior_gate.subject_sha256.clone(),
        reviewed_head_sha: "4".repeat(40),
        blocking_finding_ids: vec!["finding-prior".into()],
        authorized_at_revision: 2,
        consumed: true,
        prior_review_bindings: Vec::new(),
        corrective_plan: None,
    };
    let items = vec![
        CorrectivePlanItemV1 {
            item_uid: "00000000-0000-4000-8000-000000000097".into(),
            instruction: "Address the rejected finding".into(),
        },
        CorrectivePlanItemV1 {
            item_uid: "00000000-0000-4000-8000-000000000098".into(),
            instruction: "Retain application verification".into(),
        },
    ];
    let plan = CorrectivePlanV1 {
        decision_uid: "00000000-0000-4000-8000-000000000099".into(),
        source_message_id: "corrective-message".into(),
        source_context_sha256: "5".repeat(64),
        direction_sha256: "6".repeat(64),
        task_spec_sha256: task_spec_sha256.clone(),
        approved_plan_sha256: approved_plan_sha256.clone(),
        rejected_head_sha: receipt.head_sha.clone(),
        rejected_diff_sha256: receipt.diff_hash.clone(),
        rejected_subject_sha256: receipt.subject_hash.clone(),
        rejected_receipt_uid: rejected_gate.receipt_uid.clone(),
        blocking_finding_ids: vec!["finding-synthetic".into()],
        prior_review_bindings: vec![crate::core::lifecycle::ConsolidatedRepairReviewBindingV1 {
            review_receipt_uid: prior_gate.receipt_uid.clone(),
            review_subject_sha256: prior_grant.review_subject_sha256.clone(),
            review_diff_sha256: prior_gate.subject_sha256.clone(),
            reviewed_head_sha: prior_grant.reviewed_head_sha.clone(),
        }],
        prior_grant: prior_grant.clone(),
        items: items.clone(),
        failed_checklist: None,
    };
    let current_grant = ConsolidatedRepairAuthorizationV1 {
        task_uid: lifecycle_task_uid.into(),
        approved_plan_sha256: approved_plan_sha256.clone(),
        source_message_id: plan.source_message_id.clone(),
        source_context_sha256: plan.source_context_sha256.clone(),
        direction_decision_uid: plan.decision_uid.clone(),
        direction_revision: 4,
        direction_created_at_unix_ms: 30,
        direction_sha256: plan.direction_sha256.clone(),
        review_receipt_uid: plan.rejected_receipt_uid.clone(),
        review_subject_sha256: plan.rejected_subject_sha256.clone(),
        review_diff_sha256: plan.rejected_diff_sha256.clone(),
        reviewed_head_sha: plan.rejected_head_sha.clone(),
        blocking_finding_ids: plan.blocking_finding_ids.clone(),
        authorized_at_revision: 5,
        consumed: true,
        prior_review_bindings: plan.prior_review_bindings.clone(),
        corrective_plan: Some(Box::new(CorrectivePlanAnchorV1 {
            task_spec_sha256: task_spec_sha256.clone(),
            prior_grant_decision_uid: prior_grant.direction_decision_uid.clone(),
            prior_grant_sha256: hash(&serde_json::to_string(&prior_grant).unwrap()),
            review_history_sha256: hash(
                &serde_json::to_string(&[prior_gate.clone(), rejected_gate.clone()]).unwrap(),
            ),
            review_history_revision: 5,
            plan_items_sha256: hash(&serde_json::to_string(&items).unwrap()),
        })),
    };
    let mut task = TaskRecord {
        schema_version: 1,
        task_uid: lifecycle_task_uid.into(),
        feature_uid: lifecycle_feature_uid.into(),
        planning_item_uid: Some(planning_item_uid.into()),
        task_spec_sha256: Some(task_spec_sha256),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::ReReview,
        revision: 6,
        approved_plan_sha256,
        implementation_sha256: Some("8".repeat(64)),
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: Some(rejected_gate.clone()),
        review_history: vec![prior_gate, rejected_gate],
        repair_attempts: 5,
        consolidated_repair: Some(current_grant),
        corrective_plan: Some(plan),
        qa_correction_authorization: None,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    };
    receipt.evidence_ids = vec![
        "validated-repair-checklist-v1".into(),
        "application-verification-results-v1".into(),
    ];
    let evidence_ids = receipt.evidence_ids.iter().cloned().collect();
    let requirements = vec!["direction_item=synthetic/1".into()];
    let current_head_sha = "9".repeat(40);
    let current_diff_hash = "8".repeat(64);
    let current_subject_hash = "b".repeat(64);

    macro_rules! context {
        ($receipt:expr, $task:expr) => {
            FreshCorrectiveReviewContext {
                receipt: $receipt,
                lifecycle_task: Some($task),
                feature_uid: "F-94",
                base_sha: ($receipt).base_sha.as_str(),
                head_sha: &current_head_sha,
                diff_hash: &current_diff_hash,
                subject_hash: &current_subject_hash,
                requirements: &requirements,
                checklist_requirement_ids: Some(&requirements),
                evidence_ids: &evidence_ids,
                has_application_verification: true,
            }
        };
    }
    assert!(fresh_corrective_review_is_authorized(context!(
        &receipt, &task
    )));

    task.planning_item_uid = Some(lifecycle_task_uid.into());
    assert!(!fresh_corrective_review_is_authorized(context!(
        &receipt, &task
    )));
    task.planning_item_uid = Some(planning_item_uid.into());
    receipt.feature_uid = "F-95".into();
    assert!(!fresh_corrective_review_is_authorized(context!(
        &receipt, &task
    )));
}
