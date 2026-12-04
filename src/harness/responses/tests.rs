use super::*;

#[test]
fn planning_turn_ignores_null_task_generation_field_but_rejects_payload() {
    let response = decode_turn(
        r#"{"schema_version":2,"assistant_message":"Done.","task_stories":null}"#,
        TurnPurpose::Interview,
    )
    .unwrap();
    assert_eq!(response.assistant(), "Done.");

    let error = decode_turn(
        r#"{"schema_version":2,"assistant_message":"Done.","task_stories":[]}"#,
        TurnPurpose::Interview,
    )
    .unwrap_err();
    assert!(error.contains("unknown field"));
}

#[test]
fn planning_ignores_only_product_unchanged_status_sentinel() {
    let response = decode_turn(
        r#"{"schema_version":2,"document_updates":[{"document_id":"product:capabilities","content":"unchanged","status":"unchanged-placeholder"}]}"#,
        TurnPurpose::Interview,
    )
    .unwrap();
    assert!(response.document_updates.unwrap()[0].status.is_none());

    let typed_product_status = decode_turn(
        r#"{"schema_version":2,"document_updates":[{"document_id":"product:capabilities","content":"x","status":"draft"}]}"#,
        TurnPurpose::Interview,
    )
    .unwrap();
    assert_eq!(
        typed_product_status.document_updates.unwrap()[0].status,
        Some(crate::domain::ChangeStatus::Draft)
    );

    let invalid_product_status = decode_turn(
        r#"{"schema_version":2,"document_updates":[{"document_id":"product:capabilities","content":"x","status":"not-a-status"}]}"#,
        TurnPurpose::Interview,
    );
    assert!(invalid_product_status.is_err());

    let invalid_feature = decode_turn(
        r#"{"schema_version":2,"document_updates":[{"document_id":"feature:F1","content":"x","status":"unchanged-placeholder"}]}"#,
        TurnPurpose::Interview,
    );
    assert!(invalid_feature.is_err());
}

#[test]
fn task_generation_rejects_planning_mutations_before_normalization() {
    let error = decode_turn(
        r#"{"schema_version":1,"assistant_message":"Done.","task_stories":[],"document_updates":[]}"#,
        TurnPurpose::GenerateTasks,
    )
    .unwrap_err();
    assert!(error.contains("unknown field"));
}

#[test]
fn task_generation_normalizes_only_its_validated_story_payload() {
    let response = decode_turn(
        r#"{"schema_version":1,"assistant_message":"Stories are ready.","task_stories":[]}"#,
        TurnPurpose::GenerateTasks,
    )
    .unwrap();
    assert_eq!(response.schema_version, Some(2));
    assert_eq!(response.assistant(), "Stories are ready.");
    assert!(response.document_updates.is_none());
    assert!(response.task_stories.as_ref().is_some_and(Vec::is_empty));
}

#[test]
fn planning_legacy_version_is_normalized_at_the_decoder_boundary() {
    let response = decode_turn(
        r#"{"schema_version":1,"assistant_message":"Updated the old specification.","updated_specification":"legacy replacement text"}"#,
        TurnPurpose::Interview,
    )
    .unwrap();
    assert_eq!(response.schema_version, Some(2));
    assert!(response.updated_specification.is_some());
}

#[test]
fn planning_envelope_round_trips_two_plan_alternatives_and_advisory_recommendation() {
    let wire = r#"{
        "schema_version": 2,
        "assistant_message": "Compare the two approaches.",
        "plans": [
            {"id":"A","objective":"Ship safely","phases":[{"name":"shadow","subtasks":["Write marker"]},{"name":"cut over","subtasks":["Switch reads"]},{"name":"verify","subtasks":["Check results"]}],"files_touched":["src/a.rs"],"state_changes":["Add marker"],"failure_modes":["Stale marker"],"effort_band":"small","known_risks":["Extra read"],"reversibility":"Remove marker"},
            {"id":"B","objective":"Ship in one step","phases":[{"name":"replace","subtasks":["Swap path"]},{"name":"migrate","subtasks":["Move records"]},{"name":"verify","subtasks":["Check results"]}],"files_touched":["src/b.rs"],"state_changes":["Replace path"],"failure_modes":["Partial write"],"effort_band":"medium","known_risks":["Rollback"],"reversibility":"Restore backup"}
        ],
        "recommendation": {"plan_id":"A","rationale":"It has a safer transition.","evidence":["src/a.rs:12"]}
    }"#;
    let decoded = decode_turn(wire, TurnPurpose::ComparePlans).unwrap();
    let plans = decoded.plans.as_ref().unwrap();
    assert_eq!(plans.len(), 2);
    assert_eq!(
        plans[0]
            .phases
            .iter()
            .map(|phase| phase.name.as_str())
            .collect::<Vec<_>>(),
        ["shadow", "cut over", "verify"]
    );
    assert_eq!(plans[1].known_risks, ["Rollback"]);
    assert_eq!(decoded.recommendation.as_ref().unwrap().plan_id, "A");

    let encoded = serde_json::to_string(&decoded).unwrap();
    let round_trip = decode_turn(&encoded, TurnPurpose::ComparePlans).unwrap();
    assert_eq!(round_trip.plans, decoded.plans);
    assert_eq!(round_trip.recommendation, decoded.recommendation);
}

#[test]
fn comparison_decoder_names_cross_purpose_story_payload() {
    let error = decode_turn(
        r#"{"schema_version":2,"assistant_message":"Comparison only.","task_stories":[{}]}"#,
        TurnPurpose::ComparePlans,
    )
    .unwrap_err();
    assert!(error.contains("Compare Plans forbids cross-purpose field `task_stories`"));
}

#[test]
fn compare_plans_requires_schema_v2_and_turn_purpose_round_trips() {
    let legacy = decode_turn(
        r#"{"schema_version":1,"assistant_message":"Old response."}"#,
        TurnPurpose::ComparePlans,
    )
    .unwrap_err();
    assert!(legacy.contains("Compare plans schema_version 1"));

    let serialized = serde_json::to_string(&TurnPurpose::ComparePlans).unwrap();
    assert_eq!(serialized, "\"compare_plans\"");
    assert_eq!(
        serde_json::from_str::<TurnPurpose>(&serialized).unwrap(),
        TurnPurpose::ComparePlans
    );
}

#[test]
fn planning_v1_without_comparison_fields_remains_backward_compatible() {
    let decoded = decode_turn(
        r#"{"schema_version":1,"assistant_message":"Legacy planning response."}"#,
        TurnPurpose::Interview,
    )
    .unwrap();
    assert_eq!(decoded.plans, None);
    assert_eq!(decoded.recommendation, None);
}

#[test]
fn task_generation_rejects_comparison_only_fields() {
    for field in ["plans", "recommendation"] {
        let value = serde_json::json!({"schema_version": 1, field: null});
        assert!(
            serde_json::from_value::<TaskGenerationResponse>(value).is_err(),
            "accepted comparison-only field {field}"
        );
    }
}

#[test]
fn unsupported_operation_versions_are_rejected_before_core_normalization() {
    let planning = decode_turn(
        r#"{"schema_version":3,"assistant_message":"Done."}"#,
        TurnPurpose::Interview,
    )
    .unwrap_err();
    assert!(planning.contains("Planning schema_version 3"));

    let task_generation = decode_turn(
        r#"{"schema_version":2,"assistant_message":"Done.","task_stories":[]}"#,
        TurnPurpose::GenerateTasks,
    )
    .unwrap_err();
    assert!(task_generation.contains("Task generation schema_version 2"));

    let investigation =
        decode_investigation(r#"{"schema_version":1,"assistant_message":"Done."}"#).unwrap_err();
    assert!(investigation.contains("Investigation schema_version 1"));
}

#[test]
fn reconciliation_rejects_planning_workflow_and_task_fields() {
    for field in ["interview", "task_outline", "requested_action"] {
        let value = serde_json::json!({
            "schema_version": 2,
            "assistant_message": "Reconciled.",
            field: null
        });
        assert!(
            serde_json::from_value::<ReconciliationResponse>(value).is_err(),
            "accepted {field}"
        );
    }
}

#[test]
fn task_outline_schema_rejects_specification_updates() {
    let value = serde_json::json!({
        "schema_version": 1,
        "task_outline": [],
        "updated_specification": "# unrelated"
    });
    assert!(serde_json::from_value::<TaskOutlineResponse>(value).is_err());
}

#[test]
fn decision_brief_schema_rejects_unrelated_transcript_fields() {
    let error = decode_decision_brief(
        r#"{"problem":"A specific issue.","after":"Resume after repair.","requested_action":{"action":"publish"}}"#,
    )
    .unwrap_err();
    assert!(error.contains("unknown field"));
}

#[test]
fn plan_remediation_decodes_the_documented_fields_and_preserves_canonical_receipt_shape() {
    let feature = uuid::Uuid::new_v4().to_string();
    let snapshot = uuid::Uuid::new_v4().to_string();
    let receipt = uuid::Uuid::new_v4().to_string();
    let hash = "a".repeat(64);
    let mut response = serde_json::json!({
        "schema_version": 2,
        "plan_remediation": {
            "schema_version": 1,
            "feature_uid": feature,
            "snapshot_uid": snapshot,
            "snapshot_hash": hash,
            "review_receipt_uid": receipt,
            "dispositions": [{"finding_id":"F-001","action":{"action":"repair_plan","rationale":"Specify the input type."}}]
        }
    });
    let parsed = decode_turn(&response.to_string(), TurnPurpose::PlanRemediation)
        .unwrap()
        .plan_remediation
        .unwrap();
    parsed.validate_shape().unwrap();
    assert_eq!(parsed.feature_uid, feature);
    assert_eq!(parsed.snapshot_uid, snapshot);
    assert_eq!(parsed.snapshot_hash, hash);
    assert_eq!(parsed.review_receipt_uid, receipt);
    assert_eq!(parsed.dispositions[0].finding_id, "F-001");
    let canonical = serde_json::to_value(&parsed).unwrap();
    assert_eq!(canonical["reviewReceiptUid"], receipt);
    assert!(canonical.get("review_receipt_uid").is_none());
    let flat = serde_json::json!({"finding_id":"F-001","action":"repair_plan","rationale":"Specify the input type."});
    response["plan_remediation"]["dispositions"][0] = flat.clone();
    assert_eq!(
        decode_turn(&response.to_string(), TurnPurpose::PlanRemediation)
            .unwrap()
            .plan_remediation,
        Some(parsed)
    );
    for invalid in [
        serde_json::json!({"finding_id":"F-001","action":"repair_plan"}),
        serde_json::json!({"finding_id":"F-001","action":"approve","rationale":"Skip review."}),
        serde_json::json!({"finding_id":"F-001","action":"repair_plan","rationale":"Repair.","extra":true}),
        serde_json::json!({"finding_id":"F-001","findingId":"F-002","action":"repair_plan","rationale":"Repair."}),
    ] {
        response["plan_remediation"]["dispositions"][0] = invalid;
        assert!(decode_turn(&response.to_string(), TurnPurpose::PlanRemediation).is_err());
    }
    response["plan_remediation"]["dispositions"][0] = flat;
    response["plan_remediation"]["reviewReceiptUid"] = serde_json::json!(receipt);
    assert!(decode_turn(&response.to_string(), TurnPurpose::PlanRemediation).is_err());
}
