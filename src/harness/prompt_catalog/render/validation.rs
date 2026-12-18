use super::super::{EvidenceConfidentiality, PromptRole, RoleInputV1, RolePayloadV1};
use sha2::Digest as _;

const MAX_FIELD_BYTES: usize = 16 * 1024;

pub(super) fn validate_input(input: &RoleInputV1) -> Result<(), String> {
    if input.output_schema_version != input.role.output_schema_version() {
        return Err(format!(
            "{} requires output schema {}",
            input.role.id(),
            input.role.output_schema_version()
        ));
    }
    for (name, value) in [
        ("workspace_uid", input.workspace_uid.as_str()),
        ("feature_uid", input.feature_uid.as_str()),
        ("original_goal", input.original_goal.as_str()),
        ("execution_policy_ref", input.execution_policy_ref.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(format!("{name} is required"));
        }
        if value.len() > MAX_FIELD_BYTES {
            return Err(format!("{name} exceeds {MAX_FIELD_BYTES} bytes"));
        }
    }
    if input
        .task_uid
        .as_ref()
        .is_some_and(|value| value.is_empty() || value.len() > 128)
        || input
            .approved_spec_ref
            .as_ref()
            .is_some_and(|value| value.is_empty() || value.len() > 1024)
        || input.approved_spec_hash.as_ref().is_some_and(|value| {
            value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        || input.decision_refs.len() > 256
        || input
            .decision_refs
            .iter()
            .any(|value| value.trim().is_empty() || value.len() > 128)
    {
        return Err("common task identity or decision references exceed supported bounds".into());
    }
    super::super::validate_payload(&input.payload)?;
    if input.evidence_manifest.len() > crate::harness::prompt_catalog::MAX_EVIDENCE_ITEMS {
        return Err("evidence manifest exceeds 128 entries".into());
    }
    let mut evidence_ids = std::collections::HashSet::new();
    for evidence in &input.evidence_manifest {
        if evidence.id.trim().is_empty()
            || evidence.id.len() > 128
            || evidence.source.trim().is_empty()
            || !evidence_ids.insert(&evidence.id)
        {
            return Err("evidence IDs and sources must be nonempty and IDs unique".into());
        }
        if evidence.workspace_uid != input.workspace_uid {
            return Err("evidence belongs to a different workspace".into());
        }
        if evidence.confidentiality == EvidenceConfidentiality::Restricted {
            return Err("restricted evidence cannot be placed in a model prompt".into());
        }
        if evidence.content.len() > super::MAX_EVIDENCE_BYTES {
            return Err(format!(
                "evidence item {} contains {} bytes; the per-item prompt limit is {} bytes",
                evidence.id,
                evidence.content.len(),
                super::MAX_EVIDENCE_BYTES
            ));
        }
        if evidence.source.len() > 1024 {
            return Err("evidence source exceeds the prompt size limit".into());
        }
    }
    if let RolePayloadV1::Repair {
        latest_applicable_direction: Some(reference),
        ..
    } = &input.payload
    {
        let bound_evidence = input
            .evidence_manifest
            .iter()
            .find(|evidence| evidence.id == reference.evidence_id);
        if input.decision_refs.len() != 1
            || input.decision_refs.first().map(String::as_str)
                != Some(reference.decision_uid.as_str())
            || bound_evidence.is_none_or(|evidence| {
                evidence.origin != super::super::EvidenceOrigin::User
                    || format!("{:x}", sha2::Sha256::digest(evidence.content.as_bytes()))
                        != reference.evidence_sha256
            })
        {
            return Err(
                "repair direction reference is not bound to the exact decision and quoted evidence"
                    .into(),
            );
        }
    }
    let payload_matches = matches!(
        (input.role, &input.payload),
        (
            PromptRole::Manager | PromptRole::ManagerV10 | PromptRole::ManagerV9,
            RolePayloadV1::Manager { .. }
        ) | (
            PromptRole::WorkflowDraft,
            RolePayloadV1::WorkflowDraft { .. }
        ) | (
            PromptRole::WorkflowAuthor,
            RolePayloadV1::WorkflowAuthor { .. }
        ) | (
            PromptRole::Planner,
            RolePayloadV1::PlannerOpportunity { .. }
        ) | (
            PromptRole::PlannerV7 | PromptRole::PlannerV8,
            RolePayloadV1::PlannerOpportunity { .. }
        ) | (
            PromptRole::PlannerConversationV6,
            RolePayloadV1::PlannerTurn { .. }
        ) | (
            PromptRole::PlannerConversationV7,
            RolePayloadV1::PlannerTurn { .. }
        ) | (
            PromptRole::PlanReviewer
                | PromptRole::PlanReviewerV4Historical
                | PromptRole::PlanReviewerV2,
            RolePayloadV1::Review { .. }
        ) | (
            PromptRole::CodeReviewer
                | PromptRole::CodeReviewerV3
                | PromptRole::CodeReviewerV2
                | PromptRole::CodeReviewerV1,
            RolePayloadV1::Review { .. }
        ) | (
            PromptRole::RuntimeQaReviewer
                | PromptRole::RuntimeQaReviewerV2
                | PromptRole::RuntimeQaReviewerV3,
            RolePayloadV1::Review { .. }
        ) | (
            PromptRole::RuntimeQaScenarioSynthesizerV1
                | PromptRole::RuntimeQaScenarioSynthesizer
                | PromptRole::RuntimeQaScenarioSynthesizerV3,
            RolePayloadV1::QaScenarioSynthesis { .. }
        ) | (PromptRole::Decomposer, RolePayloadV1::Decomposer { .. })
            | (PromptRole::Implementer, RolePayloadV1::Worker { .. })
            | (PromptRole::RepairWorker, RolePayloadV1::Repair { .. })
            | (PromptRole::SpecReconciler, RolePayloadV1::SpecSync { .. })
            | (PromptRole::SpecReconcilerV2, RolePayloadV1::SpecSync { .. })
            | (PromptRole::PrPreparer, RolePayloadV1::Pr { .. })
            | (
                PromptRole::BootstrapConversation,
                RolePayloadV1::BootstrapConversation(_)
            )
    );
    if !payload_matches {
        return Err("role and typed task payload do not match".into());
    }
    if let RolePayloadV1::Review {
        subject_hash,
        author_run_id,
        reviewer_run_id,
        author_session_id,
        reviewer_session_id,
        ..
    } = &input.payload
    {
        if !matches!(
            input.role,
            PromptRole::PlanReviewer
                | PromptRole::PlanReviewerV4Historical
                | PromptRole::PlanReviewerV2
        ) && !input.role.is_scoped_code_reviewer()
            && input.role != PromptRole::CodeReviewerV1
            && input.role != PromptRole::RuntimeQaReviewer
            && input.role != PromptRole::RuntimeQaReviewerV2
            && input.role != PromptRole::RuntimeQaReviewerV3
        {
            return Err("review payload is only valid for reviewer roles".into());
        }
        if subject_hash.len() != 64 || !subject_hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("review subject_hash must be a SHA-256 hex digest".into());
        }
        if author_run_id.is_empty()
            || reviewer_run_id.is_empty()
            || author_run_id == reviewer_run_id
        {
            return Err("reviewer run must be distinct from the author run".into());
        }
        let valid_session = |id: &Option<String>| {
            id.as_ref().is_some_and(|value| {
                uuid::Uuid::parse_str(value)
                    .is_ok_and(|parsed| parsed.hyphenated().to_string() == *value)
            })
        };
        if !valid_session(author_session_id)
            || !valid_session(reviewer_session_id)
            || author_session_id == reviewer_session_id
        {
            return Err(
                "reviewer and author must have distinct valid controller session identities".into(),
            );
        }
    }
    Ok(())
}
