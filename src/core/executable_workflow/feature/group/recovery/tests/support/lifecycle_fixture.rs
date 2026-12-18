use crate::{
    artifacts::planning_store::PlanningStore,
    core::lifecycle::{
        FeatureEvent, FeatureGoal, FeaturePhase, GateActor, GateDecision, GateReceipt,
        LifecycleStore, TaskPhase, TaskRecord,
    },
    harness::prompt_catalog::{PromptRole, RoleInputV1, RolePayloadV1, render},
};

pub(super) fn persist_task(store: &PlanningStore, task_uid: &str, planning_uid: &str) {
    let lifecycle = LifecycleStore::new(store);
    let mut feature = FeatureGoal {
        schema_version: 1,
        feature_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
        original_intent: "Synthetic recovery fixture".into(),
        draft: "Persist a lifecycle task for recovery scope validation.".into(),
        scope: vec!["recovery fixture".into()],
        non_goals: Vec::new(),
        revision: 0,
        phase: FeaturePhase::Exploring,
        approved_plan_sha256: None,
        plan_snapshot_uid: None,
        plan_snapshot_sha256: None,
        unresolved_questions: Vec::new(),
        decision_refs: Vec::new(),
        review_refs: Vec::new(),
        readiness_evidence_refs: Vec::new(),
        task_uids: Vec::new(),
    };
    lifecycle
        .create_feature(&feature, &uuid::Uuid::new_v4().to_string())
        .unwrap();
    feature = lifecycle.load_feature(&feature.feature_uid).unwrap();
    let feature_uid = feature.feature_uid.clone();
    let plan_sha = feature.plan_sha256();
    let mut apply = |event| {
        feature = lifecycle
            .apply_feature_event(
                &feature_uid,
                feature.revision,
                &uuid::Uuid::new_v4().to_string(),
                event,
            )
            .unwrap();
    };
    apply(FeatureEvent::ReadinessRecorded {
        evidence_refs: vec!["synthetic/recovery-fixture".into()],
    });
    apply(FeatureEvent::PlanReady {
        plan_sha256: plan_sha.clone(),
    });
    apply(FeatureEvent::UserPlanDecision(receipt(
        GateActor::User,
        &feature_uid,
        &plan_sha,
        None,
    )));
    let manifest = render(&RoleInputV1 {
        role: PromptRole::PlanReviewer,
        workspace_uid: store.project_id.hyphenated().to_string(),
        feature_uid: feature_uid.clone(),
        task_uid: None,
        original_goal: "Synthetic recovery fixture".into(),
        approved_spec_ref: None,
        approved_spec_hash: None,
        decision_refs: Vec::new(),
        evidence_manifest: Vec::new(),
        execution_policy_ref: "recovery-fixture/v1".into(),
        output_schema_version: PromptRole::PlanReviewer.output_schema_version().into(),
        payload: RolePayloadV1::Review {
            subject_revision: "fixture-plan".into(),
            subject_hash: plan_sha.clone(),
            author_run_id: "00000000-0000-4000-8000-000000000001".into(),
            reviewer_run_id: "00000000-0000-4000-8000-000000000002".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000003".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000004".into()),
            requirements_matrix: Vec::new(),
            explicit_exclusions: Vec::new(),
        },
    })
    .unwrap()
    .manifest;
    let review = receipt(
        GateActor::IndependentReviewer,
        &feature_uid,
        &plan_sha,
        Some(manifest),
    );
    apply(FeatureEvent::PlanReview(review));
    apply(FeatureEvent::TaskGraphCreated {
        plan_sha256: plan_sha.clone(),
    });
    lifecycle
        .create_task(
            &TaskRecord {
                schema_version: 1,
                task_uid: task_uid.into(),
                feature_uid,
                planning_item_uid: Some(planning_uid.into()),
                task_spec_sha256: Some("d".repeat(64)),
                parent_task_uid: None,
                subtask_uids: Vec::new(),
                dependency_task_uids: Vec::new(),
                approved_requirement_ids: Vec::new(),
                phase: TaskPhase::Ready,
                revision: 0,
                approved_plan_sha256: plan_sha,
                implementation_sha256: None,
                reviewed_code_head_sha: None,
                reviewed_code_subject_sha256: None,
                code_review: None,
                review_history: Vec::new(),
                repair_attempts: 0,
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
            },
            &uuid::Uuid::new_v4().to_string(),
        )
        .unwrap();
}

fn receipt(
    actor: GateActor,
    subject_uid: &str,
    subject_sha256: &str,
    manifest: Option<crate::harness::prompt_catalog::PromptManifest>,
) -> GateReceipt {
    GateReceipt {
        receipt_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
        subject_uid: subject_uid.into(),
        subject_sha256: subject_sha256.into(),
        actor,
        decision: GateDecision::Approved,
        recorded_at_unix_ms: 1,
        evidence_refs: vec!["synthetic/recovery-fixture".into()],
        prompt_sha256: manifest
            .as_ref()
            .map(crate::harness::prompt_catalog::PromptManifest::identity_sha256),
        prompt_manifest: manifest,
        reviewer_run_id: (actor == GateActor::IndependentReviewer)
            .then(|| "00000000-0000-4000-8000-000000000002".into()),
        author_run_id: (actor == GateActor::IndependentReviewer)
            .then(|| "00000000-0000-4000-8000-000000000001".into()),
        reviewer_session_id: (actor == GateActor::IndependentReviewer)
            .then(|| "00000000-0000-4000-8000-000000000004".into()),
        author_session_id: (actor == GateActor::IndependentReviewer)
            .then(|| "00000000-0000-4000-8000-000000000003".into()),
    }
}
