use super::*;

#[test]
fn unknown_decision_subset_and_duplicate_markers_cannot_pass() {
    let markers = vec![marker(1), marker(2)];
    let requirements = vec![
        "ordinary ticket criterion".into(),
        markers[0].clone(),
        markers[1].clone(),
    ];
    let citations = [CHECKLIST, "diff-0", "verified-test-report-0", APP_REPORT];

    let wrong_decision = vec![
        "ordinary ticket criterion".into(),
        "direction_item=00000000-0000-4000-8000-000000000099/1".into(),
        markers[1].clone(),
    ];
    assert!(
        checked(
            &response(&wrong_decision, &citations),
            &requirements,
            Some(&markers)
        )
        .is_err()
    );

    let mut subset =
        serde_json::from_str::<serde_json::Value>(&response(&requirements, &citations)).unwrap();
    subset["coverage"].as_array_mut().unwrap().pop();
    assert!(checked(&subset.to_string(), &requirements, Some(&markers)).is_err());

    let mut duplicate =
        serde_json::from_str::<serde_json::Value>(&response(&requirements, &citations)).unwrap();
    let repeated = duplicate["coverage"][2].clone();
    duplicate["coverage"].as_array_mut().unwrap().push(repeated);
    assert!(checked(&duplicate.to_string(), &requirements, Some(&markers)).is_err());
}

#[test]
fn checklist_approval_without_a_diff_citation_is_rejected() {
    let markers = vec![marker(1), marker(2)];
    let mut requirements = vec!["ordinary ticket criterion".into()];
    requirements.extend(markers.clone());
    let citations = [CHECKLIST, "verified-test-report-0", APP_REPORT];
    assert!(
        checked(
            &response(&requirements, &citations),
            &requirements,
            Some(&markers)
        )
        .is_err()
    );
}

#[test]
fn every_checklist_row_must_cite_current_application_evidence_individually() {
    let markers = vec![marker(1), marker(2)];
    let mut requirements = vec!["ordinary ticket criterion".into()];
    requirements.extend(markers.clone());
    let citations = [CHECKLIST, "diff-0", "verified-test-report-0", APP_REPORT];
    let mut output =
        serde_json::from_str::<serde_json::Value>(&response(&requirements, &citations)).unwrap();
    output["coverage"][2]["evidence"] =
        serde_json::json!([CHECKLIST, "diff-0", "verified-test-report-0",]);
    assert!(checked(&output.to_string(), &requirements, Some(&markers)).is_err());
}

#[test]
fn checklist_approval_requires_structured_application_verification() {
    let markers = vec![marker(1), marker(2)];
    let mut requirements = vec!["ordinary ticket criterion".into()];
    requirements.extend(markers.clone());
    let citations = [CHECKLIST, "diff-0", "verified-test-report-0", APP_REPORT];
    let evidence_ids = [
        CHECKLIST.to_owned(),
        "diff-0".to_owned(),
        "verified-test-report-0".to_owned(),
        APP_REPORT.to_owned(),
    ]
    .into_iter()
    .collect();
    assert!(
        check(
            &response(&requirements, &citations),
            &"a".repeat(64),
            &evidence_ids,
            &requirements,
            &["src/lib.rs".to_owned()],
            ChecklistValidationContext {
                checklist_requirement_ids: Some(&markers),
                has_application_verification: false,
                paths: &["src/lib.rs".to_owned()],
                diff_text: "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n",
                report_summary: "report",
                application_commands: &["cargo test --test reviewed".to_owned()],
                checklist_bindings: &[],
            },
        )
        .is_err()
    );
}

#[test]
fn old_positive_for_ordinary_matrix_does_not_cover_a_new_checklist_matrix() {
    let ordinary = vec!["ordinary ticket criterion".to_owned()];
    let markers = vec![marker(1), marker(2)];
    let citations = ["verified-test-report-0"];
    let old_positive = response(&ordinary, &citations);
    assert!(checked(&old_positive, &ordinary, None).is_ok());

    let mut current = ordinary.clone();
    current.extend(markers.clone());
    assert_ne!(ordinary, current);
    assert!(checked(&old_positive, &current, Some(&markers)).is_err());
    let old_verdict = serde_json::from_str(&old_positive).unwrap();
    let cached_evidence = [
        CHECKLIST.to_owned(),
        "diff-0".to_owned(),
        "verified-test-report-0".to_owned(),
        APP_REPORT.to_owned(),
    ]
    .into_iter()
    .collect();
    assert!(
        validate_checklist_coverage(
            &old_verdict,
            &cached_evidence,
            ChecklistValidationContext {
                checklist_requirement_ids: Some(&markers),
                has_application_verification: true,
                paths: &["src/lib.rs".to_owned()],
                diff_text: "",
                report_summary: "",
                application_commands: &[],
                checklist_bindings: &[],
            },
        )
        .is_err()
    );
}

#[test]
fn passing_checklist_rows_require_distinct_concrete_observations() {
    let markers = vec![marker(1), marker(2)];
    let mut requirements = vec!["ordinary ticket criterion".to_owned()];
    requirements.extend(markers.clone());
    let citations = [CHECKLIST, "diff-0", "verified-test-report-0", APP_REPORT];
    let valid = response(&requirements, &citations);
    assert!(checked(&valid, &requirements, Some(&markers)).is_ok());

    let mut missing = serde_json::from_str::<serde_json::Value>(&valid).unwrap();
    missing["coverage"][1]
        .as_object_mut()
        .unwrap()
        .remove("checklist_observation");
    assert!(checked(&missing.to_string(), &requirements, Some(&markers)).is_err());

    let mut copied = serde_json::from_str::<serde_json::Value>(&valid).unwrap();
    copied["coverage"][2]["checklist_observation"]["observation"] =
        copied["coverage"][1]["checklist_observation"]["observation"].clone();
    assert!(checked(&copied.to_string(), &requirements, Some(&markers)).is_err());
}

#[test]
fn negative_checklist_verdict_still_accounts_for_each_marker_as_untested() {
    let markers = vec![marker(1), marker(2)];
    let requirements = markers.clone();
    assert!(
        checked(
            &untested_response(&requirements),
            &requirements,
            Some(&markers),
        )
        .is_ok()
    );

    let mut omitted =
        serde_json::from_str::<serde_json::Value>(&untested_response(&requirements)).unwrap();
    omitted["coverage"].as_array_mut().unwrap().pop();
    assert!(checked(&omitted.to_string(), &requirements, Some(&markers)).is_err());
}

#[test]
fn mixed_checklist_verdict_requires_observation_only_for_the_passing_item() {
    let markers = vec![marker(1), marker(2)];
    let mut requirements = vec!["ordinary ticket criterion".to_owned()];
    requirements.extend(markers.clone());
    let citations = [CHECKLIST, "diff-0", "verified-test-report-0", APP_REPORT];
    let mut mixed =
        serde_json::from_str::<serde_json::Value>(&response(&requirements, &citations)).unwrap();
    mixed["pass"] = serde_json::json!(false);
    mixed["outcome"] = serde_json::json!("blocking_findings");
    mixed["coverage"][2]["status"] = serde_json::json!("fail");
    mixed["coverage"][2]
        .as_object_mut()
        .unwrap()
        .remove("checklist_observation");
    mixed["findings"] = serde_json::json!([{
        "id": "F-1",
        "requirement": markers[1],
        "severity": "high",
        "category": "correctness",
        "scope": "blocking",
        "location": "src/lib.rs:12",
        "location_detail": {"file": "src/lib.rs", "line_start": 12, "line_end": 12},
        "evidence": citations,
        "repro": "The item behavior fails under the verified case.",
        "proposed_correction": "Correct the behavior for this item.",
        "rationale": "The observed behavior contradicts the checklist item.",
        "affected_requirement_ids": [markers[1]],
        "suggested_action": "repair"
    }]);
    let mixed_text = mixed.to_string();
    assert!(checked(&mixed_text, &requirements, Some(&markers)).is_ok());
}
