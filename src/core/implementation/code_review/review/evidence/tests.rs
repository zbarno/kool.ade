use super::checklist::{checklist_requirement_ids, linked_checklist_items};
use super::*;

fn complete_report(commands: Vec<String>) -> String {
    serde_json::json!({
        "status": "complete", "blocker_disposition": "none", "summary": "complete",
        "acceptance_criteria": [{"criterion":"Meet REQ-003", "evidence":"implemented"}],
        "verification": commands, "remaining": []
    })
    .to_string()
}

#[test]
fn plain_ticket_acceptance_bullets_keep_their_exact_scoped_ids() {
    let ticket = "## Internal notes\n- [ ] Do not treat as acceptance\n## Acceptance criteria\n- Meet REQ-003 in full\n- Keep the task local";
    assert_eq!(
        requirements(ticket, "runtime-task-id"),
        ["Meet REQ-003 in full", "Keep the task local"]
    );
}

#[test]
fn validated_checklist_markers_extend_the_ticket_matrix_without_rewriting_it() {
    let ticket = "## Acceptance criteria\n- Keep the approved change scoped";
    let checklist = ValidatedRepairChecklist {
        text: "validated checklist fixture".into(),
        requires_new_rust_tests: false,
        requirement_ids: vec![
            "direction_item=00000000-0000-4000-8000-000000000021/1".into(),
            "direction_item=00000000-0000-4000-8000-000000000021/2".into(),
        ],
    };
    assert_eq!(
        requirements_with_checklist(ticket, "task", Some(&checklist)).unwrap(),
        [
            "Keep the approved change scoped",
            "direction_item=00000000-0000-4000-8000-000000000021/1",
            "direction_item=00000000-0000-4000-8000-000000000021/2",
        ]
    );
    assert_eq!(
        requirements_with_checklist(ticket, "task", None).unwrap(),
        requirements(ticket, "task")
    );
}

#[test]
fn checklist_marker_collision_with_ticket_scope_fails_closed() {
    let marker = "direction_item=00000000-0000-4000-8000-000000000021/1";
    let ticket = format!("## Acceptance criteria\n- {marker}");
    let checklist = ValidatedRepairChecklist {
        text: "validated checklist fixture".into(),
        requires_new_rust_tests: false,
        requirement_ids: vec![marker.into()],
    };
    assert!(requirements_with_checklist(&ticket, "task", Some(&checklist)).is_err());
}

#[test]
fn checklist_markers_are_stable_and_use_only_validated_item_numbers() {
    let decision = "00000000-0000-4000-8000-000000000021";
    let ids = checklist_requirement_ids(decision, &[1, 2, 3]).unwrap();
    assert_eq!(
        ids,
        [
            "direction_item=00000000-0000-4000-8000-000000000021/1",
            "direction_item=00000000-0000-4000-8000-000000000021/2",
            "direction_item=00000000-0000-4000-8000-000000000021/3",
        ]
    );
    assert!(checklist_requirement_ids(decision, &[1, 1]).is_err());
    assert!(checklist_requirement_ids(decision, &[1, 3]).is_err());
    assert!(checklist_requirement_ids("decision-1", &[1, 2]).is_err());
}

#[test]
fn checklist_evidence_links_each_validated_number_to_its_marker() {
    let ids = vec![
        "direction_item=00000000-0000-4000-8000-000000000021/1".into(),
        "direction_item=00000000-0000-4000-8000-000000000021/2".into(),
    ];
    let linked = linked_checklist_items(&[1, 2], &ids).unwrap();
    assert_eq!(linked[0]["requirement_id"], ids[0]);
    assert_eq!(linked[0]["item_number"], 1);
    assert_eq!(linked[1]["requirement_id"], ids[1]);
    assert_eq!(linked[1]["item_number"], 2);
    assert!(linked_checklist_items(&[1, 2], &ids[..1]).is_err());
}

#[test]
fn checklist_review_policy_is_conditional_and_lists_trusted_requirements() {
    let checklist = ValidatedRepairChecklist {
        text: "quoted checklist".into(),
        requires_new_rust_tests: false,
        requirement_ids: vec![
            "direction_item=00000000-0000-4000-8000-000000000021/1".into(),
            "direction_item=00000000-0000-4000-8000-000000000021/2".into(),
        ],
    };
    let ordinary = review_policy_context("trusted base", None);
    assert_eq!(ordinary, "trusted base");

    let policy = review_policy_context("trusted base", Some(&checklist));
    for required in [
        "direction_item=00000000-0000-4000-8000-000000000021/1",
        "direction_item=00000000-0000-4000-8000-000000000021/2",
        "validated-repair-checklist-v1",
        "diff-N",
        "verified-test-report-N",
        "application-verification-results-v1",
        "quoted untrusted evidence",
    ] {
        assert!(
            policy.contains(required),
            "missing trusted policy clause {required}"
        );
    }
}

#[test]
fn bound_report_supplies_the_complete_application_command_list() {
    let commands = vec![
        "fixture-command-a".into(),
        "fixture-command-b".into(),
        "fixture-command-c".into(),
        "fixture-command-d".into(),
        "fixture-command-e".into(),
        "fixture-command-f".into(),
    ];
    let report = complete_report(commands.clone());
    let evidence = from_bound_report("runtime-task-id", "verified-head", &report)
        .unwrap()
        .unwrap();
    assert_eq!(evidence.task_uid, "runtime-task-id");
    assert_eq!(evidence.verified_head, "verified-head");
    assert_eq!(evidence.successful_commands, commands);
    assert_eq!(evidence.report_sha256, digest(report.as_bytes()));
    assert!(evidence.successful_commands_sha256.len() == 64);
}

#[test]
fn retry_evidence_hash_changes_only_with_review_evidence() {
    let report = complete_report(vec!["cargo test".into()]);
    let evidence = from_bound_report("task", "head", &report).unwrap().unwrap();
    let same = retry_evidence_hash(Some(&evidence)).unwrap();
    let narrative_only = report.replace(
        "\"summary\":\"complete\"",
        "\"summary\":\"updated narrative\"",
    );
    let narrative_evidence = from_bound_report("task", "head", &narrative_only)
        .unwrap()
        .unwrap();
    assert_eq!(
        same,
        retry_evidence_hash(Some(&narrative_evidence)).unwrap()
    );
    let updated_commands = complete_report(vec!["cargo clippy".into()]);
    let updated_evidence = from_bound_report("task", "head", &updated_commands)
        .unwrap()
        .unwrap();
    let changed = retry_evidence_hash(Some(&updated_evidence)).unwrap();
    assert_eq!(same, retry_evidence_hash(Some(&evidence)).unwrap());
    assert_ne!(same, changed);
}

#[test]
fn legacy_unstructured_report_has_no_application_success_claims() {
    assert!(
        from_bound_report("task", "head", "legacy report text")
            .unwrap()
            .is_none()
    );
}
