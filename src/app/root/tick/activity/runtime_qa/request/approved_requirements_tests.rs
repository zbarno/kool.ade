use super::*;

fn snapshot() -> PlanSnapshotV1 {
    PlanSnapshotV1 {
        schema_version: 1,
        uid: "snapshot".into(),
        feature_uid: "feature-1".into(),
        feature_id: "FEATURE-TEST".into(),
        capability_id: None,
        review_evidence: None,
        original_goal_ref: "goal".into(),
        original_goal: "goal".into(),
        intent: "intent".into(),
        outcome: "outcome".into(),
        current_state: "current".into(),
        target_behavior: "target".into(),
        scope: vec![],
        non_goals: vec![],
        requirements: vec![
            crate::core::lifecycle::PlanRequirementV1 {
                stable_id: "REQ-001".into(),
                text: "Saved records remain available".into(),
                rationale: "needed".into(),
                acceptance_criteria_ids: vec!["AC-001".into()],
            },
            crate::core::lifecycle::PlanRequirementV1 {
                stable_id: "REQ-002".into(),
                text: "Invalid records are rejected".into(),
                rationale: "needed".into(),
                acceptance_criteria_ids: vec!["AC-002".into()],
            },
            crate::core::lifecycle::PlanRequirementV1 {
                stable_id: "REQ-003".into(),
                text: "Unreferenced secret".into(),
                rationale: "never include".into(),
                acceptance_criteria_ids: vec!["AC-003".into()],
            },
        ],
        acceptance_criteria: vec![
            "AC-001: A saved record is shown".into(),
            "AC-002: An invalid record shows an error".into(),
            "AC-003: Secret unrelated content".into(),
        ],
        architecture: "architecture excluded".into(),
        dependencies: vec![],
        risks: vec![],
        security_constraints: vec![],
        test_strategy: "strategy excluded".into(),
        deployment_notes: "deployment excluded".into(),
        open_questions: vec![],
        deferred_assumptions: vec![],
        decisions: "decisions excluded".into(),
        spec_revision: "1".into(),
        approval_contract_sha256: "b".repeat(64),
        content_hash: "a".repeat(64),
        author_run_id: None,
        author_session_id: None,
    }
}

#[test]
fn resolves_only_explicit_requirements_and_their_linked_criteria() {
    let criteria = vec!["Meet REQ-001 and REQ-002".into()];
    let result = evidence(
        &snapshot(),
        &criteria,
        &"a".repeat(64),
        "feature-1",
        "feature-1",
    )
    .unwrap()
    .unwrap();
    assert!(result.contains("REQ-001: Saved records remain available"));
    assert!(result.contains("AC-001: A saved record is shown"));
    assert!(result.contains("REQ-002: Invalid records are rejected"));
    assert!(!result.contains("REQ-003"));
    assert!(!result.contains("AC-003"));
    assert!(!result.contains("architecture excluded"));
}

#[test]
fn no_references_add_no_evidence_and_stale_or_wrong_identity_fails_closed() {
    assert!(
        evidence(
            &snapshot(),
            &["Check the page".into()],
            "old",
            "other",
            "feature-1"
        )
        .unwrap()
        .is_none()
    );
    assert!(
        evidence(
            &snapshot(),
            &["Meet REQ-001".into()],
            &"b".repeat(64),
            "feature-1",
            "feature-1"
        )
        .is_err()
    );
    assert!(
        evidence(
            &snapshot(),
            &["Meet REQ-001".into()],
            &"a".repeat(64),
            "feature-2",
            "feature-1"
        )
        .is_err()
    );
}

#[test]
fn missing_ambiguous_malformed_and_excessive_references_fail_closed() {
    assert!(
        evidence(
            &snapshot(),
            &["Meet REQ-999".into()],
            &"a".repeat(64),
            "feature-1",
            "feature-1"
        )
        .is_err()
    );
    let mut ambiguous = snapshot();
    let duplicate = ambiguous.requirements[0].clone();
    ambiguous.requirements.push(duplicate);
    assert!(
        evidence(
            &ambiguous,
            &["Meet REQ-001".into()],
            &"a".repeat(64),
            "feature-1",
            "feature-1"
        )
        .is_err()
    );
    let mut missing_ac = snapshot();
    missing_ac.requirements[0].acceptance_criteria_ids = vec!["AC-404".into()];
    assert!(
        evidence(
            &missing_ac,
            &["Meet REQ-001".into()],
            &"a".repeat(64),
            "feature-1",
            "feature-1"
        )
        .is_err()
    );
    let mut oversized = snapshot();
    oversized.requirements[0].text = "x".repeat(MAX_EVIDENCE_BYTES);
    assert!(
        evidence(
            &oversized,
            &["Meet REQ-001".into()],
            &"a".repeat(64),
            "feature-1",
            "feature-1"
        )
        .is_err()
    );
    assert!(has_references(&["Meet REQ-".into()]).is_err());
    let too_many = (1..=17)
        .map(|id| format!("REQ-{id:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(has_references(&[too_many]).is_err());
}
