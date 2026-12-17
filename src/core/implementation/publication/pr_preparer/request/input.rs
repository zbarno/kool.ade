use super::super::*;
use super::chunks;
use crate::core::lifecycle::{FeatureGoal, TaskRecord};
use crate::harness::prompt_catalog::{
    EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, PromptRole, RoleInputV1, RolePayloadV1,
};
use crate::harness::{ExecutionMode, PlanningRequest};

const MAX_EVIDENCE_BYTES: usize = 768 * 1024;
pub(in crate::core::implementation::publication::pr_preparer) fn build_request(
    state: &Implementation,
    task: &TaskRecord,
    included: &[TaskRecord],
    feature: &FeatureGoal,
    scope: &ProposalScope,
    runner: &Runner,
) -> anyhow::Result<PromptRequest> {
    let workspace_uid = state
        .workspace_uid
        .clone()
        .or_else(|| state.project_id.clone())
        .unwrap_or_else(|| feature.feature_uid.clone());
    let reviewed_task_refs = included
        .iter()
        .map(|record| {
            format!(
                "{}:plan={}:reviewed-head={}:reviewed-subject={}",
                record.task_uid,
                record.approved_plan_sha256,
                record.reviewed_code_head_sha.as_deref().unwrap_or_default(),
                record
                    .reviewed_code_subject_sha256
                    .as_deref()
                    .unwrap_or_default()
            )
        })
        .collect();
    let approved_subtasks = included
        .iter()
        .filter(|record| record.task_uid != task.task_uid)
        .map(|record| format!("{}:plan={}", record.task_uid, record.approved_plan_sha256))
        .collect();
    render_request(
        RequestSubject {
            workspace_uid,
            feature,
            task_uid: &task.task_uid,
            repository: &state.task_repository,
            reviewed_task_refs,
            approved_subtasks,
        },
        scope,
        runner,
    )
}

pub(in crate::core::implementation::publication::pr_preparer) struct RequestSubject<'a> {
    pub workspace_uid: String,
    pub feature: &'a FeatureGoal,
    pub task_uid: &'a str,
    pub repository: &'a std::path::Path,
    pub reviewed_task_refs: Vec<String>,
    pub approved_subtasks: Vec<String>,
}
pub(in crate::core::implementation::publication::pr_preparer) fn render_request(
    subject: RequestSubject<'_>,
    scope: &ProposalScope,
    runner: &Runner,
) -> anyhow::Result<PromptRequest> {
    let RequestSubject {
        workspace_uid,
        feature,
        task_uid,
        repository,
        reviewed_task_refs,
        approved_subtasks,
    } = subject;
    validate_diff_size(&scope.diff)?;
    let role = PromptRole::PrPreparer;
    let mut evidence = Vec::new();
    let mut evidence_bytes = 0usize;
    add_chunks(
        &mut evidence,
        &mut evidence_bytes,
        "approved-feature-plan",
        "user-approved feature plan",
        EvidenceOrigin::User,
        &workspace_uid,
        &scope.feature_plan,
    )?;
    add_chunks(
        &mut evidence,
        &mut evidence_bytes,
        "approved-task-spec",
        "approved lifecycle task specification",
        EvidenceOrigin::User,
        &workspace_uid,
        &scope.task_spec,
    )?;
    add_chunks(
        &mut evidence,
        &mut evidence_bytes,
        "lifecycle-gates",
        "application-validated review, QA, and specification receipts",
        EvidenceOrigin::Application,
        &workspace_uid,
        &scope.gate_evidence,
    )?;
    add_chunks(
        &mut evidence,
        &mut evidence_bytes,
        "verified-test-report",
        "application-validated verification report",
        EvidenceOrigin::Application,
        &workspace_uid,
        &scope.verified_report,
    )?;
    add_chunks(
        &mut evidence,
        &mut evidence_bytes,
        "integrated-diff",
        "complete immutable integrated Git diff; chunks form the complete diff",
        EvidenceOrigin::Repository,
        &workspace_uid,
        &scope.diff,
    )?;
    add_chunks(
        &mut evidence,
        &mut evidence_bytes,
        "pr-scope-manifest",
        "application-derived exact publication scope",
        EvidenceOrigin::Application,
        &workspace_uid,
        &scope.scope_manifest,
    )?;
    anyhow::ensure!(
        evidence.len() <= 128
            && evidence_bytes <= MAX_EVIDENCE_BYTES
            && evidence.iter().map(|item| item.id.as_str()).eq(scope
                .expected
                .evidence_ids
                .iter()
                .map(String::as_str)),
        "PR Preparer evidence exceeds the supported request size or changed while rendering"
    );
    let rendered = crate::harness::prompt_catalog::render(&RoleInputV1 {
        role,
        workspace_uid,
        feature_uid: feature.feature_uid.clone(),
        task_uid: Some(task_uid.to_owned()),
        original_goal: crate::core::context_build::clip(&feature.original_intent, 4000),
        approved_spec_ref: Some(
            feature
                .plan_snapshot_uid
                .clone()
                .unwrap_or_else(|| feature.feature_uid.clone()),
        ),
        approved_spec_hash: feature.approved_plan_sha256.clone(),
        decision_refs: feature.decision_refs.clone(),
        evidence_manifest: evidence,
        execution_policy_ref: "publication/pr-preparer/read-only-exact-scope/v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::Pr {
            reviewed_task_refs,
            approved_subtasks,
            base_ref: scope.expected.base_ref.clone(),
            head_ref: scope.expected.head_ref.clone(),
        },
    })
    .map_err(anyhow::Error::msg)?;
    let request = PlanningRequest {
        investigation_authorization: None,
        mode: ExecutionMode::ReadOnlyAnalysis,
        task_id: Some(task_uid.to_owned()),
        execution_workspace: None,
        destination_sha: None,
        authorization_verifier: None,
        prompt_manifest: Some(rendered.manifest.clone()),
        reasoning_level: "high".into(),
        telemetry_phase: Some("pr_preparation".into()),
        repo_root: repository.to_owned(),
        runtime_config_source: None,
        prompt_body: rendered.user,
        system_instructions: rendered.system,
        timeout: runner.remaining()?,
        progress_tx: runner.progress.clone(),
        cancel: runner.cancel.clone(),
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    };
    Ok(PromptRequest {
        request,
        manifest: rendered.manifest,
    })
}

fn validate_diff_size(diff: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        diff.len() as u64 <= crate::core::implementation::MAX_REVIEW_DIFF_BYTES,
        "PR Preparer diff exceeds the supported complete publication size"
    );
    Ok(())
}

fn add_chunks(
    evidence: &mut Vec<EvidenceItem>,
    total_bytes: &mut usize,
    prefix: &str,
    source: &str,
    origin: EvidenceOrigin,
    workspace_uid: &str,
    content: &str,
) -> anyhow::Result<()> {
    let next_total = total_bytes.saturating_add(content.len());
    anyhow::ensure!(
        next_total <= MAX_EVIDENCE_BYTES,
        "PR Preparer evidence exceeds the supported request size"
    );
    for (index, chunk) in chunks(content).enumerate() {
        evidence.push(EvidenceItem {
            id: format!("{prefix}-{index}"),
            workspace_uid: workspace_uid.to_owned(),
            origin,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: source.to_owned(),
            content: chunk.to_owned(),
        });
    }
    *total_bytes = next_total;
    Ok(())
}
#[cfg(test)]
mod tests;
