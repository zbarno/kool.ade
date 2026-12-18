//! Presentation layer (egui). Views draw exclusively through the
//! [`Surface`] trait, so the app state machine (`crate::app`) stays
//! decoupled from pixels.

#[cfg(test)]
#[path = "ui/task_chat/tests/card_support.rs"]
pub(crate) mod card_test_support;
pub mod chat_pane;
pub(crate) mod decision_choice;
pub mod feature_approval;
pub mod items_pane;
pub mod layout;
pub mod markdown;
pub mod message_text;
pub mod overlays;
pub mod planning_board;
pub mod reply_tail;
pub(crate) mod saved_reply;
pub mod spec_viewer;
mod specification_status;
pub mod surface;
mod surface_trait;
pub mod task_activity;
pub mod task_chat;
pub mod task_checklist;
pub mod task_detail;
pub mod theme;
pub mod toast;

pub use chat_pane::Intent;
pub use layout::HeaderAction;
pub use specification_status::{
    FeatureDeliveryStage, FeatureSpecificationStatus, derive_feature_delivery_stage,
};
pub use surface_trait::{ComputerUsePermissionView, RepositoryGitOptions, Surface};
pub use toast::ToastQueue;

/// Typed actions emitted by views and handled by the application state
/// machine. UI code reads state through `Surface` and reports intent here.
pub enum ApplicationCommand {
    ResolvePlanOwnership {
        card_uid: Option<String>,
        feature_uid: String,
        canonical_uid: String,
        canonical_cycle_uid: String,
        competing_uid: String,
        competing_cycle_uid: String,
    },
    ComputerUseTask {
        task_id: String,
        session_id: String,
        action: ComputerUseTaskActionV1,
    },
    OpenSpecificationTrace {
        feature_uid: String,
        kind: crate::core::lifecycle::SpecTraceReferenceKindV1,
        reference: String,
    },
    CloseSpecificationTrace,
    PublishInitialProductSpecification,
    RequestProductBaselineEvidence {
        review_id: String,
        repository_id: String,
    },
    GenerateRuntimeQaScenarios {
        ticket: String,
    },
    GenerateRuntimeQaScenariosWithObservations {
        ticket: String,
        expected_task_revision: u64,
        qa_run_id: String,
        observations: String,
    },
    PrepareEmptyDesktopQaFixture {
        ticket: String,
        expected_task_revision: u64,
    },
    ReviseRuntimeQaScenarios {
        ticket: String,
        expected_task_revision: u64,
        proposal_sha256: String,
        feedback: String,
    },
    ApproveRuntimeQaScenarios {
        ticket: String,
        expected_task_revision: u64,
        proposal_sha256: String,
    },
    ApproveRuntimeQaComputerScenarios {
        ticket: String,
        expected_task_revision: u64,
        proposal_sha256: String,
    },
    AuthorizeQaCorrection {
        ticket: String,
        expected_task_revision: u64,
        qa_run_id: String,
        proposal_sha256: String,
        guidance: String,
    },
    ResumeAuthorizedQaCorrection {
        ticket: String,
    },
    ReviewRuntimeQaApplicability {
        ticket: String,
    },
    ApproveRuntimeQaApplicability {
        ticket: String,
        expected_task_revision: u64,
        proposal_sha256: String,
    },
    DecideFeatureSpecDelta {
        feature_uid: String,
        requirement_id: String,
        expected_sequence: u64,
        adopt: bool,
    },
    PrepareTaskChat {
        key: String,
    },
    SendTaskReply {
        key: String,
    },
    SendImplementationDecision {
        key: String,
    },
    CancelTaskReply {
        key: String,
    },
    RetryTaskChatSave,
    RetrySetupCheck,
    SendBootstrapConversationMessage {
        task_id: String,
    },
    CancelBootstrapConversation {
        task_id: String,
    },
    ApplyBootstrapSuggestion {
        task_id: String,
        generation: u64,
    },
    RequestSetupTaskFix {
        task_id: String,
    },
    ApproveSetupTaskFix {
        task_id: String,
    },
    /// Begin, resume, or restart the deterministic "Prepare this computer" flow.
    StartSetupFlow,
    /// Park the setup flow; in-flight work settles, nothing new begins.
    PauseSetupFlow,
    /// Stop the setup flow outright (resumable, never destructive).
    StopSetupFlow,
    /// Decline one offered setup operation; the flow stops proposing it.
    DeclineSetupOperation {
        task_id: String,
    },
    CreatePlanningTask {
        kind: crate::core::planning_work::WorkKind,
        description: String,
        parent_uid: Option<String>,
        issue_source: Option<Box<crate::core::implementation::issue_source::GitHubIssueSource>>,
        git_intents:
            std::collections::BTreeMap<String, crate::core::git_intent::GitIntentSelectionV1>,
        routing_overrides:
            std::collections::BTreeMap<String, crate::persistence::harness_settings::WorkRoute>,
    },
    ApproveTaskGitIntent {
        ticket: String,
        repository_id: String,
        selection: crate::core::git_intent::GitIntentSelectionV1,
    },
    ApproveFeatureGitIntents {
        work_key: String,
        feature_id: String,
        selections:
            std::collections::BTreeMap<String, crate::core::git_intent::GitIntentSelectionV1>,
    },
    StartTaskIntentFollowUp {
        root_uid: String,
        goal: String,
    },
    RestoreTaskIntent {
        root_uid: String,
    },
    DrainTaskChatSaves,
    CancelTask,
    SetMaxParallelTasks {
        count: usize,
    },
    SetAutoPlan {
        enabled: bool,
    },
    SetAutoBuild {
        enabled: bool,
    },
    SetAutoPublish {
        enabled: bool,
    },
    SetRequireIndependentChecks {
        enabled: bool,
    },
    ArchiveTask {
        ticket: String,
    },
    ApprovePublication {
        ticket: String,
    },
    RequestPublicationChanges {
        ticket: String,
    },
    CancelWork {
        key: String,
    },
    ApproveCodeReviewRisk {
        work_id: String,
        task_uid: String,
        finding_id: String,
        subject_hash: String,
    },
    ApproveReviewItem {
        id: String,
    },
    AnswerClarification {
        uid: String,
        expected_revision: u64,
        answer: String,
        selected_option: Option<String>,
    },
    DeferClarification {
        uid: String,
        expected_revision: u64,
        details: crate::core::planning::DeferredAssumption,
    },
    DecideOpportunity {
        uid: String,
        expected_revision: u64,
        choice: crate::harness::prompt_catalog::OpportunityChoice,
        explanation: Option<String>,
    },
    RetryOpportunityPlanning {
        uid: String,
        expected_revision: u64,
    },
    ConfirmSelfImprovementInstallation {
        run_uid: String,
        expected_revision: u64,
    },
    SetOpportunityDiscoverySettings {
        settings: crate::core::opportunity::OpportunityDiscoverySettingsV1,
        expected_revision: u64,
    },
    SnoozeOpportunity {
        uid: String,
        expected_revision: u64,
        days: u8,
    },
    ApproveFeature {
        id: String,
    },
    ApproveFeatureForBoard {
        id: String,
    },
    RetryPlanReadiness {
        work_key: String,
        snapshot_hash: String,
    },
    ReassessFeatureReadiness {
        feature_uid: String,
        snapshot_hash: String,
    },
    RequestFeatureChanges {
        id: String,
        candidate_hash: String,
        purpose: FeatureChangePurpose,
    },
    GenerateTasksForFeature {
        work_key: String,
        feature_id: String,
    },
    RenewFeaturePublicationConsent {
        authorization: FeaturePublicationRenewal,
    },
    CompareFeaturePlans {
        id: String,
    },
    ChooseFeaturePlan {
        id: String,
        plan_id: String,
    },
    DiscardFeaturePlans {
        id: String,
    },
    SelectPlannerReference {
        work_key: String,
        relative_path: String,
        expected_revision: String,
    },
    ClearPlannerReference {
        work_key: String,
        expected_revision: String,
    },
    SpecificationChat(crate::core::specification_chat::Request),
    UserIntent(Intent),
    HeaderAction(HeaderAction),
    TaskDetail(task_detail::Command),
}

/// Typed, local snapshot shown to the operator before renewing publication consent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeaturePublicationRenewal {
    pub feature_id: String,
    pub feature_uid: String,
    pub snapshot_sha256: String,
    pub baseline: crate::core::published_specs::PublishedSpecPin,
    pub prior_pending_sha256: String,
    pub store_revision: String,
    pub proposed_digest: String,
    pub proposed_changes: Vec<crate::core::spec_publication::DocumentationChange>,
    /// Present only for the narrowly scoped reconsent of an exact legacy v3 receipt.
    pub supplemental_receipt_sha256: Option<String>,
    pub supplemental_pull_request_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeaturePublicationRenewalCacheKey {
    pub baseline: crate::core::published_specs::PublishedSpecPin,
    pub store_revision: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureChangePurpose {
    UserRequested,
    ReviewUnableRecovery,
}

#[derive(Clone, Debug)]
pub enum ComputerUseTaskActionV1 {
    PauseAgent,
    ResumeAgent,
    TakeControl,
    ReturnControl,
    StopComputer,
    InspectUncertainOutcome,
    SetPrivateInput(bool),
    DisplayInput(crate::computer_use::ComputerDisplayInputV1),
    LaunchApprovedApp(String),
    ManageApprovedApp {
        app_id: String,
        operation: crate::computer_use::apps::GuestAppOperationKindV1,
    },
    ApproveSensitiveAction(String),
    DenySensitiveAction(String),
    VerifySensitiveActionCompleted(String),
    MarkSensitiveActionOutcomeUnknown(String),
}
pub type IssueFetch = std::sync::mpsc::Receiver<
    Result<crate::core::implementation::issue_source::GitHubIssueSource, String>,
>;
