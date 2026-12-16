//! Versioned, provider-neutral instructions and typed contracts for agent roles.
pub(crate) const MAX_EVIDENCE_ITEMS: usize = 128;

mod render;
mod schemas;
#[cfg(test)]
mod tests;
mod types;

pub(crate) use render::{
    ASSIGNED_PLAN_REVIEW_PRIVILEGES, MAX_EVIDENCE_BYTES, quoted_evidence_size,
    render_assigned_plan_review, render_assigned_planner,
};
pub use render::{PromptManifest, RenderedPrompt, render, validate_prompt_manifest};
pub use schemas::*;
pub(crate) use types::validate_payload;
pub use types::{
    BootstrapAttributedTextV1, BootstrapConversationMessageV1, BootstrapConversationPayloadV1,
    BootstrapConversationSourceV1, BootstrapConversationSpeakerV1, BootstrapFactDomainV1,
    BootstrapFactSourceV1, BootstrapFactStatusV1, BootstrapPlatformV1, BootstrapTaskFactV1,
    BootstrapTaskStatusV1, EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, PromptRole,
    RepairDirectionRefV1, RoleInputV1, RolePayloadV1, WorkflowDiagnosticCode,
    WorkflowRepairDiagnostic,
};
