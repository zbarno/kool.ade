//! Typed lifecycle records and transition guards for the Man.ager workflow.

mod feature;
mod plan_remediation;
mod plan_repair_result;
pub use plan_repair_result::PlanRepairResult;
pub(crate) mod plan_snapshot;
mod pr_publication_action;
pub(crate) mod product_spec;
mod spec_history;
mod spec_reconciliation;
mod store;
mod task;
mod types;

pub use feature::{FeatureEvent, FeatureGoal};
pub use plan_remediation::{PlanFindingActionV1, PlanFindingDispositionV1, PlanRemediationV1};
pub use plan_snapshot::{PlanRequirementV1, PlanSnapshotV1};
pub use pr_publication_action::pull_request_gate_refresh_action_enabled;
pub use pr_publication_action::pull_request_publication_action_enabled;
pub use spec_history::{
    ProductSpecAggregateStatusV1, ProductSpecAggregateV1, ProductSpecFeatureSummaryV1,
    ProductSpecFindingV1, SpecDeltaApprovalRefV1, SpecDeltaClassificationV1,
    SpecDeltaOperatorChoiceV1, SpecDeltaOperatorDecisionV1, SpecDeltaRecordV1,
    SpecDeltaReferenceV1, SpecOriginDispositionV1, SpecOriginOutcomeV1, SpecReconciliationStatusV1,
    SpecRequirementTraceV1, SpecRevisionDraftV1, SpecRevisionV1, SpecSyncQueueEntryV1,
    SpecSyncQueueStatusV1, SpecSyncTriggerKindV1, SpecTraceNavigationV1, SpecTraceReferenceKindV1,
    SpecTraceTargetKindV1,
};
pub use spec_reconciliation::{
    FeatureDeltaAuthorizationV1, SpecDeltaApprovalV1, SpecReconciliationBlockV1,
};
pub(crate) use store::DeploymentObservation;
pub(crate) use store::Snapshot;
pub use store::task_transition::{
    PrPublicationScopeV1, PrPublicationTaskEvidenceV1, PullRequestPreparationStatus,
};
pub use store::{
    CurrentImplementationEvidenceV1, DeploymentEvidenceV1, LifecycleActor, LifecycleEventKind,
    LifecycleEventRecord, LifecycleStore, PullRequestPreparation, PullRequestPublicationState,
};
use task::FailedChecklistAdoptionEvidence;

pub(crate) fn validate_consumed_retry_context(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    task: &TaskRecord,
    context: &crate::core::implementation::ManagerRepairContextV1,
    summary: &crate::core::implementation::ManagerCodeReviewFindings,
    work: &[crate::core::planning_work::Work],
) -> Result<(), crate::artifacts::planning_store::StoreError> {
    store::validate_consumed_retry_context(planning_store, task, context, summary, work)
}
pub use task::{
    ConsolidatedRepairAuthorizationV1, ConsolidatedRepairReviewBindingV1, CorrectivePlanAnchorV1,
    CorrectivePlanItemV1, CorrectivePlanV1, FailedChecklistFindingBindingV1,
    FailedChecklistRemediationV1, QaCorrectionAuthorizationV1, QaExecutionStateV1,
    QaExecutionStatusV1, TaskEvent, TaskRecord, plan_items_sha256,
};
pub(crate) use task::{PriorGrantDecisionScope, prior_grant_decision_matches};
pub use types::{FeaturePhase, GateActor, GateDecision, GateReceipt, TaskPhase};

#[cfg(test)]
#[path = "lifecycle/tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "lifecycle/test_support.rs"]
pub(crate) mod test_support;
