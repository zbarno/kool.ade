use crate::artifacts::planning_store::PlanningStore;
use crate::core::{
    implementation::{self, ManagerCodeReviewFindings},
    lifecycle::TaskRecord,
    planning_work::{
        self, CodeReviewDispositionStatusV1, CodeReviewFindingDispositionV1, Work, WorkKind,
        WorkStatus,
    },
};
use sha2::{Digest as _, Sha256};
use std::path::Path;

#[path = "production_evidence_current/ordinary_amendment.rs"]
mod ordinary_amendment;
#[path = "production_evidence_current/post_claim.rs"]
mod post_claim;

pub(crate) fn save_task_batch(store: &PlanningStore) {
    let identity = crate::domain::ArtifactIdentity {
        uid: "00000000-0000-4000-8000-000000000030".into(),
        display_id: "B77".into(),
        title: "Synthetic batch".into(),
        parent_uid: None,
    };
    let seed = format!(
        "<!-- koolade-artifact-id:v1 {} -->",
        serde_json::to_string(&identity).unwrap()
    );
    let document = crate::domain::ArtifactIdentity::preserve_markdown_with_parent(
        "# Synthetic batch\n",
        Some(&seed),
        &identity.display_id,
        &identity.title,
        None,
    )
    .unwrap();
    store
        .atomic_write(
            "planning/tasks/synthetic-batch/README.md",
            document.as_bytes(),
        )
        .unwrap();
    crate::artifacts::task_docs::save_workflow(
        store,
        &crate::core::workflow::Workflow {
            task_batches: vec![crate::core::workflow::TaskBatchRef {
                identity: Some(identity),
                feature: "Synthetic task".into(),
                directory: "planning/tasks/synthetic-batch".into(),
                count: 1,
                created_at_ms: 1,
            }],
            ..Default::default()
        },
    )
    .unwrap();
}

pub(crate) fn reembed_owner_cycle(
    store: &PlanningStore,
    ticket: &str,
    raw_ticket_text: &str,
    ticket_markdown: &str,
    metadata: crate::artifacts::task_docs::TaskMetadata,
) -> String {
    let owner = planning_work::load(store)
        .unwrap()
        .into_iter()
        .find(|work| work.uid == metadata.task_intent_uid.as_deref().unwrap())
        .unwrap();
    let metadata = metadata
        .with_task_intent_cycle_uid(owner.task_intent_cycle_uid.as_deref())
        .unwrap();
    let document = crate::artifacts::task_docs::embed(ticket_markdown, &metadata).unwrap();
    store.atomic_write(ticket, document.as_bytes()).unwrap();
    let (reembedded_text, _, reembedded_metadata) =
        crate::core::implementation::task::read_ticket_and_identity(store, ticket).unwrap();
    assert_eq!(reembedded_text, raw_ticket_text);
    assert_eq!(reembedded_metadata.as_ref(), Some(&metadata));
    document
}

pub(crate) fn assert_current_blockers(
    store: &PlanningStore,
    repository_root: &Path,
    ticket: &str,
    raw_ticket_text: &str,
    task: &TaskRecord,
) {
    let workflow = crate::artifacts::task_docs::load_workflow(store).unwrap();
    let documents = crate::artifacts::task_docs::load_board(store, &workflow);
    let document = documents
        .iter()
        .find(|document| document.path == ticket)
        .unwrap();
    assert_eq!(document.text, raw_ticket_text);
    let metadata = document.metadata.as_ref().unwrap();
    let owner_uid = metadata.task_intent_uid.as_deref().unwrap();
    let owner = planning_work::load(store)
        .unwrap()
        .into_iter()
        .find(|work| work.uid == owner_uid)
        .unwrap();
    assert_eq!(metadata.task_intent_cycle_uid, owner.task_intent_cycle_uid);
    assert_eq!(owner.task_intent_uid.as_deref(), Some(owner.uid.as_str()));
    assert_eq!(
        owner.feature_uid.as_deref(),
        Some(task.feature_uid.as_str())
    );
    assert_eq!(owner.task_intent_root_uid(), Some(owner.uid.as_str()));

    let summary = implementation::manager_findings_for_task(
        &store.root,
        ticket,
        task.planning_item_uid.as_deref().unwrap(),
    )
    .unwrap()
    .unwrap();
    let receipt_binding = implementation::receipt_binding(&summary);
    let blockers = summary
        .findings
        .iter()
        .filter(|finding| {
            finding.scope == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
        })
        .collect::<Vec<_>>();
    assert!(!blockers.is_empty());

    let mut work = planning_work::load(store).unwrap();
    let mut disposition_ids = Vec::new();
    for finding in &blockers {
        let mut disposition = Work::new(
            format!("review:{}", finding.id),
            format!("Repair finding {}", finding.id),
            finding.proposed_correction.clone(),
            "Synthetic persisted assignment for the current blocking review".into(),
        );
        disposition.uid = uuid::Uuid::new_v4().hyphenated().to_string();
        disposition.kind = WorkKind::CodeReviewDisposition;
        disposition.status = WorkStatus::NeedsAttention;
        disposition.parent_uid = task.planning_item_uid.clone();
        disposition.task_intent_uid = Some(owner_uid.to_owned());
        disposition.task_intent_cycle_uid = owner.task_intent_cycle_uid.clone();
        disposition.feature_uid = Some(task.feature_uid.clone());
        let evidence_ref = finding_evidence_ref(store, &summary, finding);
        let fingerprint = implementation::finding_fingerprint(finding);
        disposition.code_review_disposition = Some(CodeReviewFindingDispositionV1 {
            finding_id: finding.id.clone(),
            subject_hash: summary.subject_hash.clone(),
            scope: finding.scope,
            finding_fingerprint: Some(fingerprint.clone()),
            occurrence_count: 1,
            arbitration_attempts: 0,
            status: CodeReviewDispositionStatusV1::AssignedRepair,
            decision_reason: "Synthetic precise repair rationale".into(),
            owner_work_id: disposition.uid.clone(),
            evidence_ref: evidence_ref.clone(),
            receipt_binding: Some(receipt_binding.clone()),
        });
        disposition_ids.push(disposition.uid.clone());
        work.push(disposition);
    }
    planning_work::save(store, &work).unwrap();
    let persisted_work = planning_work::load(store).unwrap();
    assert!(disposition_ids.iter().all(|uid| {
        persisted_work.iter().any(|item| {
            item.uid == *uid
                && item.status == WorkStatus::NeedsAttention
                && item.task_intent_uid.as_deref() == Some(owner_uid)
                && item.task_intent_cycle_uid == owner.task_intent_cycle_uid
                && item.code_review_disposition.as_ref().is_some_and(|record| {
                    record.status == CodeReviewDispositionStatusV1::AssignedRepair
                        && record.receipt_binding.as_deref() == Some(receipt_binding.as_str())
                        && blockers.iter().any(|finding| {
                            finding.id == record.finding_id
                                && record.evidence_ref
                                    == finding_evidence_ref(store, &summary, finding)
                                && record.finding_fingerprint.as_deref()
                                    == Some(implementation::finding_fingerprint(finding).as_str())
                        })
                })
        })
    }));

    let mut project = crate::app::session::test_support::project_from_store(repository_root, store);
    project.task_documents = documents;
    project.planning_work = persisted_work;
    project.implementation_states =
        implementation::load_board_states_with_store(repository_root, store);
    assert_ne!(project.state.repo_root, store.root);
    let (_, _, current_ids) =
        crate::app::root::current_blocking_scope_for_test(&project, task).unwrap();
    let mut expected_ids = blockers
        .iter()
        .map(|finding| finding.id.clone())
        .collect::<Vec<_>>();
    expected_ids.sort();
    let mut current_ids = current_ids;
    current_ids.sort();
    assert_eq!(current_ids, expected_ids);
    crate::app::root::adopt_failed_checklist_for_test(&mut project, ticket, task);

    let state_dir =
        implementation::state_dir_for_task(&store.root, ticket, task.planning_item_uid.as_deref())
            .unwrap();
    let saved_state = implementation::read_state_file(&state_dir.join("state.json")).unwrap();
    let saved_context = saved_state.manager_repair_context.unwrap();
    saved_context.validate().unwrap();
    let primary = blockers
        .iter()
        .find(|finding| finding.id == saved_context.finding_id)
        .expect("saved repair context must identify an original blocker");
    let primary_work = project
        .planning_work
        .iter()
        .find(|item| {
            item.code_review_disposition
                .as_ref()
                .is_some_and(|record| record.finding_id == saved_context.finding_id)
        })
        .expect("saved blocker must have its original persisted disposition");
    assert_eq!(
        saved_context.task_uid,
        task.planning_item_uid.as_deref().unwrap()
    );
    assert_eq!(saved_context.work_id, primary_work.uid);
    assert_eq!(saved_context.finding_id, primary.id);
    assert_eq!(
        saved_context.finding_fingerprint.as_deref(),
        Some(implementation::finding_fingerprint(primary).as_str())
    );
    assert_eq!(saved_context.reviewed_subject_hash, summary.subject_hash);
    assert_eq!(saved_context.reviewed_head_sha, summary.head_sha);
    assert_eq!(
        saved_context.evidence_ref,
        finding_evidence_ref(store, &summary, primary)
    );
    assert_eq!(
        saved_context.reviewed_receipt_binding.as_deref(),
        Some(receipt_binding.as_str())
    );
    let mut recorded = vec![(
        saved_context.finding_id,
        saved_context.finding_fingerprint.unwrap(),
        saved_context.evidence_ref,
    )];
    recorded.extend(
        saved_context
            .code_review_findings
            .into_iter()
            .map(|finding| {
                (
                    finding.finding_id,
                    finding.finding_fingerprint,
                    finding.evidence_ref,
                )
            }),
    );
    recorded.sort();
    let mut expected = blockers
        .iter()
        .map(|finding| {
            (
                finding.id.clone(),
                implementation::finding_fingerprint(finding),
                finding_evidence_ref(store, &summary, finding),
            )
        })
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(recorded, expected);

    post_claim::assert_dispatch_authorized(store, &state_dir, task);
    ordinary_amendment::assert_alias_evidence(store, repository_root, &state_dir, ticket, task);
}

pub(super) fn finding_evidence_ref(
    store: &PlanningStore,
    summary: &ManagerCodeReviewFindings,
    finding: &crate::harness::prompt_catalog::ReviewFindingV1,
) -> String {
    let identity = format!(
        "{}\0{}\0{}\0{}",
        store.project_id.hyphenated(),
        summary.task_uid,
        summary.subject_hash,
        finding.id
    );
    let digest = format!("{:x}", Sha256::digest(identity.as_bytes()));
    format!("code-review-finding:{}", &digest[..24])
}
