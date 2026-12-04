//! Man.ager authors source against the selected workspace and a controller-owned
//! capability template. Each attempt is claimed before invoking the provider.
use crate::execution::workflow_compiler::InvalidSource;
use crate::{
    artifacts::planning_store::PlanningStore,
    core::executable_workflow::{
        DefinitionKey, PlannedGraph, SourceFile, StoredDefinition, WorkflowSource,
    },
    execution::contract::WorkspaceRef,
    harness::{AiHarness, prompt_catalog::*},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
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
    pub template: crate::core::executable_workflow::PlanningTemplate,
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
            let (capabilities, gates) = match self.template {
                crate::core::executable_workflow::PlanningTemplate::Discovery => (
                    "One activity with capability fixture.discover, no inputs and one artifact_ref output. Use a display_name that reflects the request.",
                    "One approval, kind fixture_review, depending on discovery with subject=discovery.output(\"artifact_ref\"). A complete node depends only on approval and has no outputs.",
                ),
                crate::core::executable_workflow::PlanningTemplate::Feature => (
                    "Inspect repository.inspect with inputs.intent=w.input('task_intent'); then manager agent specification.generate with inputs.request=w.input('request') and inputs.context from inspection artifact_ref; then manager agent planning.generate with inputs.specification from specification artifact_ref. Use request-specific display names and explicit depends_on links.",
                    "Review the plan artifact_ref using review_loop with reviewer_role='independent_plan_reviewer', remediation_role='manager', max_attempts=3. Approval kind implementation_plan consumes the review approved_artifact_ref. Complete with outputs approved_plan and approval_receipt from the approval's approved_artifact_ref and receipt_ref.",
                ),
            };
            let input = RoleInputV1 {
                role,
                workspace_uid: self.workspace.project_id.clone(),
                feature_uid: self.workspace.task_id.clone(),
                task_uid: Some(self.workspace.task_id.clone()),
                original_goal: self.goal.clone(),
                approved_spec_ref: None,
                approved_spec_hash: None,
                decision_refs: vec![],
                evidence_manifest: vec![],
                execution_policy_ref: self.template.id().into(),
                output_schema_version: role.output_schema_version().into(),
                payload: RolePayloadV1::WorkflowAuthor {
                    phase: SourceFile::Planning,
                    template_id: self.template.id().into(),
                    capability_contract: vec![capabilities.into()],
                    required_gates: vec![gates.into()],
                    compiler_diagnostics: diagnostics.clone(),
                },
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
            let response = super::provider::invoke(
                super::provider::ProviderCall {
                    store: &self.store,
                    repo: &self.repo,
                    workspace: &self.workspace,
                    cancel: &cancelled,
                },
                harness.as_ref(),
                &rendered,
                &path,
                "workflow_generation",
            )?;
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
                if graph.template() != self.template.id() {
                    return Err(InvalidSource(
                        "returned template differs from the assigned phase".into(),
                    )
                    .into());
                }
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
