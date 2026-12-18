use serde::Deserialize;
use std::collections::{HashMap, HashSet};

use super::*;
use crate::harness::prompt_catalog::PromptRole;

mod opportunity;
mod refs;
mod review;
mod spec_delta;
mod task_graph;

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum RoleOutputV1 {
    WorkflowSource(WorkflowSourceV1),
    WorkflowDraft(WorkflowDraftV1),
    Manager(ManagerOutputV3),
    PlannerV3(PlannerOutputV2),
    Review(ReviewVerdictV1),
    TaskGraph(TaskGraphV1),
    WorkResult(WorkResultV1),
    SpecDelta(SpecDeltaV1),
    PrProposal(PrProposalV1),
    OpportunityDecision(OpportunityDecisionV1),
    PlanningTurn(Box<crate::harness::TurnEnvelope>),
    QaScenarioDraft(crate::harness::prompt_catalog::QaScenarioDraftV1),
    BootstrapConversation(crate::harness::BootstrapConversationResponseV1),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowSourceV1 {
    pub schema_version: u32,
    pub source: String,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDraftV1 {
    pub schema_version: u32,
    pub markdown: String,
}

#[derive(Debug, Clone, Default)]
pub struct OutputValidationContext<'a> {
    pub require_grounded_manager_answer: bool,
    pub turn_purpose: crate::core::workflow::TurnPurpose,
    pub expected_feature_uid: Option<&'a str>,
    pub expected_approved_spec_ref: Option<&'a str>,
    pub expected_approved_plan_hash: Option<&'a str>,
    pub approved_decision_refs: Vec<String>,
    pub expected_subject_hash: Option<&'a str>,
    pub evidence_ids: HashSet<String>,
    /// Exact supplied evidence text used to verify grounded contradiction quotes.
    pub evidence_content: HashMap<String, String>,
    /// Current open clarification records the Planner may resolve by evidence.
    pub allowed_question_uids: HashSet<String>,
    pub required_requirements: Vec<String>,
    /// Repository ID to exact portable identity mapping.
    pub allowed_repositories: HashMap<String, String>,
    /// Exact permitted source/destination branches by repository ID.
    pub approved_branch_targets: HashMap<String, (String, String)>,
    /// Optional authoritative checkout SHA per repository ID. Model supplied
    /// source SHAs are accepted only when they match one of these entries.
    pub repository_source_shas: HashMap<String, String>,
    pub active_repository_ref: Option<String>,
    pub koolade_product_repository_ref: Option<String>,
    pub public_evidence_ids: HashSet<String>,
    /// Evidence references that are valid only for a specific linked repository.
    pub evidence_repository_refs: HashMap<String, String>,
}

/// Strictly decode role output. If direct JSON parsing fails, make one
/// deterministic wrapper/fence extraction attempt; never repair semantics.
pub fn validate_output(
    role: PromptRole,
    text: &str,
    expected_subject_hash: Option<&str>,
) -> Result<RoleOutputV1, String> {
    validate_output_with_context(
        role,
        text,
        &OutputValidationContext {
            expected_subject_hash,
            ..Default::default()
        },
    )
}

pub fn validate_output_with_context(
    role: PromptRole,
    text: &str,
    context: &OutputValidationContext<'_>,
) -> Result<RoleOutputV1, String> {
    if text.len() > 1024 * 1024 {
        return Err("model response exceeds 1 MiB".into());
    }
    let direct = decode(role, text, context.turn_purpose);
    let decoded = if role == PromptRole::BootstrapConversation {
        direct?
    } else {
        direct.or_else(|_| {
            decode(
                role,
                &extract_json(text).ok_or_else(|| "no JSON object found".to_owned())?,
                context.turn_purpose,
            )
        })?
    };
    review::validate(&decoded, role, context)?;
    if let RoleOutputV1::WorkResult(report) = &decoded {
        if report.schema_version != 2 {
            return Err(format!(
                "unsupported WorkResultV1 schema version {}",
                report.schema_version
            ));
        }
        match report.status {
            WorkStatus::Complete
                if !matches!(report.blocker_disposition, BlockerDisposition::None)
                    || !report.remaining.is_empty() =>
            {
                return Err("complete work result has a blocker or remaining work".into());
            }
            WorkStatus::Blocked
                if matches!(report.blocker_disposition, BlockerDisposition::None) =>
            {
                return Err("blocked work result must identify its blocker disposition".into());
            }
            _ => {}
        }
    }
    if let RoleOutputV1::PlannerV3(planner) = &decoded {
        planner.validate()?;
        if !context.required_requirements.is_empty() {
            for question in &planner.proposed_questions {
                if question
                    .origin_requirement_ids
                    .iter()
                    .any(|id| !context.required_requirements.contains(id))
                {
                    return Err(
                        "clarification proposal cites a requirement outside the active plan".into(),
                    );
                }
            }
            if planner
                .readiness
                .acceptance_tests
                .iter()
                .any(|test| !context.required_requirements.contains(&test.requirement_id))
            {
                return Err("acceptance test cites a requirement outside the active plan".into());
            }
        }
    }
    refs::validate_output_refs(role, &decoded, context)?;
    Ok(decoded)
}

/// Validate output only after confirming that the persisted manifest names a
/// current role version and exactly matching schema/template hashes.
pub fn validate_output_with_manifest(
    manifest: &super::super::PromptManifest,
    text: &str,
    context: &OutputValidationContext<'_>,
) -> Result<RoleOutputV1, String> {
    let role = super::super::validate_prompt_manifest(manifest)?;
    validate_output_with_context(role, text, context)
}

fn validate_refs(refs: &[String], allowed: &HashSet<String>) -> Result<(), String> {
    if refs.iter().any(|reference| !allowed.contains(reference)) {
        return Err("output cites evidence absent from the application evidence manifest".into());
    }
    Ok(())
}

fn decode(
    role: PromptRole,
    text: &str,
    turn_purpose: crate::core::workflow::TurnPurpose,
) -> Result<RoleOutputV1, String> {
    macro_rules! parse {
        ($ty:ty, $variant:ident) => {
            serde_json::from_str::<$ty>(text)
                .map(RoleOutputV1::$variant)
                .map_err(|error| error.to_string())
        };
    }
    match role {
        PromptRole::WorkflowDraft => parse!(WorkflowDraftV1, WorkflowDraft),
        PromptRole::WorkflowAuthor => parse!(WorkflowSourceV1, WorkflowSource),
        PromptRole::Manager | PromptRole::ManagerV10 | PromptRole::ManagerV9 => {
            parse!(ManagerOutputV3, Manager)
        }
        PromptRole::Planner | PromptRole::PlannerV7 | PromptRole::PlannerV8 => {
            parse!(PlannerOutputV2, PlannerV3)
        }
        PromptRole::PlannerConversationV6 | PromptRole::PlannerConversationV7 => {
            crate::harness::responses::decode_turn(text, turn_purpose)
                .map(Box::new)
                .map(RoleOutputV1::PlanningTurn)
        }
        PromptRole::PlanReviewer
        | PromptRole::PlanReviewerV4Historical
        | PromptRole::PlanReviewerV2
        | PromptRole::PlanReviewerV1
        | PromptRole::CodeReviewer
        | PromptRole::CodeReviewerV3
        | PromptRole::CodeReviewerV2
        | PromptRole::CodeReviewerV1
        | PromptRole::RuntimeQaReviewer
        | PromptRole::RuntimeQaReviewerV2
        | PromptRole::RuntimeQaReviewerV3 => parse!(ReviewVerdictV1, Review),
        PromptRole::RuntimeQaScenarioSynthesizerV1
        | PromptRole::RuntimeQaScenarioSynthesizer
        | PromptRole::RuntimeQaScenarioSynthesizerV3 => {
            parse!(QaScenarioDraftV1, QaScenarioDraft)
        }
        PromptRole::BootstrapConversation => {
            crate::harness::BootstrapConversationResponseV1::parse_json(text)
                .map(RoleOutputV1::BootstrapConversation)
        }
        PromptRole::Decomposer => parse!(TaskGraphV1, TaskGraph),
        PromptRole::Implementer | PromptRole::RepairWorker => parse!(WorkResultV1, WorkResult),
        PromptRole::SpecReconciler | PromptRole::SpecReconcilerV2 => parse!(SpecDeltaV1, SpecDelta),
        PromptRole::PrPreparer => parse!(PrProposalV1, PrProposal),
    }
}

fn extract_json(text: &str) -> Option<String> {
    let clean = text
        .trim()
        .strip_prefix("```json")
        .unwrap_or(text.trim())
        .strip_suffix("```")
        .unwrap_or(text.trim())
        .trim();
    let start = clean.find('{')?;
    let end = clean.rfind('}')?;
    (start <= end).then(|| clean[start..=end].to_owned())
}
