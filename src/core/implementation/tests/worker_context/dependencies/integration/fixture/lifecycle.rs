use crate::core::lifecycle::{
    GateActor, GateDecision, GateReceipt, QaExecutionStateV1, QaExecutionStatusV1, TaskPhase,
    TaskRecord,
};

pub(super) fn ready_record(
    uid: &str,
    feature_uid: &str,
    planning_uid: &str,
    parent_task_uid: Option<&str>,
) -> TaskRecord {
    TaskRecord {
        schema_version: 1,
        task_uid: uid.into(),
        feature_uid: feature_uid.into(),
        planning_item_uid: Some(planning_uid.into()),
        task_spec_sha256: None,
        parent_task_uid: parent_task_uid.map(str::to_owned),
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Ready,
        revision: 0,
        approved_plan_sha256: "e".repeat(64),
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
    }
}

pub(super) fn done_dependency_record(
    uid: &str,
    feature_uid: &str,
    parent_uid: &str,
    reviewed_head: &str,
) -> TaskRecord {
    let implementation_sha = "f".repeat(64);
    let approved_plan_sha = "e".repeat(64);
    let mut task = ready_record(uid, feature_uid, uid, Some(parent_uid));
    task.phase = TaskPhase::Done;
    task.implementation_sha256 = Some(implementation_sha.clone());
    task.reviewed_code_head_sha = Some(reviewed_head.into());
    let review_subject = "b".repeat(64);
    task.reviewed_code_subject_sha256 = Some(review_subject.clone());
    let review = review_receipt(feature_uid, uid, &implementation_sha);
    let request = crate::runtime_qa::QaRunRequestV1 {
        workflow_subject: None,
        schema_version: 1,
        mode: Default::default(),
        runtime_image_digest: Some(format!("sha256:{}", "a".repeat(64))),
        runtime_image_profile: None,
        qa_run_id: uuid::Uuid::new_v4().to_string(),
        parent_task_uid: uid.into(),
        target_id: Some("fixture-target".into()),
        planning_item_uid: Some(uid.into()),
        feature_uid: feature_uid.into(),
        code_head_sha: reviewed_head.into(),
        build_artifact_sha256: "c".repeat(64),
        complete_diff_hash: implementation_sha.clone(),
        review_subject_sha256: review_subject,
        approved_spec_hash: approved_plan_sha,
        requirement_ids: vec!["REQ-001".into()],
        acceptance_criteria: vec!["Reviewed dependency behavior is correct".into()],
        relevant_platforms: vec![crate::runtime_qa::QaPlatform::Web],
        startup_recipe_ref: "fixture:recipe/v1".into(),
        startup_recipe_sha256: "1".repeat(64),
        execution_session_id: uuid::Uuid::new_v4().to_string(),
        driver_profile_version: "fixture-driver/v1".into(),
        test_data_fixture_ref: None,
        dependency_cache_refs: Vec::new(),
        bounded_limits: crate::runtime_qa::QaBoundedLimitsV1 {
            max_scenarios: 1,
            max_actions_per_scenario: 1,
            max_total_actions: 1,
            timeout_seconds: 30,
            max_evidence_bytes: 1024,
            max_screenshots: 1,
        },
        author_run_id: review.author_run_id.clone().unwrap(),
        author_session_id: review.author_session_id.clone().unwrap(),
    };
    task.code_review = Some(review.clone());
    task.review_history = vec![review];
    task.approved_requirement_ids = vec!["REQ-001".into()];
    task.qa_execution = Some(QaExecutionStateV1 {
        schema_version: 1,
        status: QaExecutionStatusV1::Completed,
        request: Some(request),
        request_task_revision: None,
        dispatch_task_revision: None,
        scenario_feedback: None,
        scenario_observations: None,
        blocked_reason: None,
        result_sha256: Some("2".repeat(64)),
        evidence_manifest_sha256: Some("3".repeat(64)),
        reviewer_execution_id: Some(uuid::Uuid::new_v4().to_string()),
        reviewer_session_id: Some(uuid::Uuid::new_v4().to_string()),
        applicability: None,
    });
    task.runtime_qa = Some(policy_receipt(
        uid,
        &implementation_sha,
        GateDecision::Approved,
        "fixture:accepted-gate-contract/v1",
    ));
    task.spec_reconciliation = Some(policy_receipt(
        uid,
        &implementation_sha,
        GateDecision::Approved,
        "fixture/spec-reconciled",
    ));
    task
}

fn review_receipt(feature_uid: &str, uid: &str, subject_sha: &str) -> GateReceipt {
    use crate::harness::prompt_catalog::{PromptRole, RoleInputV1, RolePayloadV1, render};

    let author_run_id = uuid::Uuid::new_v4().to_string();
    let reviewer_run_id = uuid::Uuid::new_v4().to_string();
    let author_session_id = uuid::Uuid::new_v4().to_string();
    let reviewer_session_id = uuid::Uuid::new_v4().to_string();
    let role = PromptRole::CodeReviewerV3;
    let manifest = render(&RoleInputV1 {
        role,
        workspace_uid: uuid::Uuid::new_v4().to_string(),
        feature_uid: feature_uid.into(),
        task_uid: Some(uid.into()),
        original_goal: "Review the approved fixture implementation".into(),
        approved_spec_ref: None,
        approved_spec_hash: None,
        decision_refs: Vec::new(),
        evidence_manifest: Vec::new(),
        execution_policy_ref: "review/fixture/v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::Review {
            subject_revision: "fixture-revision".into(),
            subject_hash: subject_sha.into(),
            author_run_id: author_run_id.clone(),
            reviewer_run_id: reviewer_run_id.clone(),
            author_session_id: Some(author_session_id.clone()),
            reviewer_session_id: Some(reviewer_session_id.clone()),
            requirements_matrix: Vec::new(),
            explicit_exclusions: Vec::new(),
        },
    })
    .unwrap()
    .manifest;
    GateReceipt {
        receipt_uid: uuid::Uuid::new_v4().to_string(),
        subject_uid: uid.into(),
        subject_sha256: subject_sha.into(),
        actor: GateActor::IndependentReviewer,
        decision: GateDecision::Approved,
        recorded_at_unix_ms: 1,
        evidence_refs: vec!["fixture/code-review".into()],
        prompt_sha256: Some(manifest.identity_sha256()),
        prompt_manifest: Some(manifest),
        reviewer_run_id: Some(reviewer_run_id),
        author_run_id: Some(author_run_id),
        reviewer_session_id: Some(reviewer_session_id),
        author_session_id: Some(author_session_id),
    }
}

fn policy_receipt(
    uid: &str,
    subject_sha: &str,
    decision: GateDecision,
    evidence: &str,
) -> GateReceipt {
    GateReceipt {
        receipt_uid: uuid::Uuid::new_v4().to_string(),
        subject_uid: uid.into(),
        subject_sha256: subject_sha.into(),
        actor: GateActor::ApplicationPolicy,
        decision,
        recorded_at_unix_ms: 1,
        evidence_refs: vec![evidence.into()],
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: None,
        author_run_id: None,
        reviewer_session_id: None,
        author_session_id: None,
    }
}
