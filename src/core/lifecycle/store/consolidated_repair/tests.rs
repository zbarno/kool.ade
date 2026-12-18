use super::validate_direction;
mod prior_grant;
use crate::{
    artifacts::planning_store::{PlanningStore, StoreMode},
    core::{
        lifecycle::{
            ConsolidatedRepairAuthorizationV1, GateActor, GateDecision, GateReceipt, TaskPhase,
            TaskRecord,
        },
        planning_work::{
            TaskDecisionAuthorityReceiptV1, TaskDecisionRecordV1, TaskDecisionSourceV1,
            TaskDecisionStatusV1, TaskIntentCycleV1, Work, WorkKind, WorkStatus,
        },
    },
};

struct Fixture(std::path::PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "koolade-corrective-direction-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> PlanningStore {
        PlanningStore::new(uuid::Uuid::new_v4(), &self.0, StoreMode::ManagedLocal)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ids() -> (String, String, String, String) {
    (id(), id(), id(), id())
}

fn id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

fn fixture_records() -> (TaskRecord, ConsolidatedRepairAuthorizationV1, Work) {
    use sha2::Digest as _;

    let (task_uid, root_uid, feature_uid, decision_uid) = ids();
    let cycle_uid = root_uid.clone();
    let text = "operator direction".to_owned();
    let source_message_id = "synthetic-message".to_owned();
    let source_context_sha256 = "c".repeat(64);
    let direction_sha256 = format!("{:x}", sha2::Sha256::digest(text.as_bytes()));
    let mut root = Work::new(
        "task:root".into(),
        "Root".into(),
        "goal".into(),
        "detail".into(),
    );
    root.uid = root_uid.clone();
    root.key = format!("task:{root_uid}");
    root.kind = WorkKind::Feature;
    root.status = WorkStatus::InProgress;
    root.feature_uid = Some(feature_uid.clone());
    root.task_intent_uid = Some(root_uid.clone());
    root.task_intent_cycle_uid = Some(cycle_uid.clone());
    root.task_intent_cycles.push(TaskIntentCycleV1 {
        uid: cycle_uid.clone(),
        sequence: 1,
        goal: "goal".into(),
        work_uid: root_uid.clone(),
        started_at_ms: None,
    });
    root.task_decisions.push(TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid: decision_uid.clone(),
        task_uid: task_uid.clone(),
        task_intent_uid: root_uid.clone(),
        task_intent_cycle_uid: Some(cycle_uid),
        feature_uid: feature_uid.clone(),
        task_spec_sha256: "a".repeat(64),
        approved_plan_sha256: "b".repeat(64),
        source_message_id: source_message_id.clone(),
        source_context_sha256: source_context_sha256.clone(),
        source: TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: GateActor::User,
        authorization_receipt: TaskDecisionAuthorityReceiptV1 {
            schema_version: 1,
            receipt_uid: id(),
            task_uid: task_uid.clone(),
            task_intent_uid: root_uid.clone(),
            feature_uid: feature_uid.clone(),
            task_spec_sha256: "a".repeat(64),
            approved_plan_sha256: "b".repeat(64),
            source_context_sha256: source_context_sha256.clone(),
            source_message_id: source_message_id.clone(),
            subject_sha256: direction_sha256.clone(),
            recorded_at_unix_ms: 2,
        },
        affected_requirement_ids: vec!["REQ-1".into()],
        created_at_unix_ms: 2,
        created_revision: 4,
        status: TaskDecisionStatusV1::Active,
        text,
    });
    let review = GateReceipt {
        receipt_uid: id(),
        subject_uid: task_uid.clone(),
        subject_sha256: "d".repeat(64),
        actor: GateActor::IndependentReviewer,
        decision: GateDecision::ChangesRequested,
        recorded_at_unix_ms: 1,
        evidence_refs: Vec::new(),
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: None,
        author_run_id: None,
        reviewer_session_id: None,
        author_session_id: None,
    };
    let task = TaskRecord {
        schema_version: 1,
        task_uid: task_uid.clone(),
        feature_uid,
        planning_item_uid: Some(id()),
        task_spec_sha256: Some("a".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: vec!["REQ-1".into()],
        phase: TaskPhase::Repairing,
        revision: 4,
        approved_plan_sha256: "b".repeat(64),
        implementation_sha256: Some("d".repeat(64)),
        reviewed_code_head_sha: Some("e".repeat(40)),
        reviewed_code_subject_sha256: Some("f".repeat(64)),
        code_review: Some(review.clone()),
        review_history: vec![review],
        repair_attempts: 3,
        consolidated_repair: None,
        corrective_plan: None,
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
    let authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid,
        approved_plan_sha256: "b".repeat(64),
        source_message_id,
        source_context_sha256,
        direction_decision_uid: decision_uid,
        direction_revision: 4,
        direction_created_at_unix_ms: 2,
        direction_sha256,
        review_receipt_uid: id(),
        review_subject_sha256: "f".repeat(64),
        review_diff_sha256: "d".repeat(64),
        reviewed_head_sha: "e".repeat(40),
        blocking_finding_ids: vec!["finding-1".into()],
        authorized_at_revision: 4,
        consumed: false,
        prior_review_bindings: Vec::new(),
        corrective_plan: None,
    };
    (task, authorization, root)
}

#[test]
fn accepts_distinct_ticket_and_task_intent_owner_without_immutable_task_goal() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (task, authorization, root) = fixture_records();
    assert_ne!(task.task_uid, root.uid);
    assert_ne!(task.planning_item_uid.as_deref(), Some(root.uid.as_str()));
    assert_ne!(
        Some(task.task_uid.as_str()),
        task.planning_item_uid.as_deref()
    );
    assert!(
        crate::core::lifecycle::plan_snapshot::workflow_task_intent(&store, &task.feature_uid)
            .unwrap()
            .is_none()
    );
    crate::core::planning_work::save(&store, &[root]).unwrap();
    assert!(validate_direction(&store, &task, &authorization).is_ok());
}

#[test]
fn accepts_legacy_owner_without_feature_field() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (task, authorization, mut root) = fixture_records();
    root.feature_uid = None;
    crate::core::planning_work::save(&store, &[root]).unwrap();
    assert!(validate_direction(&store, &task, &authorization).is_ok());
}

#[test]
fn rejects_durable_source_change_markers_before_ordinary_repair_authorization() {
    use sha2::Digest as _;

    let fixture = Fixture::new();
    let store = fixture.store();
    let (task, mut authorization, mut root) = fixture_records();
    let text = "repair-checklist item-1 require-source-change=src/main.rs item-2 recover";
    let direction = &mut root.task_decisions[0];
    direction.text = text.into();
    let digest = format!("{:x}", sha2::Sha256::digest(text.as_bytes()));
    direction.authorization_receipt.subject_sha256 = digest.clone();
    authorization.direction_sha256 = digest;
    crate::core::planning_work::save(&store, &[root]).unwrap();

    assert!(validate_direction(&store, &task, &authorization).is_err());
}

#[test]
fn rejects_stale_task_binding_and_missing_owner_root() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (task, authorization, root) = fixture_records();
    crate::core::planning_work::save(&store, &[root]).unwrap();
    let mut stale = task.clone();
    stale.approved_plan_sha256 = "9".repeat(64);
    assert!(validate_direction(&store, &stale, &authorization).is_err());

    let mut misbound_feature = task.clone();
    misbound_feature.feature_uid = id();
    assert!(validate_direction(&store, &misbound_feature, &authorization).is_err());

    let other_fixture = Fixture::new();
    let empty_store = other_fixture.store();
    assert!(validate_direction(&empty_store, &task, &authorization).is_err());
}

#[test]
fn rejects_immutable_task_goal_bound_to_another_owner() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (task, authorization, root) = fixture_records();
    crate::core::planning_work::save(&store, &[root]).unwrap();
    let (path, bytes) = crate::core::lifecycle::plan_snapshot::prepare_task_goal(
        &store,
        uuid::Uuid::new_v4(),
        &task.feature_uid,
        "Synthetic task goal",
    )
    .unwrap();
    store.atomic_write(path, &bytes).unwrap();
    assert!(validate_direction(&store, &task, &authorization).is_err());
}

#[test]
fn rejects_malformed_raw_corrective_checklist() {
    let uid = id();
    assert!(
        crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
            &uid,
            "prefix repair-checklist item-1 fix item-2 verify"
        )
        .is_err()
    );
    assert!(
        crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
            &uid,
            "repair-checklist item-2 verify item-1 fix"
        )
        .is_err()
    );
    let parsed = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        &uid,
        "repair-checklist item-1 fix item-2 verify",
    )
    .unwrap();
    assert_eq!(
        parsed[0].item_uid,
        crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
            &uid,
            "repair-checklist item-1 fix item-2 verify",
        )
        .unwrap()[0]
            .item_uid
    );
}
