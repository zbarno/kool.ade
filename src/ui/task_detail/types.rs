#[derive(Clone)]
pub struct RuntimeQaApplicabilityProposal {
    pub proposal: crate::runtime_qa::QaApplicabilityProposalV1,
    pub proposal_sha256: String,
    pub stale: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterruptedGuidanceBinding {
    pub task_uid: String,
    pub planning_item_uid: String,
    pub task_revision: u64,
    pub implementation_sha256: String,
}

#[derive(Clone)]
pub struct RuntimeQaScenarioProposal {
    pub prepare_empty_desktop_fixture: bool,
    pub qa_run_id: String,
    pub headless_workflow: bool,
    pub visual_decision_recorded: bool,
    pub visual_review: Option<(String, String)>,
    pub task_revision: u64,
    pub proposal_sha256: Option<String>,
    pub scenarios: Vec<crate::runtime_qa::QaScenarioV1>,
    pub supplemental_evidence: Vec<String>,
    pub operator_observations: Option<String>,
    pub approved: bool,
    pub approved_execution_target: Option<crate::runtime_qa::QaExecutionTargetV1>,
    pub computer_qa_available: bool,
    pub infrastructure_retry: bool,
    pub incomplete_report_revision: bool,
    pub qa_correction_available: bool,
    pub synthesis_status: Option<String>,
    pub running: bool,
    pub stale: bool,
}

#[derive(Clone)]
pub struct RemotePrivateFileGrantView {
    pub grant_id: String,
    pub worker_id: String,
    pub files: Vec<(
        String,
        crate::execution::remote::private_files::PrivateDataClassV1,
    )>,
    pub expires_at_unix_ms: u64,
}

#[derive(Clone)]
pub struct RemotePrivateFileGrantCandidate {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub data_class: crate::execution::remote::private_files::PrivateDataClassV1,
}

#[derive(Clone)]
pub struct RemotePrivateFileGrantWorker {
    pub worker_id: String,
    pub destination: String,
}

#[derive(Clone)]
pub struct LifecycleView {
    pub task_uid: String,
    pub feature_uid: String,
    pub feature_phase: crate::core::lifecycle::FeaturePhase,
    pub task_phase: crate::core::lifecycle::TaskPhase,
    pub parent_task_uid: Option<String>,
    pub parent_task: Option<TaskRelationView>,
    pub dependencies: Vec<TaskRelationView>,
    pub subtasks: Vec<TaskRelationView>,
    pub task_revision: u64,
    pub consolidated_repair_approval: Option<ConsolidatedRepairApprovalBinding>,
    pub corrective_plan_adoption: Option<CorrectivePlanAdoptionBinding>,
    pub code_review: Option<crate::core::lifecycle::GateReceipt>,
    pub code_review_attempts: Vec<crate::core::lifecycle::GateReceipt>,
    pub current_code_review: Option<CodeReviewInspectionView>,
    pub code_review_dispositions: Vec<CodeReviewDispositionView>,
    pub code_review_load_error: Option<String>,
    pub runtime_qa: Option<crate::core::lifecycle::GateReceipt>,
    pub runtime_qa_run_id: Option<String>,
    pub spec_reconciliation: Option<crate::core::lifecycle::GateReceipt>,
    pub current_spec_hash: Option<String>,
    pub implementation_head_sha: Option<String>,
    pub approved_target_hash: Option<String>,
    pub deployed_spec_hash: Option<String>,
    pub deployment_status: Option<String>,
    pub deployment_observed_at_ms: Option<u64>,
    pub spec_revision: Option<u64>,
    pub spec_status: Option<crate::core::lifecycle::SpecReconciliationStatusV1>,
    pub pending_spec_triggers: usize,
    pub specification_deltas: Vec<(u64, crate::core::lifecycle::SpecDeltaRecordV1)>,
    pub pull_request_status: Option<crate::core::lifecycle::PullRequestPreparationStatus>,
    pub merged_commit_sha: Option<String>,
    pub runtime_qa_evidence: Option<RuntimeQaEvidenceView>,
    pub runtime_qa_evidence_error: Option<String>,
    pub runtime_qa_applicability: Option<crate::runtime_qa::QaApplicabilityAssessmentV1>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsolidatedRepairApprovalBinding {
    pub task_uid: String,
    pub task_revision: u64,
    pub review_receipt_uid: String,
    pub review_subject_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorrectivePlanAdoptionBinding {
    pub task_uid: String,
    pub planning_item_uid: String,
    pub task_revision: u64,
    pub rejected_head_sha: String,
    pub rejected_diff_sha256: String,
    pub rejected_subject_sha256: String,
    pub rejected_receipt_uid: String,
    pub blocking_finding_ids: Vec<String>,
    pub failed_checklist: Option<FailedChecklistView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FailedChecklistView {
    pub prior_decision_uid: String,
    pub review_sha256: String,
    pub evidence_correction: bool,
    pub alias_proofs: Vec<FailedChecklistAliasProofView>,
    pub items: Vec<FailedChecklistItemView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FailedChecklistAliasProofView {
    pub item_index: u8,
    pub item_uid: String,
    pub changed_path: String,
    pub test_name: String,
    pub source_blob_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FailedChecklistItemView {
    pub prior_item_uid: String,
    pub instruction: String,
    pub finding_ids: Vec<String>,
}

#[derive(Clone)]
pub struct RuntimeQaEvidenceView {
    pub run_id: String,
    pub archived: bool,
    pub outcome: crate::runtime_qa::QaOutcome,
    pub target_id: Option<String>,
    pub code_sha: String,
    pub approved_spec_hash: String,
    pub build_hash: String,
    pub platform: crate::runtime_qa::QaPlatform,
    pub driver_version: String,
    pub display: crate::runtime_qa::QaDisplayV1,
    pub coverage: Vec<crate::runtime_qa::QaRequirementCoverageV1>,
    pub review_coverage: Vec<crate::runtime_qa::QaReviewRequirementCoverageV1>,
    pub reviewed_screenshot_ids: Vec<String>,
    pub findings: Vec<crate::runtime_qa::QaFindingV1>,
    pub assertions: Vec<crate::runtime_qa::QaAssertionV1>,
    pub actions: Vec<crate::runtime_qa::QaActionEvidenceV1>,
    pub screenshots: Vec<RuntimeQaScreenshotView>,
}

#[derive(Clone)]
pub struct RuntimeQaScreenshotView {
    pub id: String,
    pub scenario_id: String,
    pub sha256: String,
    pub width: u16,
    pub height: u16,
    pub bytes: Vec<u8>,
}

#[derive(Clone)]
pub struct RuntimeQaScreenshotGalleryView {
    pub total: usize,
    pub screenshots: Vec<RuntimeQaScreenshotView>,
}

#[derive(Clone)]
pub struct LifecyclePlanReviewView {
    pub feature_uid: String,
    pub snapshot: crate::core::lifecycle::PlanSnapshotV1,
    pub confirmation: Option<crate::core::lifecycle::GateReceipt>,
    pub review: Option<crate::core::lifecycle::GateReceipt>,
    pub verdict: Option<crate::harness::prompt_catalog::ReviewVerdictV1>,
}

#[derive(Clone)]
pub struct CodeReviewInspectionView {
    pub task_uid: String,
    pub subject_hash: String,
    pub diff_hash: String,
    pub head_sha: String,
    pub prompt_hash: String,
    pub reviewer_run_id: String,
    pub reviewer_session_id: String,
    pub verdict: crate::harness::prompt_catalog::ReviewVerdictV1,
}

#[derive(Clone)]
pub struct CodeReviewDispositionView {
    pub finding_id: String,
    pub subject_hash: String,
    pub scope: Option<crate::harness::prompt_catalog::FindingScopeV1>,
    pub status: crate::core::planning_work::CodeReviewDispositionStatusV1,
    pub work_id: String,
    pub title: String,
    pub work_status: crate::core::planning_work::WorkStatus,
    pub occurrence_count: u32,
}

#[derive(Clone)]
pub struct TaskRelationView {
    pub planning_item_uid: String,
    pub lifecycle_task_uid: Option<String>,
    pub title: String,
    pub status: String,
    pub acceptance_criteria: Vec<String>,
}

#[derive(Clone)]
pub struct PlanningItemRelationView {
    pub planning_item_id: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub blocked_by: Vec<String>,
    pub legacy_feature_link: bool,
    pub feature_reference_conflict: bool,
}

#[derive(Clone)]
pub struct OpportunityRelationView {
    pub opportunity_uid: String,
    pub conversation_key: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub relation: String,
    pub navigable: bool,
}

pub fn task_phase_label(phase: crate::core::lifecycle::TaskPhase) -> &'static str {
    use crate::core::lifecycle::TaskPhase as Phase;
    match phase {
        Phase::Ready => "Ready",
        Phase::Blocked => "Blocked",
        Phase::Running => "Running",
        Phase::AwaitingReview => "Awaiting review",
        Phase::Repairing => "Repairing",
        Phase::ReReview => "Review after repair",
        Phase::AwaitingRuntimeQa => "Awaiting runtime QA",
        Phase::AwaitingSpecReconciliation => "Awaiting spec sync",
        Phase::Done => "Implementation done",
        Phase::PrPending => "PR preparation",
        Phase::PrOpened => "PR opened",
        Phase::PrMerged => "PR merged",
        Phase::Failed => "Failed",
        Phase::Cancelled => "Cancelled",
    }
}

#[derive(Clone)]
pub struct LifecycleSpecProposal {
    pub expected_revision: u64,
    pub proposal_sha256: String,
    pub base_spec_sha256: String,
    pub reason: String,
    pub proposal: Option<crate::harness::prompt_catalog::SpecDeltaV1>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetChoice {
    pub preference: crate::execution::contract::TargetPreference,
    pub label: String,
    pub available: bool,
    pub reason: String,
}
