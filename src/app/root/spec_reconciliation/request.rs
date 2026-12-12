use crate::harness::{ExecutionMode, LiveProgress, PlanningRequest};
use std::sync::{Arc, atomic::AtomicBool, mpsc};
pub(in crate::app::root::spec_reconciliation) struct RequestInputs<'a> {
    pub task: &'a str,
    pub workspace_uid: String,
    pub snapshot: &'a crate::core::lifecycle::PlanSnapshotV1,
    pub decision_refs: Vec<String>,
    pub verified_refs: Vec<String>,
    pub evidence_manifest: Vec<crate::harness::prompt_catalog::EvidenceItem>,
    pub repository: std::path::PathBuf,
    pub cancel: Arc<AtomicBool>,
    pub spec_sha256: String,
}

pub(in crate::app::root::spec_reconciliation) fn build_request(
    inputs: RequestInputs<'_>,
) -> Result<
    (
        PlanningRequest,
        crate::harness::prompt_catalog::OutputValidationContext<'static>,
        String,
    ),
    String,
> {
    use crate::harness::prompt_catalog::{PromptRole, RoleInputV1, RolePayloadV1};
    let RequestInputs {
        task,
        workspace_uid,
        snapshot,
        decision_refs,
        verified_refs,
        evidence_manifest,
        repository,
        cancel,
        spec_sha256,
    } = inputs;
    let evidence_ids = evidence_manifest
        .iter()
        .map(|item| item.id.clone())
        .collect();
    let requirement_ids = snapshot
        .requirements
        .iter()
        .map(|requirement| requirement.stable_id.clone())
        .collect::<Vec<_>>();
    let rendered = crate::harness::prompt_catalog::render(&RoleInputV1 {
        role: PromptRole::SpecReconciler,
        workspace_uid,
        feature_uid: snapshot.feature_uid.clone(),
        task_uid: Some(task.to_owned()),
        original_goal: snapshot.intent.clone(),
        approved_spec_ref: Some(snapshot.uid.clone()),
        approved_spec_hash: Some(snapshot.content_hash.clone()),
        decision_refs,
        evidence_manifest,
        execution_policy_ref: "spec-reconciliation/application-gated/v1".into(),
        output_schema_version: PromptRole::SpecReconciler.output_schema_version().into(),
        payload: RolePayloadV1::SpecSync {
            approved_requirements: snapshot
                .requirements
                .iter()
                .map(|requirement| format!("{}: {}", requirement.stable_id, requirement.text))
                .collect(),
            verified_implementation_refs: verified_refs,
        },
    })
    .map_err(|error| error.to_string())?;
    let context = crate::harness::prompt_catalog::OutputValidationContext {
        expected_subject_hash: None,
        evidence_ids,
        required_requirements: requirement_ids,
        ..Default::default()
    };
    let (progress_tx, _progress_rx) = mpsc::channel::<LiveProgress>();
    Ok((
        PlanningRequest {
            investigation_authorization: None,
            mode: ExecutionMode::Reconciliation,
            task_id: Some(task.to_owned()),
            execution_workspace: None,
            destination_sha: None,
            authorization_verifier: None,
            prompt_manifest: Some(rendered.manifest),
            reasoning_level: "high".into(),
            telemetry_phase: Some("spec_reconciliation".into()),
            repo_root: repository,
            runtime_config_source: None,
            prompt_body: rendered.user,
            system_instructions: rendered.system,
            timeout: crate::core::turn::configured_turn_timeout(),
            progress_tx,
            cancel,
            review_identity: None,
            selected_reference: None,
            planner_reference_context: None,
            computer_use: None,
        },
        context,
        spec_sha256,
    ))
}
