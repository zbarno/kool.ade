use super::super::SourceFile;
use super::{args, check};
use serde_json::json;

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
    assert!(
        inconsistent
            .unwrap_err()
            .contains("publication evidence refers to different work")
    );

    let duplicate_qa = check(SourceFile::Implementation, |g| {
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
            ("second_qa", "spec_reconciliation"),
        ] {
            g["edges"].as_array_mut().unwrap().push(json!({"edge_id":format!("{from}.{to}"),"edge_type":"dependency","from":from,"to":to}));
        }
        args(g, "spec_reconciliation")["inputs"]["qa_evidence"]["node"] = json!("second_qa");
        args(g, "prepare_and_publish_pr")["inputs"]["qa"]["node"] = json!("second_qa");
    });
    assert!(
        duplicate_qa
            .unwrap_err()
            .contains("supports one qa.execute_required activity")
    );
}

#[test]
fn implementation_contract_rejects_ambiguous_dispatch_roles() {
    let duplicate_group = check(SourceFile::Implementation, |g| {
        let mut alternate = g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_id"] == "implement_children")
            .unwrap()
            .clone();
        alternate["node_id"] = json!("second_group");
        g["nodes"].as_array_mut().unwrap().push(alternate);
        for (from, to) in [
            ("decompose", "second_group"),
            ("second_group", "validate_and_repair"),
        ] {
            g["edges"].as_array_mut().unwrap().push(json!({"edge_id":format!("{from}.{to}"),"edge_type":"dependency","from":from,"to":to}));
        }
    });
    assert!(
        duplicate_group
            .unwrap_err()
            .contains("supports one TaskGroup")
    );

    for (id, label) in [
        ("validate_and_repair", "one RepairLoop"),
        ("independent_code_review", "one ReviewLoop"),
        ("implementation_phase_complete", "one Complete node"),
    ] {
        let duplicate = check(SourceFile::Implementation, |g| {
            let mut alternate = g["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["node_id"] == id)
                .unwrap()
                .clone();
            alternate["node_id"] = json!("second_role");
            g["nodes"].as_array_mut().unwrap().push(alternate);
            if id == "implementation_phase_complete" {
                g["edges"].as_array_mut().unwrap().push(json!({"edge_id":"prepare_and_publish_pr.second_role","edge_type":"dependency","from":"prepare_and_publish_pr","to":"second_role"}));
            } else {
                let producer = if id == "validate_and_repair" {
                    "implement_children"
                } else {
                    "validate_and_repair"
                };
                g["edges"].as_array_mut().unwrap().push(json!({"edge_id":format!("{producer}.second_role"),"edge_type":"dependency","from":producer,"to":"second_role"}));
                g["edges"].as_array_mut().unwrap().push(json!({"edge_id":"second_role.implementation_phase_complete","edge_type":"dependency","from":"second_role","to":"implementation_phase_complete"}));
            }
        });
        assert!(duplicate.unwrap_err().contains(label), "{id}");
    }
}

#[test]
fn implementation_contract_reports_duplicate_dispatch_capabilities() {
    type Edges = &'static [(&'static str, &'static str)];
    type DuplicateCase = (&'static str, &'static str, &'static str, Edges);
    let cases: &[DuplicateCase] = &[
        (
            "prepare_workspace",
            "second_workspace",
            "supports one workspace.prepare activity",
            &[("second_workspace", "decompose")],
        ),
        (
            "decompose",
            "second_decompose",
            "supports one implementation.decompose activity",
            &[
                ("prepare_workspace", "second_decompose"),
                ("second_decompose", "implement_children"),
            ],
        ),
        (
            "spec_reconciliation",
            "second_reconciliation",
            "supports one specification.reconcile activity",
            &[
                ("runtime_qa", "second_reconciliation"),
                ("second_reconciliation", "prepare_and_publish_pr"),
            ],
        ),
        (
            "prepare_and_publish_pr",
            "second_publication",
            "supports one github.publish_pr_if_authorized activity",
            &[
                ("spec_reconciliation", "second_publication"),
                ("second_publication", "implementation_phase_complete"),
            ],
        ),
    ];
    for (node_id, duplicate_id, diagnostic, edges) in cases {
        let rejected = check(SourceFile::Implementation, |g| {
            let mut duplicate = g["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["node_id"] == *node_id)
                .unwrap()
                .clone();
            duplicate["node_id"] = json!(*duplicate_id);
            g["nodes"].as_array_mut().unwrap().push(duplicate);
            for &(from, to) in *edges {
                g["edges"].as_array_mut().unwrap().push(json!({"edge_id":format!("{from}.{to}"),"edge_type":"dependency","from":from,"to":to}));
            }
        });
        assert!(
            rejected.unwrap_err().contains(*diagnostic),
            "expected diagnostic: {diagnostic}"
        );
    }
}

#[test]
fn implementation_contract_accepts_supported_graph_variants() {
    check(SourceFile::Implementation, |g| {
        args(g, "implement_children")["max_parallel"] = json!(1);
        g["nodes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|node| node["node_id"] == "implement_children")
            .unwrap()["node_id"] = json!("children");
        args(g, "validate_and_repair")["subject"]["node"] = json!("children");
        for edge in g["edges"].as_array_mut().unwrap() {
            if edge["from"] == "implement_children" {
                edge["from"] = json!("children");
            }
            if edge["to"] == "implement_children" {
                edge["to"] = json!("children");
            }
            let from = edge["from"].as_str().unwrap().to_owned();
            let to = edge["to"].as_str().unwrap().to_owned();
            edge["edge_id"] = json!(format!("{from}.{to}"));
        }
    })
    .unwrap();

    check(SourceFile::Implementation, |g| {
        args(g, "implement_children")["max_parallel"] = json!(2);
        let mut observer = g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_id"] == "runtime_qa")
            .unwrap()
            .clone();
        observer["node_id"] = json!("hosted_checks");
        observer["display_name"] = json!("hosted checks");
        observer["arguments"] = json!({"capability":"github.observe_checks","inputs":{"pr":{"node":"prepare_and_publish_pr","output":"pull_request_ref"}}});
        g["nodes"].as_array_mut().unwrap().push(observer);
        g["edges"].as_array_mut().unwrap().push(json!({"edge_id":"prepare_and_publish_pr.hosted_checks","edge_type":"dependency","from":"prepare_and_publish_pr","to":"hosted_checks"}));
        g["edges"].as_array_mut().unwrap().push(json!({"edge_id":"hosted_checks.implementation_phase_complete","edge_type":"dependency","from":"hosted_checks","to":"implementation_phase_complete"}));
        args(g, "implementation_phase_complete")["outputs"]["hosted_checks_ref"] = json!({"node":"hosted_checks","output":"hosted_checks_ref"});
    })
    .unwrap();

    check(SourceFile::Implementation, |g| {
        let mut observer = g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_id"] == "runtime_qa")
            .unwrap()
            .clone();
        observer["node_id"] = json!("hosted_checks");
        observer["display_name"] = json!("hosted checks");
        observer["arguments"] = json!({"capability":"github.observe_checks","inputs":{"pr":{"node":"prepare_and_publish_pr","output":"pull_request_ref"}}});
        g["nodes"].as_array_mut().unwrap().push(observer);
        let edges = g["edges"].as_array_mut().unwrap();
        edges.retain(|edge| {
            !(edge["from"] == "prepare_and_publish_pr"
                && edge["to"] == "implementation_phase_complete")
        });
        edges.push(json!({"edge_id":"prepare_and_publish_pr.hosted_checks","edge_type":"dependency","from":"prepare_and_publish_pr","to":"hosted_checks"}));
        edges.push(json!({"edge_id":"hosted_checks.implementation_phase_complete","edge_type":"dependency","from":"hosted_checks","to":"implementation_phase_complete"}));
    })
    .unwrap();
}

#[test]
fn implementation_contract_rejects_multiple_hosted_check_observers() {
    let duplicate = check(SourceFile::Implementation, |g| {
        let mut observer = g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_id"] == "runtime_qa")
            .unwrap()
            .clone();
        observer["node_id"] = json!("hosted_checks");
        observer["arguments"] = json!({"capability":"github.observe_checks","inputs":{"pr":{"node":"prepare_and_publish_pr","output":"pull_request_ref"}}});
        g["nodes"].as_array_mut().unwrap().push(observer.clone());
        observer["node_id"] = json!("second_hosted_checks");
        g["nodes"].as_array_mut().unwrap().push(observer);
        for id in ["hosted_checks", "second_hosted_checks"] {
            for (from, to) in [
                ("prepare_and_publish_pr", id),
                (id, "implementation_phase_complete"),
            ] {
                g["edges"].as_array_mut().unwrap().push(json!({"edge_id":format!("{from}.{to}"),"edge_type":"dependency","from":from,"to":to}));
            }
        }
        args(g, "implementation_phase_complete")["outputs"]["hosted_checks_ref"] =
            json!({"node":"hosted_checks","output":"hosted_checks_ref"});
    });
    assert!(
        duplicate
            .unwrap_err()
            .contains("supports at most one github.observe_checks activity")
    );
}
