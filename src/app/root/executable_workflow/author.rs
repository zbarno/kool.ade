//! Man.ager authors source against the selected workspace and a controller-owned
//! capability template. Each attempt is claimed before invoking the provider.
use crate::execution::workflow_compiler::InvalidSource;
use crate::{
    artifacts::planning_store::PlanningStore,
    core::executable_workflow::{DefinitionKey, PlannedGraph, SourceFile, StoredDefinition},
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
mod attempt;
mod syntax;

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
        self.run_author(harness, cancelled, None)
    }

    pub(super) fn run_author(
        self,
        harness: Box<dyn AiHarness>,
        cancelled: Arc<AtomicBool>,
        predecessor: Option<
            &crate::core::executable_workflow::revisions::generation::RevisionCheckpoint,
        >,
    ) -> anyhow::Result<()> {
        let implementation = self.key.phase == SourceFile::Implementation;
        let template_id = if implementation {
            "feature-implementation-v1"
        } else {
            self.template.id()
        };
        let filename = if implementation {
            "implementation.py"
        } else {
            "planning.py"
        };
        let directory = self.key.directory();
        let current_input = || match predecessor {
            Some(checkpoint) => checkpoint.current_inputs(&self.store),
            None => crate::core::executable_workflow::feature::implementation_input(
                &self.store,
                self.key,
                self.execution,
            ),
        };
        let approval = if implementation {
            let input = current_input()?;
            anyhow::ensure!(
                input.git_intent.source_sha == self.workspace.source_sha,
                "implementation workspace changed"
            );
            let path = format!("{directory}/approved-input.json");
            let bytes = serde_json::to_vec(&input)?;
            match self.store.atomic_create(&path, &bytes) {
                Ok(()) => {}
                Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::AlreadyExists =>
                {
                    anyhow::ensure!(
                        self.store.read(path)? == bytes,
                        "implementation input has changed"
                    )
                }
                Err(error) => return Err(error.into()),
            }
            match StoredDefinition::load_for_execution(&self.store, self.key) {
                Ok(_) => return Ok(()),
                Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            Some(input)
        } else {
            None
        };
        let mut diagnostics = Vec::new();
        let mut repair_diagnostics = Vec::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        for attempt in 1u8..=3 {
            anyhow::ensure!(
                !cancelled.load(Ordering::Acquire),
                "workflow generation cancelled"
            );
            let role = PromptRole::WorkflowAuthor;
            let (capabilities, gates) = match (implementation, self.template) {
                (true, _) => (
                    "Use workspace.prepare(plan=w.input('approved_plan')) followed by implementation.decompose with the same plan input; both use inputs dictionaries. Add task_group(task_source=decomposition.output('task_graph_ref'), agent_role='implementation', max_parallel=3). Chain depends_on explicitly throughout.",
                    "Use repair_loop(validation_recipe='project_quality_gates', repair_role='implementation', subject=group.output('merged_work_ref'), max_attempts=3), then review_loop(reviewer_role='code_reviewer', remediation_role='implementation', subject=validation.output('validated_work_ref'), max_attempts=3). Activity qa.execute_required takes inputs.review=review.output('evidence_ref'); specification.reconcile takes inputs.plan and inputs.qa_evidence=qa.output('evidence_ref'); github.publish_pr_if_authorized takes inputs.review, qa, reconciliation from review.evidence_ref, qa.evidence_ref, reconciliation.result_ref. After publication, add an activity github.observe_checks taking inputs.pr=publication.output('pull_request_ref'). Complete with outputs.pr_ref from publication.pull_request_ref and outputs.hosted_checks_ref from the observation's hosted_checks_ref. This reports a hosted snapshot without approving a merge.",
                ),
                (false, crate::core::executable_workflow::PlanningTemplate::Discovery) => (
                    "One activity with capability fixture.discover, no inputs and one artifact_ref output. Use a display_name that reflects the request.",
                    "One approval, kind fixture_review, depending on discovery with subject=discovery.output(\"artifact_ref\"). A complete node depends only on approval and has no outputs.",
                ),
                (false, crate::core::executable_workflow::PlanningTemplate::Feature) => (
                    "Inspect repository.inspect with inputs.intent=w.input('task_intent'); then manager agent specification.generate with inputs.request=w.input('request') and inputs.context from inspection artifact_ref; then manager agent planning.generate with inputs.specification from specification artifact_ref. Use request-specific display names and explicit depends_on links.",
                    "Review the plan artifact_ref using review_loop with reviewer_role='independent_plan_reviewer', remediation_role='manager', max_attempts=3. Approval kind implementation_plan consumes the review approved_artifact_ref. Complete with outputs approved_plan and approval_receipt from the approval's approved_artifact_ref and receipt_ref.",
                ),
            };
            let input = RoleInputV1 {
                role,
                workspace_uid: self.workspace.project_id.clone(),
                feature_uid: approval
                    .as_ref()
                    .map(|a| a.snapshot.feature_uid.clone())
                    .unwrap_or_else(|| self.workspace.task_id.clone()),
                task_uid: Some(self.workspace.task_id.clone()),
                original_goal: self.goal.clone(),
                approved_spec_ref: approval.as_ref().map(|a| a.snapshot.uid.clone()),
                approved_spec_hash: approval.as_ref().map(|a| a.snapshot.content_hash.clone()),
                decision_refs: approval
                    .iter()
                    .map(|a| a.operator_receipt.receipt_uid.clone())
                    .collect(),
                evidence_manifest: approval
                    .as_ref()
                    .map(|a| approved_evidence(a, &self.workspace.project_id))
                    .transpose()?
                    .unwrap_or_default(),
                execution_policy_ref: template_id.into(),
                output_schema_version: role.output_schema_version().into(),
                payload: RolePayloadV1::WorkflowAuthor {
                    phase: self.key.phase,
                    template_id: template_id.into(),
                    capability_contract: vec![capabilities.into()],
                    required_gates: vec![gates.into()],
                    compiler_diagnostics: diagnostics.clone(),
                    repair_diagnostics: repair_diagnostics.clone(),
                },
            };
            use crate::core::executable_workflow::usage::{ProviderAttempt, ProviderOperation};
            let attempt_number = u32::from(attempt);
            let invocation = ProviderAttempt {
                definition: self.key,
                execution: self.execution,
                operation: if predecessor.is_some() {
                    ProviderOperation::Revise {
                        attempt: attempt_number,
                    }
                } else {
                    ProviderOperation::Generate {
                        attempt: attempt_number,
                    }
                },
            };
            let path = invocation.directory();
            let rendered = syntax::render_attempt(&self.store, &path, input)?;
            if let Some(accepted) = &approval {
                anyhow::ensure!(
                    &current_input()? == accepted,
                    "authorization changed before implementation workflow generation"
                );
            }
            let response =
                self.invoke_attempt(&invocation, harness.as_ref(), &rendered, &cancelled)?;
            let mut code = WorkflowDiagnosticCode::ResponseSchema;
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
                attempt::preserve(
                    &self.store,
                    &format!("{path}/{filename}"),
                    output.source.as_bytes(),
                )?;
                code = WorkflowDiagnosticCode::SourceCompilation;
                let (candidate, graph) =
                    runtime.block_on(crate::execution::workflow_compiler::compile_candidate(
                        self.key.phase,
                        &output.source,
                    ))?;
                if graph.template() != template_id {
                    code = WorkflowDiagnosticCode::TemplateMismatch;
                    return Err(InvalidSource(
                        "returned template differs from the assigned phase".into(),
                    )
                    .into());
                }
                anyhow::ensure!(
                    !cancelled.load(Ordering::Acquire),
                    "workflow generation cancelled"
                );
                code = attempt::contract_diagnostic(&graph, implementation);
                graph
                    .validate_phase_contract(self.key.phase)
                    .map_err(InvalidSource)?;
                use sha2::{Digest, Sha256};
                let origin = crate::core::executable_workflow::GenerationOrigin {
                    execution: self.execution,
                    attempt: attempt.try_into()?,
                    invocation_sha256: format!(
                        "{:x}",
                        Sha256::digest(self.store.read(format!("{path}/invocation.json"))?)
                    ),
                    validator_version: 1,
                    reason: match predecessor {
                        Some(checkpoint) => checkpoint.reason.clone(),
                        None if implementation => {
                            "Generate implementation workflow for the approved plan".into()
                        }
                        None => "Generate planning workflow for the assigned task".into(),
                    },
                };
                let save = || {
                    StoredDefinition::create_authored(
                        &self.store,
                        self.key,
                        &output.source,
                        &candidate,
                        origin,
                    )
                };
                if let Some(accepted) = &approval {
                    let revision = self.store.revision()?;
                    anyhow::ensure!(
                        &current_input()? == accepted,
                        "authorization changed during implementation workflow generation"
                    );
                    self.store.with_consistent_read(|| -> anyhow::Result<()> {
                        anyhow::ensure!(
                            self.store.revision()? == revision,
                            "planning state changed before saving implementation workflow"
                        );
                        save()?;
                        Ok(())
                    })?;
                } else {
                    save()?;
                }
                Ok(())
            })();
            match result {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let message = crate::core::context_build::clip_bytes(&error.to_string(), 1000);
                    if error.is::<InvalidSource>()
                        && let Some(recorded) =
                            attempt::repair_diagnostic(&self.store, &path, attempt, code, &message)?
                    {
                        repair_diagnostics.push(recorded);
                    }
                    attempt::preserve(
                        &self.store,
                        &format!("{path}/diagnostic.txt"),
                        message.as_bytes(),
                    )?;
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

fn approved_evidence(
    approval: &crate::core::executable_workflow::feature::ImplementationInput,
    workspace: &str,
) -> anyhow::Result<Vec<EvidenceItem>> {
    let serialized = serde_json::to_string(approval)?;
    let mut remaining = serialized.as_str();
    let mut evidence = Vec::new();
    while !remaining.is_empty() {
        let (chunk, rest) =
            remaining.split_at(remaining.floor_char_boundary(remaining.len().min(16 * 1024)));
        evidence.push(EvidenceItem {
            id: format!("approved-plan-{}", evidence.len() + 1),
            workspace_uid: workspace.into(),
            origin: EvidenceOrigin::Tool,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: approval.snapshot.content_hash.clone(),
            content: chunk.into(),
        });
        remaining = rest;
    }
    Ok(evidence)
}
