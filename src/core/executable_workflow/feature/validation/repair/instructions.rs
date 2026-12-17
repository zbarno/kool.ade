//! Render the approved repair assignment using the same role and execution
//! tool policy as task-level verification corrections.
use super::*;
use crate::core::context_build::clip_bytes;
use crate::harness::prompt_catalog::{
    EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, PromptRole, RoleInputV1, RolePayloadV1,
};

pub(super) fn prepare(
    store: &PlanningStore,
    input: &ImplementationInput,
    evidence: &Evidence,
    digest: &str,
    index: usize,
    exit_code: i32,
) -> anyhow::Result<Vec<u8>> {
    let check = &evidence.checks[index];
    let workspace = store.project_id.to_string();
    let role = PromptRole::RepairWorker;
    let item = |id: &str, origin, source: &str, content: &str| EvidenceItem {
        id: id.into(),
        workspace_uid: workspace.clone(),
        origin,
        confidentiality: EvidenceConfidentiality::WorkspacePrivate,
        source: source.into(),
        content: clip_bytes(content, 16 * 1024),
    };
    let context = RoleInputV1 {
        role,
        workspace_uid: workspace.clone(),
        feature_uid: input.snapshot.feature_uid.clone(),
        task_uid: Some(input.task_intent.to_string()),
        original_goal: clip_bytes(&input.snapshot.original_goal, 16 * 1024),
        approved_spec_ref: Some(input.snapshot.uid.clone()),
        approved_spec_hash: Some(input.snapshot.content_hash.clone()),
        decision_refs: vec![input.git_intent.approval_revision.clone()],
        evidence_manifest: vec![
            item(
                "approved-contract",
                EvidenceOrigin::Application,
                "Operator-approved feature contract",
                &input.approved_contract,
            ),
            item(
                "work-result-contract",
                EvidenceOrigin::Application,
                "Man.ager repair response contract",
                &format!(
                    "{}\nReturn only one JSON object with these exact fields and value types. Replace the illustrative text with observed evidence. Put finding-to-fix traceability in the acceptance criterion and its evidence. Use strings for verification commands.\n{}",
                    crate::core::implementation::report::response_contract(),
                    serde_json::json!({
                        "schema_version": 2, "status": "complete", "blocker_disposition": "none",
                        "summary": "What changed", "acceptance_criteria": [
                            {"criterion": "The assigned finding", "evidence": "The change that addresses it"}
                        ], "verification": ["A command actually run"], "remaining": [], "human_choices": []
                    })
                ),
            ),
            item(
                "failed-command",
                EvidenceOrigin::Repository,
                "Pinned project check",
                &check.command,
            ),
            item(
                "check-output",
                EvidenceOrigin::Tool,
                &check.output_sha256,
                &check.detail,
            ),
        ],
        execution_policy_ref: "implementation/task-clone/v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::Repair {
            assigned_blocking_findings: vec![format!(
                "Repair the integrated code for project check {} (exit {exit_code}) within the approved feature scope. Preserve the project check and its acceptance criteria. Man.ager owns commits, verification and publication.",
                index + 1
            )],
            latest_applicable_direction: None,
            approved_task_baseline: evidence.head.clone(),
            allowed_execution_tools: vec![
                "koolade_bash".into(),
                "koolade_resource".into(),
                "koolade_dependency".into(),
            ],
            force_author_correction: false,
            trusted_continuation_strategy: false,
        },
    };
    let prompt = crate::harness::prompt_catalog::render(&context).map_err(anyhow::Error::msg)?;
    Ok(serde_json::to_vec(&serde_json::json!({
        "validation_ref": digest, "failed_head": evidence.head,
        "manifest": prompt.manifest, "system": prompt.system, "user": prompt.user
    }))?)
}
