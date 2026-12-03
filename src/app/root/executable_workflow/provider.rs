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
    path: &str,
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
        computer_use: None,
    };
    invoke_prepared(call.store, harness, request, path)
}

pub(in crate::app::root) fn invoke_prepared(
    store: &PlanningStore,
    harness: &dyn AiHarness,
    mut request: PlanningRequest,
    path: &str,
) -> anyhow::Result<String> {
    let (progress, updates) = mpsc::channel();
    request.progress_tx = progress;
    let (output, calls) = std::thread::scope(|scope| {
        let observer = scope.spawn(move || {
            let mut progress = LiveProgress::default();
            for update in updates {
                progress.update(update);
            }
            progress.model_calls
        });
        let result = harness.execute(&request);
        drop(request);
        (result, observer.join())
    });
    let calls = calls.map_err(|_| anyhow::anyhow!("workflow usage observer stopped"))?;
    store.atomic_create(format!("{path}/usage.json"), &serde_json::to_vec(&calls)?)?;
    let response = output
        .map_err(|error| anyhow::anyhow!(error.detail()))?
        .final_text;
    anyhow::ensure!(
        response.len() <= 1024 * 1024,
        "workflow provider response exceeds limit"
    );
    store.atomic_create(format!("{path}/response.txt"), response.as_bytes())?;
    Ok(response)
}
