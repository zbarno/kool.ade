use crate::{
    artifacts::planning_store::StoreError,
    core::executable_workflow::feature::{Assignment, DraftInput},
    execution::contract::WorkspaceRef,
    harness::{AiHarness, prompt_catalog::*},
};
use std::sync::{Arc, atomic::AtomicBool};

pub(super) fn generate(
    assignment: &Assignment,
    input: DraftInput,
    goal: &str,
    issue: Option<&crate::core::implementation::issue_source::GitHubIssueSource>,
    cancel: &Arc<AtomicBool>,
    harness: &dyn AiHarness,
) -> anyhow::Result<String> {
    let role = PromptRole::WorkflowDraft;
    let workspace = WorkspaceRef {
        project_id: assignment.store.project_id.to_string(),
        task_id: assignment.key.task_intent.to_string(),
        source_sha: assignment.intent.source_sha.clone(),
    };
    let mut evidence_manifest = Vec::new();
    // Preserve the entire specification while respecting the prompt catalog's
    // per-item limit. Splits occur only on UTF-8 character boundaries.
    let mut remaining = input.evidence.as_str();
    while !remaining.is_empty() {
        let end = remaining.floor_char_boundary(remaining.len().min(16 * 1024));
        let (part, rest) = remaining.split_at(end);
        evidence_manifest.push(EvidenceItem {
            id: format!("input-{}", evidence_manifest.len() + 1),
            workspace_uid: workspace.project_id.clone(),
            origin: if input.operation == "specification.generate" {
                EvidenceOrigin::Repository
            } else {
                EvidenceOrigin::Tool
            },
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: input.input_sha256.clone(),
            content: part.into(),
        });
        remaining = rest;
    }
    if let Some(issue) = issue {
        evidence_manifest.extend(issue.evidence(&workspace.project_id)?);
    }
    if input.operation == "planning.generate" {
        let documents =
            crate::artifacts::product_docs::load_documents(&assignment.store)?.unwrap_or_default();
        let ids = documents
            .into_iter()
            .map(|d| format!("product:{}", d.module.id))
            .collect::<Vec<_>>();
        evidence_manifest.push(EvidenceItem {
            id: "product-module-identifiers".into(),
            workspace_uid: workspace.project_id.clone(),
            origin: EvidenceOrigin::Repository,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "assigned product documentation".into(),
            content: serde_json::to_string(&ids)?,
        });
    }
    let rendered = render(&RoleInputV1 {
        role,
        workspace_uid: workspace.project_id.clone(),
        feature_uid: workspace.task_id.clone(),
        task_uid: Some(workspace.task_id.clone()),
        original_goal: goal.into(),
        approved_spec_ref: None,
        approved_spec_hash: None,
        decision_refs: vec![],
        evidence_manifest,
        execution_policy_ref: "feature-planning-v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::WorkflowDraft {
            operation: input.operation.clone(),
            input_sha256: input.input_sha256.clone(),
            document_format: (input.operation=="planning.generate").then(||"Return the complete feature proposal as Markdown, beginning with ## Intent and no H1. Use these H2 sections exactly in order: Intent, Current Behavior, Desired Behavior, Scope, Affected Product Areas, Requirements, Decisions and Assumptions, Acceptance Criteria. Identify the affected product modules by their recorded product identifiers. Include the actionable implementation and verification plan in Decisions and Assumptions. Use the feature requirement format: - REQ-nnn: requirement text. Rationale: why this behavior matters. ACs: AC-nnn, AC-nnn. End each requirement with only the IDs of its matching acceptance criteria. Write each acceptance criterion as a bullet beginning with its unique plain-text ID and a colon, for example AC-001: followed by the observable result. Preserve the original goal and unresolved issues. Omit hidden metadata and approval or selection claims.".into()),
        },
    })
    .map_err(anyhow::Error::msg)?;
    let path = input.attempt.directory();
    let marker = serde_json::to_vec(
        &serde_json::json!({"schema_version":1,"definition":assignment.key,"project":assignment.store.project_id,"execution":assignment.execution,"git_intent":assignment.intent.approval_revision,"operation":input.operation,"input_sha256":input.input_sha256,"manifest":rendered.manifest,"prompt_sha256":format!("{:x}",<sha2::Sha256 as sha2::Digest>::digest(rendered.user.as_bytes()))}),
    )?;
    let claim = format!("{path}/invocation.json");
    let response = match assignment.store.atomic_create(&claim, &marker) {
        Ok(()) => {
            let identity = crate::core::executable_workflow::feature::PlanInvocation {
                run_id: uuid::Uuid::new_v4(),
                session_id: uuid::Uuid::new_v4(),
            };
            assignment.store.atomic_create(
                format!("{path}/identity.json"),
                &serde_json::to_vec(&identity)?,
            )?;
            super::provider::invoke(
                super::provider::ProviderCall {
                    repo: &assignment.repo,
                    store: &assignment.store,
                    workspace: &workspace,
                    cancel,
                },
                harness,
                &rendered,
                &input.attempt,
                &input.operation,
            )?
        }
        Err(StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                assignment.store.read(&claim)? == marker,
                "draft invocation identity changed"
            );
            let bytes=assignment.store.read(format!("{path}/response.txt")).map_err(|_|anyhow::anyhow!("Draft invocation has no recorded result; reconcile the provider attempt before retrying"))?;
            anyhow::ensure!(bytes.len() <= 1024 * 1024, "draft response exceeds limit");
            String::from_utf8(bytes)?
        }
        Err(error) => return Err(error.into()),
    };
    let RoleOutputV1::WorkflowDraft(draft) =
        validate_output_with_manifest(&rendered.manifest, &response, &Default::default())
            .map_err(anyhow::Error::msg)?
    else {
        anyhow::bail!("unexpected workflow draft schema")
    };
    Ok(draft.markdown)
}
