use crate::{
    artifacts::planning_store::PlanningStore,
    execution::contract::WorkspaceRef,
    harness::{
        AiHarness, ExecutionMode, LiveProgress, PlanningRequest, prompt_catalog::RenderedPrompt,
    },
};
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool, mpsc},
};

pub(super) struct ProviderCall<'a> {
    pub store: &'a PlanningStore,
    pub repo: &'a Path,
    pub workspace: &'a WorkspaceRef,
    pub cancel: &'a Arc<AtomicBool>,
}
pub(super) fn invoke(
    call: ProviderCall<'_>,
    harness: &dyn AiHarness,
    rendered: &RenderedPrompt,
    attempt: &crate::core::executable_workflow::usage::ProviderAttempt,
    phase: &str,
) -> anyhow::Result<String> {
    let (progress_tx, _) = mpsc::channel::<LiveProgress>();
    let request = PlanningRequest {
        mode: ExecutionMode::Manager,
        task_id: Some(call.workspace.task_id.clone()),
        execution_workspace: Some(call.workspace.clone()),
        investigation_authorization: None,
        destination_sha: None,
        authorization_verifier: None,
        prompt_manifest: Some(rendered.manifest.clone()),
        reasoning_level: "high".into(),
        telemetry_phase: Some(phase.into()),
        repo_root: call.repo.to_path_buf(),
        runtime_config_source: None,
        prompt_body: rendered.user.clone(),
        system_instructions: rendered.system.clone(),
        timeout: crate::core::turn::configured_turn_timeout(),
        progress_tx,
        cancel: call.cancel.clone(),
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    };
    invoke_prepared(call.store, harness, request, attempt)
}

pub(in crate::app::root) use crate::harness::workflow_response::invoke_prepared;
