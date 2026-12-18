use super::*;
use crate::artifacts::planning_store::{PlanningStore, StoreMode};
use crate::core::planning_work::{
    CodeReviewDispositionStatusV1, CodeReviewFindingDispositionV1, TaskIntentCycleV1, Work,
    WorkKind, WorkStatus,
};

#[test]
fn failed_checklist_rejects_changed_current_disposition_binding() {
    let mut fixture = disposition_fixture();
    fixture
        .item
        .code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = Some("0".repeat(64));

    let error = validate_disposition(&fixture, fixture.item.clone()).unwrap_err();
    assert!(error.to_string().contains("stale or misbound"));
}

#[test]
fn failed_checklist_rejects_raw_finding_id_as_disposition_evidence() {
    let mut fixture = disposition_fixture();
    let disposition = fixture.item.code_review_disposition.as_mut().unwrap();
    disposition.evidence_ref = disposition.finding_id.clone();

    let error = validate_disposition(&fixture, fixture.item.clone()).unwrap_err();
    assert!(error.to_string().contains("stale or misbound"));
}

#[test]
fn failed_checklist_accepts_catalog_receipt_for_current_disposition() {
    let fixture = disposition_fixture();

    assert!(validate_disposition(&fixture, fixture.item.clone()).is_ok());
}

#[test]
fn failed_checklist_rejects_missing_or_stale_disposition_cycle() {
    let fixture = disposition_fixture();

    let mut missing_cycle = fixture.item.clone();
    missing_cycle.task_intent_cycle_uid = None;
    let error = validate_disposition(&fixture, missing_cycle).unwrap_err();
    assert!(error.to_string().contains("stale or misbound"));

    let mut stale_cycle = fixture.item.clone();
    stale_cycle.task_intent_cycle_uid = Some(id());
    let error = validate_disposition(&fixture, stale_cycle).unwrap_err();
    assert!(error.to_string().contains("stale or misbound"));
}

struct DispositionFixture {
    store: PlanningStore,
    task: crate::core::lifecycle::TaskRecord,
    root_uid: String,
    root: Work,
    summary: crate::core::implementation::ManagerCodeReviewFindings,
    pairs: Vec<crate::core::lifecycle::FailedChecklistFindingBindingV1>,
    item: Work,
}

fn disposition_fixture() -> DispositionFixture {
    let root_uid = id();
    let cycle_uid = root_uid.clone();
    let task = super::current_review::task_for_current_rejection(
        id(),
        id(),
        "2".repeat(40),
        "3".repeat(64),
        "4".repeat(64),
    );
    let summary = super::current_review::summary_for_finding(
        "synthetic-planning-item",
        "synthetic-current-finding",
    );
    let store = test_store();
    let mut root = Work::new(
        format!("task:{root_uid}"),
        "Synthetic active task".into(),
        "Synthetic task goal".into(),
        "Synthetic task detail".into(),
    );
    root.uid = root_uid.clone();
    root.kind = WorkKind::Feature;
    root.status = WorkStatus::InProgress;
    root.task_intent_uid = Some(root_uid.clone());
    root.feature_uid = Some(task.feature_uid.clone());
    root.task_intent_cycle_uid = Some(cycle_uid.clone());
    root.task_intent_cycles = vec![TaskIntentCycleV1 {
        uid: cycle_uid.clone(),
        sequence: 1,
        goal: "Synthetic active cycle".into(),
        work_uid: root_uid.clone(),
        started_at_ms: None,
    }];

    let finding = &summary.findings[0];
    let mut item = Work::new(
        "synthetic-disposition".into(),
        "Synthetic disposition".into(),
        "Synthetic request".into(),
        "Synthetic detail".into(),
    );
    item.uid = id();
    item.kind = WorkKind::CodeReviewDisposition;
    item.status = WorkStatus::NeedsAttention;
    item.parent_uid = Some("synthetic-planning-item".into());
    item.task_intent_uid = Some(root_uid.clone());
    item.task_intent_cycle_uid = Some(cycle_uid);
    item.feature_uid = Some(task.feature_uid.clone());
    item.record_revision = 1;
    item.code_review_disposition = Some(CodeReviewFindingDispositionV1 {
        finding_id: finding.id.clone(),
        subject_hash: summary.subject_hash.clone(),
        scope: finding.scope,
        finding_fingerprint: Some(crate::core::implementation::finding_fingerprint(finding)),
        occurrence_count: 1,
        arbitration_attempts: 0,
        status: CodeReviewDispositionStatusV1::AssignedRepair,
        decision_reason: "synthetic reason".into(),
        owner_work_id: item.uid.clone(),
        evidence_ref: super::super::dispatch::finding_evidence_id(&store, &summary, finding),
        receipt_binding: Some(crate::core::implementation::receipt_binding(&summary)),
    });
    let pairs = vec![crate::core::lifecycle::FailedChecklistFindingBindingV1 {
        finding_id: finding.id.clone(),
        prior_item_index: 0,
        prior_item_uid: id(),
    }];

    DispositionFixture {
        store,
        task,
        root_uid,
        root,
        summary,
        pairs,
        item,
    }
}

fn validate_disposition(
    fixture: &DispositionFixture,
    item: Work,
) -> Result<
    Vec<crate::artifacts::planning_store::RecordRevisionCheck>,
    crate::artifacts::planning_store::StoreError,
> {
    super::super::evidence::validate_disposition_work(
        &fixture.store,
        &[fixture.root.clone(), item],
        &fixture.root_uid,
        &fixture.task,
        "synthetic-planning-item",
        &fixture.summary,
        &fixture.pairs,
    )
}

fn test_store() -> PlanningStore {
    PlanningStore {
        project_id: uuid::Uuid::new_v4(),
        root: std::path::PathBuf::new(),
        mode: StoreMode::ManagedLocal,
        published_repository_root: None,
        published_spec_pin: None,
    }
}
