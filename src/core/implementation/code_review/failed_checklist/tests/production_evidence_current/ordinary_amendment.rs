use super::super::super::super::{failed_receipt_for_plan, pairs};
use crate::artifacts::planning_store::PlanningStore;
use crate::core::{
    implementation::{self, code_review::CodeReviewReceiptV1},
    lifecycle::{LifecycleStore, TaskRecord},
};
use sha2::{Digest as _, Sha256};
use std::path::Path;

#[path = "ordinary_amendment/evidence_correction.rs"]
mod evidence_correction;

pub(super) fn assert_alias_evidence(
    store: &PlanningStore,
    repository_root: &Path,
    state_dir: &Path,
    ticket: &str,
    original_task: &TaskRecord,
) {
    let lifecycle = LifecycleStore::new(store);
    let task = lifecycle
        .task_for_planning_item(original_task.planning_item_uid.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(task.review_history.len(), 13);
    assert!(task.consolidated_repair.as_ref().unwrap().consumed);
    let plan = task.corrective_plan.as_ref().unwrap();
    let expected = plan
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            (
                format!(
                    "direction_item={}/{ordinal}",
                    plan.decision_uid,
                    ordinal = index + 1
                ),
                item.item_uid.clone(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let marker_names = expected.keys().cloned().collect::<Vec<_>>();

    let state_path = state_dir.join("state.json");
    let mut state: implementation::Implementation =
        implementation::read_state_file(&state_path).unwrap();
    let source_path = state.task_repository.join("src/example.rs");
    let previous_source = std::fs::read_to_string(&source_path).unwrap();
    let insertion = previous_source
        .rfind("\n}")
        .expect("synthetic test module must end with a closing brace");
    let mut amended_source = previous_source.clone();
    amended_source.insert_str(
        insertion,
        "\n\n    #[test]\n    fn test_revised_whitespace_case() { synthetic_test_0(); }\n\n    #[test]\n    fn test_revised_ascii_case() { synthetic_test_1(); }",
    );
    std::fs::write(&source_path, amended_source).unwrap();
    super::super::super::super::fixtures::commit(
        &state.task_repository,
        "synthetic checklist aliases",
    );
    let head_sha =
        super::super::super::super::fixtures::git(&state.task_repository, &["rev-parse", "HEAD"]);
    let diff = super::super::super::super::fixtures::git_bytes(
        &state.task_repository,
        &[
            "diff",
            "--binary",
            &format!("{}...{head_sha}", state.base_commit),
        ],
    );
    let diff_hash = implementation::code_review::digest(&diff);
    state.verified_head = Some(head_sha.clone());
    implementation::save(state_dir, &state).unwrap();

    let command = "cargo test --lib";
    let command_hash = format!("{:x}", Sha256::digest(command.as_bytes()));
    let report = serde_json::json!({
        "status": "complete",
        "blocker_disposition": "none",
        "summary": "synthetic amended checklist verification",
        "acceptance_criteria": std::iter::once(serde_json::json!({
            "criterion": "AC-1",
            "evidence": format!("verified-test-report-0 changed-path=src/example.rs new-test=test_revised_whitespace_case new-test-command-sha256={command_hash}")
        })).chain(marker_names.iter().enumerate().map(|(index, marker)| {
            serde_json::json!({
                "criterion": format!("Checklist item {}", index + 1),
                "evidence": format!("{marker} changed-path=src/example.rs new-test={} new-test-command-sha256={command_hash}", if index == 0 { "test_revised_whitespace_case" } else { "test_revised_ascii_case" })
            })
        })).collect::<Vec<_>>(),
        "verification": [command],
        "remaining": []
    })
    .to_string();
    std::fs::write(state_dir.join("verified-report.json"), report.as_bytes()).unwrap();

    let mut receipt: CodeReviewReceiptV1 = failed_receipt_for_plan(plan);
    let planning_item_uid = task.planning_item_uid.as_deref().unwrap();
    receipt.task_uid = planning_item_uid.to_owned();
    receipt.feature_uid = "F77".into();
    receipt.author_run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    receipt.author_session_id = uuid::Uuid::new_v4().hyphenated().to_string();
    receipt.reviewer_run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    receipt.reviewer_session_id = uuid::Uuid::new_v4().hyphenated().to_string();
    receipt.base_sha = state.base_commit.clone();
    receipt.head_sha = head_sha.clone();
    receipt.diff_hash = diff_hash.clone();
    receipt.affected_paths = vec!["src/example.rs".into()];
    receipt.verdict.examined_files = receipt.affected_paths.clone();
    for marker in [
        "validated-repair-checklist-v1",
        "checklist-test-bindings-v1",
        "application-verification-results-v1",
        "diff-0",
        "verified-test-report-0",
    ] {
        if !receipt.evidence_ids.iter().any(|value| value == marker) {
            receipt.evidence_ids.push(marker.into());
        }
    }
    receipt.verdict.pass = false;
    receipt.verdict.outcome =
        Some(crate::harness::prompt_catalog::ReviewOutcomeV1::BlockingFindings);
    receipt.verdict.findings.iter_mut().for_each(|finding| {
        finding.location = "src/example.rs:1".into();
        finding.location_detail = Some(crate::harness::prompt_catalog::ReviewLocationV1 {
            file: "src/example.rs".into(),
            line_start: Some(1),
            line_end: Some(1),
        });
        finding.evidence = vec!["diff-0".into()];
    });
    receipt.review_evidence_sha256 = {
        let verification =
            crate::core::implementation::code_review::review::evidence::from_bound_report(
                planning_item_uid,
                &head_sha,
                &report,
            )
            .unwrap()
            .unwrap();
        crate::core::implementation::code_review::review::evidence::retry_evidence_hash(Some(
            &verification,
        ))
        .unwrap()
    };

    let mut reviewing_task = task.clone();
    reviewing_task.implementation_sha256 = Some(diff_hash);
    let checklist =
        crate::core::implementation::code_review::review::evidence::consumed_repair_checklist(
            Some(store),
            Some(&reviewing_task),
            task.planning_item_uid.as_deref(),
            &receipt.diff_hash,
        )
        .unwrap()
        .unwrap();
    receipt.requirements =
        crate::core::implementation::code_review::review::evidence::requirements_with_checklist(
            &state.ticket_text,
            planning_item_uid,
            Some(&checklist),
        )
        .unwrap();
    for row in &mut receipt.verdict.coverage {
        if row.requirement == "AC-1" {
            row.requirement = receipt.requirements[0].clone();
            row.evidence = vec!["verified-test-report-0".into()];
        } else {
            row.evidence.extend([
                "checklist-test-bindings-v1".into(),
                "application-verification-results-v1".into(),
                "diff-0".into(),
                "verified-test-report-0".into(),
            ]);
        }
    }
    let report_hash = implementation::code_review::digest(report.as_bytes());
    let test_execution_receipts = vec![report_hash, receipt.review_evidence_sha256.clone()];
    let build_artifacts = task
        .qa_execution
        .as_ref()
        .and_then(|qa| qa.request.as_ref())
        .map(|request| vec![request.build_artifact_sha256.clone()])
        .unwrap_or_default();
    let runtime_qa_receipt_ids = task
        .runtime_qa
        .as_ref()
        .map(|qa| vec![qa.receipt_uid.clone()])
        .unwrap_or_default();
    let review_ids = task
        .review_history
        .iter()
        .map(|review| review.receipt_uid.clone())
        .collect::<Vec<_>>();
    let checklist_hash = implementation::code_review::digest(checklist.text.as_bytes());
    receipt.subject_hash = crate::core::implementation::code_review::review::subject_sha256(
        &crate::core::implementation::code_review::subject::ReviewSubject {
            task_uid: planning_item_uid,
            feature_uid: "F77",
            approved_plan_hash: &task.approved_plan_sha256,
            task_spec_revision: task.task_spec_sha256.as_deref().unwrap(),
            task_clone_head_sha: &head_sha,
            base_sha: &state.base_commit,
            full_diff_hash: &receipt.diff_hash,
            linked_subtask_ids: &task.subtask_uids,
            affected_paths: &receipt.affected_paths,
            requirement_matrix: &receipt.requirements,
            test_execution_receipts: &test_execution_receipts,
            build_artifacts: &build_artifacts,
            runtime_qa_receipt_ids: &runtime_qa_receipt_ids,
            existing_review_attempt_ids: &review_ids,
            repair_checklist_sha256: Some(&checklist_hash),
        },
    )
    .unwrap();
    receipt.verdict.subject_hash = receipt.subject_hash.clone();
    let report_bytes = report.as_bytes();
    implementation::code_review::review::persist_verified_author_identity(
        state_dir,
        &head_sha,
        report_bytes,
        &crate::harness::ReviewExecutionIdentity {
            execution_id: receipt.author_run_id.clone(),
            session_id: receipt.author_session_id.clone(),
            runtime_qa_screenshot_review: None,
        },
    )
    .unwrap();
    let running_task = lifecycle
        .apply_task_event(
            &task.task_uid,
            task.revision,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            crate::core::lifecycle::TaskEvent::BeginConsolidatedRepair,
        )
        .unwrap();
    let reviewed_task =
        super::super::record_terminal_review(store, &running_task, &receipt, &head_sha);
    assert_eq!(reviewed_task.review_history.len(), 14);
    assert_eq!(
        reviewed_task.reviewed_code_subject_sha256.as_deref(),
        Some(receipt.subject_hash.as_str())
    );
    std::fs::write(
        state_dir.join("code-review-v1.json"),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();
    let mut project = crate::app::session::test_support::project_from_store(repository_root, store);
    project.task_documents = crate::artifacts::task_docs::load_board(
        store,
        &crate::artifacts::task_docs::load_workflow(store).unwrap(),
    );
    project.planning_work = crate::core::planning_work::load(store).unwrap();
    project.implementation_states =
        implementation::load_board_states_with_store(repository_root, store);
    crate::app::manager::finish_code_review_repair(&mut project, ticket);
    assert!(
        project
            .implementation_states
            .get(ticket)
            .unwrap()
            .manager_repair_context
            .is_none()
    );
    let evidence =
        crate::core::implementation::failed_checklist_evidence(store, ticket, &reviewed_task)
            .unwrap();
    assert!(!evidence.alias_proofs.is_empty());
    assert_eq!(
        evidence
            .alias_proofs
            .iter()
            .map(|proof| proof.test_name.as_str())
            .collect::<Vec<_>>(),
        vec!["test_revised_whitespace_case", "test_revised_ascii_case"]
    );
    assert_eq!(evidence.pairs, pairs(&receipt, &expected).unwrap());
    assert_eq!(
        evidence.review_sha256,
        implementation::code_review::digest(&serde_json::to_vec(&receipt).unwrap())
    );
    // Reuses the local Git fixture to prove persisted review evidence, proof-bound production
    // adoption, reload, and Manager claim continuity; unit checks cannot prove those bindings.
    evidence_correction::assert_adoption_after_alias_rejection(
        store,
        repository_root,
        ticket,
        &reviewed_task,
        &evidence,
    );
}
