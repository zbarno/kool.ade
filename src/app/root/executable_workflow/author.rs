//! Man.ager authors source against the selected workspace and a controller-owned
//! capability template. Each attempt is claimed before invoking the provider.
use crate::execution::workflow_compiler::InvalidSource;
use crate::{
    artifacts::planning_store::PlanningStore,
    core::executable_workflow::{
        DefinitionKey, PlannedGraph, SourceFile, StoredDefinition, WorkflowSource, discovery,
    },
    execution::contract::WorkspaceRef,
    harness::{AiHarness, ExecutionMode, LiveProgress, PlanningRequest, prompt_catalog::*},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use uuid::Uuid;

pub(super) struct Assignment {
    pub store: PlanningStore,
    pub repo: PathBuf,
    pub workspace: WorkspaceRef,
    pub key: DefinitionKey,
    pub execution: Uuid,
    pub goal: String,
}

impl Assignment {
    pub(super) fn run(
        self,
        harness: Box<dyn AiHarness>,
        cancelled: Arc<AtomicBool>,
    ) -> anyhow::Result<()> {
        let mut diagnostics = Vec::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        for attempt in 1..=3 {
            anyhow::ensure!(
                !cancelled.load(Ordering::Acquire),
                "workflow generation cancelled"
            );
            let role = PromptRole::WorkflowAuthor;
            let input = RoleInputV1 {
                role, workspace_uid: self.workspace.project_id.clone(), feature_uid:self.workspace.task_id.clone(),
                task_uid:Some(self.workspace.task_id.clone()),original_goal:self.goal.clone(),
                approved_spec_ref:None, approved_spec_hash:None,decision_refs:vec![],evidence_manifest:vec![],
                execution_policy_ref:"workflow-discovery/v1".into(),output_schema_version:role.output_schema_version().into(),
                payload:RolePayloadV1::WorkflowAuthor { phase:SourceFile::Planning, template_id:discovery::TEMPLATE.into(),
                    capability_contract:vec!["One activity with capability fixture.discover, no inputs and one artifact_ref output. Use a display_name that reflects the request.".into()],
                    required_gates:vec!["One approval, kind fixture_review, depending on discovery with subject=discovery.output(\"artifact_ref\"). A complete node depends only on approval and has no outputs.".into()],
                    compiler_diagnostics:diagnostics.clone() },
            };
            let rendered = render(&input).map_err(anyhow::Error::msg)?;
            let path = format!(
                "workflows/definitions/{}/planning/1/generation/{}/{attempt}",
                self.key.task_intent, self.execution
            );
            let marker = serde_json::json!({"schema_version":1,"execution":self.execution,"task_intent":self.key.task_intent,
                "source_sha":self.workspace.source_sha,"manifest":rendered.manifest,"started_at":chrono::Utc::now()});
            self.store.atomic_create(
                format!("{path}/invocation.json"),
                &serde_json::to_vec(&marker)?,
            )?;
            let (progress_tx, updates) = mpsc::channel::<LiveProgress>();
            let request = PlanningRequest {
                mode: ExecutionMode::Manager,
                task_id: Some(self.workspace.task_id.clone()),
                execution_workspace: Some(self.workspace.clone()),
                investigation_authorization: None,
                destination_sha: None,
                authorization_verifier: None,
                prompt_manifest: Some(rendered.manifest.clone()),
                reasoning_level: "high".into(),
                telemetry_phase: Some("workflow_generation".into()),
                repo_root: self.repo.clone(),
                runtime_config_source: None,
                prompt_body: rendered.user,
                system_instructions: rendered.system,
                timeout: crate::core::turn::configured_turn_timeout(),
                progress_tx,
                cancel: cancelled.clone(),
                review_identity: None,
                computer_use: None,
            };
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
            self.store
                .atomic_create(format!("{path}/usage.json"), &serde_json::to_vec(&calls)?)?;
            let response = output
                .map_err(|error| anyhow::anyhow!(error.detail()))?
                .final_text;
            anyhow::ensure!(
                response.len() <= 1024 * 1024,
                "workflow author response exceeds limit"
            );
            self.store
                .atomic_create(format!("{path}/response.txt"), response.as_bytes())?;
            let result = (|| -> anyhow::Result<()> {
                let RoleOutputV1::WorkflowSource(output) = validate_output_with_manifest(
                    &rendered.manifest,
                    &response,
                    &Default::default(),
                )
                .map_err(|error| InvalidSource(error.to_string()))?
                else {
                    anyhow::bail!("unexpected workflow author schema");
                };
                self.store
                    .atomic_create(format!("{path}/planning.py"), output.source.as_bytes())?;
                let candidate = runtime.block_on(crate::execution::workflow_compiler::compile(
                    SourceFile::Planning,
                    &output.source,
                ))?;
                let source = WorkflowSource::new(SourceFile::Planning, &output.source);
                let graph = PlannedGraph::from_compiler(candidate.as_bytes(), &source)
                    .map_err(anyhow::Error::msg)?;
                discovery::DiscoveryPlan::validate(&graph).map_err(InvalidSource)?;
                anyhow::ensure!(
                    !cancelled.load(Ordering::Acquire),
                    "workflow generation cancelled"
                );
                StoredDefinition::create(&self.store, self.key, &output.source, &candidate)?;
                Ok(())
            })();
            match result {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let message = crate::core::context_build::clip_bytes(&error.to_string(), 1000);
                    self.store
                        .atomic_create(format!("{path}/diagnostic.txt"), message.as_bytes())?;
                    if !error.is::<InvalidSource>() {
                        return Err(error);
                    }
                    diagnostics.push(message);
                }
            }
        }
        anyhow::bail!(
            "workflow generation exhausted its two repairs: {}",
            diagnostics
                .last()
                .map(String::as_str)
                .unwrap_or("no diagnostic")
        )
    }
}
