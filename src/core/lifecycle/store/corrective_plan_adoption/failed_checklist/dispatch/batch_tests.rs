use super::*;
use crate::{
    artifacts::planning_store::{PlanningStore, StoreMode},
    core::{
        implementation::ManagerRepairContextV1,
        lifecycle::TaskPhase,
        planning_work::{CodeReviewDispositionStatusV1, CodeReviewFindingDispositionV1, WorkKind},
    },
};

#[test]
fn manager_repair_disposition_must_match_the_active_root_cycle() {
    let active_cycle = "active-cycle";
    let historical_cycle = "historical-cycle";
    let matches = super::super::super::evidence::disposition_cycle_matches;

    assert!(matches(Some(active_cycle), Some(active_cycle)));
    assert!(!matches(None, Some(active_cycle)));
    assert!(!matches(Some(historical_cycle), Some(active_cycle)));
    assert!(matches(None, None));
    assert!(!matches(Some(historical_cycle), None));
}

#[test]
fn only_consumed_retry_validation_accepts_needs_attention_work() {
    assert!(super::work_status_matches(WorkStatus::InProgress, false));
    assert!(!super::work_status_matches(
        WorkStatus::NeedsAttention,
        false
    ));
    assert!(super::work_status_matches(WorkStatus::NeedsAttention, true));
    assert!(!super::work_status_matches(WorkStatus::Todo, true));
}

#[test]
fn consumed_repair_context_rejects_changed_reason_or_finding_record() {
    let expected = (
        Some("fingerprint"),
        "code-review-finding:canonical",
        "the approved repair rationale",
        "the receipt-derived finding record",
    );
    assert!(super::assignment_matches(
        expected,
        "fingerprint",
        "code-review-finding:canonical",
        "the approved repair rationale",
        "the receipt-derived finding record",
    ));
    assert!(!super::assignment_matches(
        (expected.0, expected.1, "tampered after claim", expected.3),
        "fingerprint",
        "code-review-finding:canonical",
        "the approved repair rationale",
        "the receipt-derived finding record",
    ));
    assert!(!super::assignment_matches(
        (expected.0, expected.1, expected.2, "tampered after claim"),
        "fingerprint",
        "code-review-finding:canonical",
        "the approved repair rationale",
        "the receipt-derived finding record",
    ));
    assert!(!super::assignment_matches(
        expected,
        "fingerprint",
        "code-review-finding:tampered",
        "the approved repair rationale",
        "the receipt-derived finding record",
    ));
}

#[test]
fn failed_checklist_dispatch_rejects_missing_planning_document() {
    let task_uid = id();
    let planning_item_uid = id();
    let root_uid = id();
    let mut task = super::super::super::tests::current_review::task_for_current_rejection(
        task_uid,
        id(),
        "2".repeat(40),
        "3".repeat(64),
        "4".repeat(64),
    );
    task.planning_item_uid = Some(planning_item_uid.clone());
    task.phase = TaskPhase::Repairing;
    let finding_id = "synthetic-current-finding";
    let summary = super::super::super::tests::current_review::summary_for_finding(
        &planning_item_uid,
        finding_id,
    );
    let store = PlanningStore {
        project_id: uuid::Uuid::new_v4(),
        root: std::path::PathBuf::new(),
        mode: StoreMode::ManagedLocal,
        published_repository_root: None,
        published_spec_pin: None,
    };

    let mut root = Work::new(
        format!("task:{root_uid}"),
        "Synthetic root".into(),
        "Synthetic goal".into(),
        "Synthetic detail".into(),
    );
    root.uid = root_uid.clone();
    root.task_intent_uid = Some(root_uid.clone());
    root.feature_uid = Some(task.feature_uid.clone());
    let finding = &summary.findings[0];
    let mut disposition_work = Work::new(
        "synthetic-disposition".into(),
        "Synthetic disposition".into(),
        "Synthetic request".into(),
        "Synthetic detail".into(),
    );
    disposition_work.uid = id();
    disposition_work.kind = WorkKind::CodeReviewDisposition;
    disposition_work.status = WorkStatus::InProgress;
    disposition_work.parent_uid = Some(planning_item_uid.clone());
    disposition_work.task_intent_uid = Some(root_uid);
    disposition_work.feature_uid = Some(task.feature_uid.clone());
    disposition_work.record_revision = 4;
    let evidence_ref = finding_evidence_id(&store, &summary, finding);
    let fingerprint = implementation::finding_fingerprint(finding);
    disposition_work.code_review_disposition = Some(CodeReviewFindingDispositionV1 {
        finding_id: finding.id.clone(),
        subject_hash: summary.subject_hash.clone(),
        scope: finding.scope,
        finding_fingerprint: Some(fingerprint.clone()),
        occurrence_count: 1,
        arbitration_attempts: 0,
        status: CodeReviewDispositionStatusV1::AssignedRepair,
        decision_reason: "Synthetic precise repair rationale".into(),
        owner_work_id: disposition_work.uid.clone(),
        evidence_ref: evidence_ref.clone(),
        receipt_binding: Some(implementation::receipt_binding(&summary)),
    });
    let receipt_binding = implementation::receipt_binding(&summary);
    let context = ManagerRepairContextV1 {
        work_id: disposition_work.uid.clone(),
        task_uid: planning_item_uid.clone(),
        finding_id: finding.id.clone(),
        finding_fingerprint: Some(fingerprint),
        reviewed_subject_hash: summary.subject_hash.clone(),
        reviewed_head_sha: summary.head_sha.clone(),
        evidence_ref,
        manager_reason: "Synthetic precise repair rationale".into(),
        finding_record: finding_record(&summary, finding),
        reviewed_receipt_binding: Some(receipt_binding.clone()),
        code_review_findings: Vec::new(),
    };
    let work = vec![root, disposition_work];
    assert!(
        validate_batch_context(
            &store,
            &work,
            &task,
            BatchContext {
                planning_item_uid: &planning_item_uid,
                context: &context,
                receipt_binding: &receipt_binding,
                summary: &summary,
                blockers: &[finding],
            },
            false,
        )
        .is_err()
    );
}

fn id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}
