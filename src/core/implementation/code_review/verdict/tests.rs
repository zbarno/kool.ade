use super::*;

const DECISION: &str = "00000000-0000-4000-8000-000000000021";
const CHECKLIST: &str = "validated-repair-checklist-v1";
const APP_REPORT: &str = "application-verification-results-v1";

fn marker(number: u8) -> String {
    format!("direction_item={DECISION}/{number}")
}

fn response(requirements: &[String], citations: &[&str]) -> String {
    serde_json::json!({
        "subject_hash": "a".repeat(64),
        "examined_files": ["src/lib.rs"],
        "tested_evidence_ids": ["verified-test-report-0"],
        "unexamined_areas": [],
        "pass": true,
        "outcome": "pass",
        "coverage": requirements.iter().map(|requirement| {
            let mut row = serde_json::json!({
                "requirement": requirement,
                "status": "pass",
                "evidence": citations,
            });
            if requirement.starts_with("direction_item=") {
                row["checklist_observation"] = serde_json::json!({
                    "file": "src/lib.rs",
                    "observation": format!("Observed distinct behavior for {requirement} in the reviewed path."),
                    "command": "cargo test --test reviewed",
                });
            }
            row
        }).collect::<Vec<_>>(),
        "findings": [],
        "untested": [],
    })
    .to_string()
}

fn untested_response(requirements: &[String]) -> String {
    serde_json::json!({
        "subject_hash": "a".repeat(64),
        "examined_files": ["src/lib.rs"],
        "tested_evidence_ids": [],
        "unexamined_areas": ["The application test receipt was unavailable."],
        "pass": false,
        "outcome": "review_unable",
        "coverage": requirements.iter().map(|requirement| serde_json::json!({
            "requirement": requirement,
            "status": "untested",
            "evidence": [CHECKLIST],
        })).collect::<Vec<_>>(),
        "findings": [],
        "untested": requirements,
    })
    .to_string()
}

fn checked(
    response: &str,
    requirements: &[String],
    checklist_ids: Option<&[String]>,
) -> anyhow::Result<crate::harness::prompt_catalog::ReviewVerdictV1> {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let report = r#"{"successful_commands":["cargo test --test reviewed"]}"#;
    let evidence_ids = [
        CHECKLIST.to_owned(),
        "diff-0".to_owned(),
        "verified-test-report-0".to_owned(),
        APP_REPORT.to_owned(),
    ]
    .into_iter()
    .collect();
    check(
        response,
        &"a".repeat(64),
        &evidence_ids,
        requirements,
        &["src/lib.rs".to_owned()],
        ChecklistValidationContext {
            checklist_requirement_ids: checklist_ids,
            has_application_verification: true,
            paths: &["src/lib.rs".to_owned()],
            diff_text: diff,
            report_summary: report,
            application_commands: &["cargo test --test reviewed".to_owned()],
            checklist_bindings: &[],
        },
    )
}

#[test]
fn each_validated_marker_must_pass_with_checklist_diff_and_application_report_citations() {
    let markers = vec![marker(1), marker(2)];
    let mut requirements = vec!["ordinary ticket criterion".to_owned()];
    requirements.extend(markers.clone());
    let citations = [CHECKLIST, "diff-0", "verified-test-report-0", APP_REPORT];
    let valid = response(&requirements, &citations);
    assert!(checked(&valid, &requirements, Some(&markers)).is_ok());
}

#[test]
fn checklist_pass_is_bound_to_the_exact_successful_command_and_diff_file() {
    let markers = vec![marker(1), marker(2)];
    let requirements = markers.clone();
    let citations = [CHECKLIST, "diff-0", "verified-test-report-0", APP_REPORT];
    let valid = response(&requirements, &citations);
    assert!(checked(&valid, &requirements, Some(&markers)).is_ok());

    let mut invented_command = serde_json::from_str::<serde_json::Value>(&valid).unwrap();
    invented_command["coverage"][0]["checklist_observation"]["command"] =
        serde_json::json!("cargo test --test invented");
    assert!(checked(&invented_command.to_string(), &requirements, Some(&markers)).is_err());

    let mut invented_path = serde_json::from_str::<serde_json::Value>(&valid).unwrap();
    invented_path["coverage"][0]["checklist_observation"]["file"] =
        serde_json::json!("src/fake.rs");
    assert!(checked(&invented_path.to_string(), &requirements, Some(&markers)).is_err());
}

#[test]
fn new_rust_test_checklist_rows_require_their_exact_bound_report_mapping() {
    let requirements = vec![marker(1)];
    let citations = [CHECKLIST, "diff-0", "verified-test-report-0", APP_REPORT];
    let mut value =
        serde_json::from_str::<serde_json::Value>(&response(&requirements, &citations)).unwrap();
    value["coverage"][0]["checklist_observation"]["observation"] = serde_json::json!(format!(
        "Observed {} using test review_one.",
        requirements[0]
    ));
    value["coverage"][0]["evidence"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!("checklist-test-bindings-v1"));
    let verdict = serde_json::from_value(value).unwrap();
    let mut evidence_ids = [
        CHECKLIST.to_owned(),
        "diff-0".to_owned(),
        "verified-test-report-0".to_owned(),
        APP_REPORT.to_owned(),
        "checklist-test-bindings-v1".to_owned(),
    ]
    .into_iter()
    .collect::<std::collections::HashSet<_>>();
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let report = r#"{"successful_commands":["cargo test --test reviewed","cargo fmt --all --check"],"changed_path":"src/lib.rs","new_test":"review_one","command":"cargo test --test reviewed"}"#;
    let binding = super::super::review::checklist_binding::NewTestBinding {
        requirement: requirements[0].clone(),
        changed_path: "src/lib.rs".into(),
        new_test: "review_one".into(),
        command: "cargo test --test reviewed".into(),
    };
    let paths = vec!["src/lib.rs".to_owned()];
    let commands = vec![
        "cargo test --test reviewed".to_owned(),
        "cargo fmt --all --check".to_owned(),
    ];
    let context = || ChecklistValidationContext {
        checklist_requirement_ids: Some(&requirements),
        has_application_verification: true,
        paths: &paths,
        diff_text: diff,
        report_summary: report,
        application_commands: &commands,
        checklist_bindings: std::slice::from_ref(&binding),
    };
    assert!(validate_checklist_coverage(&verdict, &evidence_ids, context()).is_ok());
    let mut wrong_command = verdict.clone();
    wrong_command.coverage[0]
        .checklist_observation
        .as_mut()
        .unwrap()
        .command = "cargo fmt --all --check".into();
    assert!(validate_checklist_coverage(&wrong_command, &evidence_ids, context()).is_err());
    evidence_ids.remove("checklist-test-bindings-v1");
    assert!(validate_checklist_coverage(&verdict, &evidence_ids, context()).is_err());
}

#[path = "tests/coverage.rs"]
mod coverage;
