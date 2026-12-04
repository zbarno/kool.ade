use super::super::PlannedGraph;
use super::SourceFile;
use crate::core::executable_workflow::WorkflowSource;
use serde_json::{Value, json};

fn check(phase: SourceFile, change: impl FnOnce(&mut Value)) -> Result<(), String> {
    let (source, candidate) = match phase {
        SourceFile::Planning => (
            include_str!("../../../../../tests/fixtures/executable-workflow/feature-planning.py"),
            include_str!("../../../../../tests/fixtures/executable-workflow/feature-planning.json"),
        ),
        SourceFile::Implementation => (
            include_str!(
                "../../../../../tests/fixtures/executable-workflow/feature-implementation.py"
            ),
            include_str!(
                "../../../../../tests/fixtures/executable-workflow/feature-implementation.json"
            ),
        ),
    };
    let mut candidate: Value = serde_json::from_str(candidate).unwrap();
    change(&mut candidate);
    let graph = PlannedGraph::from_compiler(
        &serde_json::to_vec(&candidate).unwrap(),
        &WorkflowSource::new(phase, source),
    )?;
    graph.validate_phase_contract(phase)
}

fn args<'a>(candidate: &'a mut Value, id: &str) -> &'a mut Value {
    &mut candidate["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["node_id"] == id)
        .unwrap()["arguments"]
}

#[test]
fn planning_contract_checks_subject_provenance_scope_and_independence() {
    check(SourceFile::Planning, |_| {}).unwrap();
    for (id, field, value) in [
        (
            "approve_plan",
            "subject",
            json!({"node":"generate_plan","output":"artifact_ref"}),
        ),
        (
            "generate_spec",
            "inputs",
            json!({"request":{"workflow_input":"request"},"context":{"node":"generate_plan","output":"artifact_ref"}}),
        ),
        ("review_plan", "reviewer_role", json!("manager")),
        ("review_plan", "max_attempts", json!(0)),
        ("review_plan", "max_attempts", json!(4)),
        (
            "planning_complete",
            "outputs",
            json!({"approved_plan":{"node":"approve_plan","output":"approved_artifact_ref"},"approval_receipt":{"node":"approve_plan","output":"approved_artifact_ref"}}),
        ),
    ] {
        assert!(
            check(SourceFile::Planning, |g| args(g, id)[field] = value).is_err(),
            "{id} {field}"
        );
    }
}

#[test]
fn implementation_contract_requires_quality_gates_and_matching_evidence() {
    check(SourceFile::Implementation, |_| {}).unwrap();
    for (id, field, value) in [
        ("implement_children", "max_parallel", json!(0)),
        (
            "validate_and_repair",
            "validation_recipe",
            json!("skip_checks"),
        ),
        (
            "independent_code_review",
            "subject",
            json!({"node":"implement_children","output":"merged_work_ref"}),
        ),
        (
            "runtime_qa",
            "capability",
            json!("github.publish_pr_if_authorized"),
        ),
        (
            "spec_reconciliation",
            "inputs",
            json!({"plan":{"workflow_input":"approved_plan"},"qa_evidence":{"node":"independent_code_review","output":"evidence_ref"}}),
        ),
    ] {
        assert!(
            check(SourceFile::Implementation, |g| args(g, id)[field] = value).is_err(),
            "{id} {field}"
        );
    }
    let inconsistent = check(SourceFile::Implementation, |g| {
        let mut alternate = g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_id"] == "runtime_qa")
            .unwrap()
            .clone();
        alternate["node_id"] = json!("second_qa");
        g["nodes"].as_array_mut().unwrap().push(alternate);
        for (from, to) in [
            ("independent_code_review", "second_qa"),
            ("second_qa", "prepare_and_publish_pr"),
        ] {
            g["edges"].as_array_mut().unwrap().push(json!({"edge_id":format!("{from}.{to}"),"edge_type":"dependency","from":from,"to":to}));
        }
        args(g, "prepare_and_publish_pr")["inputs"]["qa"]["node"] = json!("second_qa");
    });
    assert!(inconsistent.unwrap_err().contains("different work"));
}
