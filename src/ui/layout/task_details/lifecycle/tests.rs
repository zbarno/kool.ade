use super::{decision_label, feature_phase_label, paint, receipt_summary};
use crate::core::lifecycle::{FeaturePhase, GateDecision, GateReceipt, TaskPhase};

fn mocked_receipt(decision: GateDecision) -> GateReceipt {
    GateReceipt {
        receipt_uid: String::new(),
        subject_uid: String::new(),
        subject_sha256: String::new(),
        actor: crate::core::lifecycle::GateActor::IndependentReviewer,
        decision,
        recorded_at_unix_ms: 0,
        evidence_refs: vec!["test:evidence".into()],
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: None,
        author_run_id: None,
        reviewer_session_id: None,
        author_session_id: None,
    }
}

#[test]
fn mocked_review_receipts_preserve_review_outcomes() {
    assert_eq!(
        decision_label(mocked_receipt(GateDecision::Approved).decision),
        "Approved"
    );
    assert_eq!(
        decision_label(mocked_receipt(GateDecision::ChangesRequested).decision),
        "Changes requested"
    );
}

#[test]
fn missing_receipts_are_not_a_pass() {
    assert_eq!(receipt_summary(None), "Not recorded");
}

#[test]
fn lifecycle_phase_labels_keep_review_and_release_states_distinct() {
    assert_eq!(
        crate::ui::task_detail::task_phase_label(TaskPhase::AwaitingReview),
        "Awaiting review"
    );
    assert_eq!(
        crate::ui::task_detail::task_phase_label(TaskPhase::PrMerged),
        "PR merged"
    );
    assert_eq!(
        feature_phase_label(FeaturePhase::AwaitingPlanConfirmation),
        "Awaiting plan confirmation"
    );
}

/// Production UI boundary: renders lifecycle relationships and release status.
/// A model-only assertion cannot prove task links and merged state are visible.
/// Uses synthetic in-memory data only, no external services, negligible setup.
#[test]
fn merged_pr_displays_deployed_status_as_not_recorded() {
    use crate::core::lifecycle::{
        FeaturePhase, PullRequestPreparationStatus, SpecReconciliationStatusV1, TaskPhase,
    };
    let review_subject = "a".repeat(64);
    let mut lifecycle = crate::ui::task_detail::LifecycleView {
        task_uid: "task-uid".into(),
        feature_phase: FeaturePhase::Complete,
        task_phase: TaskPhase::PrMerged,
        parent_task_uid: None,
        parent_task: None,
        dependencies: vec![crate::ui::task_detail::TaskRelationView {
            title: "Foundation task".into(),
            status: "Done".into(),
            acceptance_criteria: Vec::new(),
        }],
        subtasks: vec![crate::ui::task_detail::TaskRelationView {
            title: "Reviewed child task".into(),
            status: "Awaiting approval".into(),
            acceptance_criteria: vec!["The child behavior is observable.".into()],
        }],
        consolidated_repair_approval: None,
        corrective_plan_adoption: None,
        task_revision: 4,
        code_review: None,
        code_review_attempts: Vec::new(),
        current_code_review: Some(crate::ui::task_detail::CodeReviewInspectionView {
            task_uid: "task-uid".into(),
            subject_hash: review_subject.clone(),
            diff_hash: "b".repeat(64),
            head_sha: "reviewed-head".into(),
            prompt_hash: "c".repeat(64),
            reviewer_run_id: "reviewer-run".into(),
            reviewer_session_id: "reviewer-session".into(),
            verdict: crate::harness::prompt_catalog::ReviewVerdictV1 {
                subject_hash: review_subject.clone(),
                examined_files: Vec::new(),
                tested_evidence_ids: Vec::new(),
                unexamined_areas: Vec::new(),
                pass: false,
                outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::BlockingFindings),
                coverage: vec![crate::harness::prompt_catalog::CoverageV1 {
                    checklist_observation: None,
                    requirement: "AC-1".into(),
                    status: crate::harness::prompt_catalog::CoverageStatus::Fail,
                    evidence: vec!["test:missing-invariant".into()],
                }],
                findings: vec![crate::harness::prompt_catalog::ReviewFindingV1 {
                    id: "finding-1".into(),
                    requirement: "AC-1".into(),
                    location_detail: None,
                    rationale: String::new(),
                    affected_requirement_ids: Vec::new(),
                    suggested_action: None,
                    severity: crate::harness::prompt_catalog::Severity::Low,
                    kind: crate::harness::prompt_catalog::FindingKind::Overengineering,
                    scope: Some(crate::harness::prompt_catalog::FindingScopeV1::NonBlocking),
                    location: "src/example.rs:42".into(),
                    evidence: vec!["review:evidence".into()],
                    repro: None,
                    proposed_correction: "Remove the single-use abstraction.".into(),
                }],
                untested: vec!["Cancellation after restart".into()],
            },
        }),
        code_review_dispositions: vec![crate::ui::task_detail::CodeReviewDispositionView {
            finding_id: "finding-1".into(),
            subject_hash: review_subject,
            scope: Some(crate::harness::prompt_catalog::FindingScopeV1::NonBlocking),
            status: crate::core::planning_work::CodeReviewDispositionStatusV1::AssignedRepair,
            work_id: "review-work-uid".into(),
            title: "Code review repair: finding-1".into(),
            work_status: crate::core::planning_work::WorkStatus::Todo,
            occurrence_count: 2,
        }],
        code_review_load_error: None,
        runtime_qa: None,
        spec_reconciliation: None,
        current_spec_hash: Some("current-hash".into()),
        implementation_head_sha: Some("reviewed-head".into()),
        approved_target_hash: Some("approved-hash".into()),
        deployed_spec_hash: None,
        deployment_status: None,
        deployment_observed_at_ms: None,
        spec_revision: Some(5),
        spec_status: Some(SpecReconciliationStatusV1::Synchronized),
        pending_spec_triggers: 0,
        specification_deltas: Vec::new(),
        pull_request_status: Some(PullRequestPreparationStatus::Merged),
        merged_commit_sha: Some("provider-merge-sha".into()),
    };
    let context = egui::Context::default();
    let mut surface = None;
    let mut output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 1200.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                paint(ui, &mut surface, "task.md", Some(&lifecycle), None);
            });
        },
    );
    output.textures_delta.clear();
    let rendered = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        rendered
            .windows(2)
            .any(|row| row[0].0 == "Deployed" && row[1].0 == "Not recorded"),
        "deployed status must be shown as not recorded; rendered={rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("Pull request status · merged"))
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("Provider-reported merge commit"))
    );
    assert!(rendered.iter().any(|(text, _)| text == "Dependencies"));
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("Foundation task · Done"))
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("Reviewed child task · Awaiting approval"))
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| { text.contains("The child behavior is observable.") })
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("this parent's single pull request"))
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("Independent code review · 0 attempts"))
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("finding-1 · Low · Non-blocking · Overengineering")),
        "finding label missing; rendered={rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("Untested: Cancellation after restart"))
    );
    assert!(
        rendered
            .iter()
            .any(|(text, _)| text.contains("Manager disposition · AssignedRepair · Todo"))
    );
    lifecycle.current_code_review = None;
    let mut archived = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                paint(ui, None, Some(&lifecycle), None);
            });
        },
    );
    let archived_text = archived
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        archived_text
            .iter()
            .any(|text| { text.contains("finding-1 · Non-blocking scope · AssignedRepair") })
    );
    archived.textures_delta.clear();
    assert!(archived_text.iter().any(|text| {
        text.contains("No independent code review receipt matches the current verified task head.")
    }));
}

#[test]
fn mocked_review_receipt_displays_outcome_and_evidence_count() {
    let receipt = mocked_receipt(GateDecision::ChangesRequested);
    assert_eq!(
        receipt_summary(Some(&receipt)),
        "Changes requested · 1 evidence item(s)"
    );
}
