//! One bounded Planner v4 pass following a successfully reconciled clarification.
use crate::harness::{AiHarness, ExecutionMode, LiveProgress, PlanningRequest};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

mod prompt;
mod repository_evidence;
use prompt::render;

pub(crate) struct ClarificationPlanner {
    result: mpsc::Receiver<Result<crate::harness::prompt_catalog::PlannerOutputV2, String>>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PassMode {
    ClarificationContinuation,
    ReadinessAssessment,
}

impl ClarificationPlanner {
    pub(crate) fn start(
        project: &super::session::Project,
        feature_uid: String,
        plan_revision: u64,
        pass_mode: PassMode,
        harness: Box<dyn AiHarness>,
    ) -> Self {
        Self::start_with_reference_support(
            project,
            feature_uid,
            plan_revision,
            pass_mode,
            harness,
            crate::artifacts::reference_selection::supported_platform(),
        )
    }

    pub(crate) fn start_with_reference_support(
        project: &super::session::Project,
        feature_uid: String,
        plan_revision: u64,
        pass_mode: PassMode,
        harness: Box<dyn AiHarness>,
        reference_support: bool,
    ) -> Self {
        let (progress_tx, _progress_rx) = mpsc::channel::<LiveProgress>();
        let (done_tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let prepared = (if reference_support {
            crate::core::source_workspace::PlanningSource::for_feature(
                &project.state.planning_store,
                &project.planning_work,
                &feature_uid,
                plan_revision,
                &project.state.repo_root,
            )
        } else {
            Ok(None)
        })
        .and_then(|source| {
            let feature_id = project
                .state
                .active_features
                .iter()
                .find(|(_, markdown)| {
                    crate::domain::ArtifactIdentity::from_markdown(markdown)
                        .ok()
                        .flatten()
                        .is_some_and(|identity| identity.uid == feature_uid)
                })
                .map(|(id, _)| id.clone())
                .ok_or_else(|| "the clarified feature is no longer active".to_owned())?;
            let current_spec_revision = spec_revision(project, &feature_uid).ok();
            let selected_reference = match &source {
                Some(source) => super::planner_reference::selected_for_pass(
                    project,
                    &feature_uid,
                    &source.workspace_ref(project.state.planning_store.project_id),
                    current_spec_revision.as_deref(),
                )?
                .map(Arc::new),
                None => {
                    if crate::artifacts::reference_selection::has_selection_for_feature(
                        &project.state.planning_store,
                        &feature_uid,
                        &feature_id,
                    )? {
                        return Err("Selected Planner reference cannot be used on this unsupported source route".into());
                    }
                    None
                },
            };
            let planner_reference_context = selected_reference
                .as_ref()
                .map(|_| super::planner_reference::binding_for_planner(project, &feature_uid))
                .transpose()?
                .map(|(binding, _)| binding);
            Ok((
                render(
                    project,
                    &feature_uid,
                    plan_revision,
                    source.as_ref(),
                    pass_mode,
                )?,
                source,
                selected_reference,
                planner_reference_context,
            ))
        });
        let store = project.state.planning_store.clone();
        let repo_root = project.state.repo_root.clone();
        std::thread::spawn(move || {
            let outcome = (|| {
                let ((rendered, validation), source, selected_reference, planner_reference_context) =
                    prepared?;
                let (repo_root, workspace, mode) = match source {
                    Some(source) => {
                        let (checkout, workspace) =
                            source.checkout(&store, &repo_root, worker_cancel.clone())?;
                        (checkout, Some(workspace), ExecutionMode::Planning)
                    }
                    None => (repo_root, None, ExecutionMode::ReadOnlyAnalysis),
                };
                let request = PlanningRequest {
                    investigation_authorization: None,
                    mode,
                    destination_sha: None,
                    task_id: workspace.as_ref().map(|w| w.task_id.clone()),
                    execution_workspace: workspace,
                    prompt_manifest: Some(rendered.manifest.clone()),
                    reasoning_level: "high".into(),
                    telemetry_phase: None,
                    repo_root,
                    runtime_config_source: None,
                    prompt_body: rendered.user,
                    system_instructions: rendered.system,
                    timeout: crate::core::turn::configured_turn_timeout(),
                    progress_tx,
                    cancel: worker_cancel,

                    authorization_verifier: None,
                    review_identity: None,
                    selected_reference,
                    planner_reference_context,
                    computer_use: None,
                };
                if request.cancel.load(Ordering::Relaxed) {
                    return Err("clarification planning was cancelled".into());
                }
                let response = harness.execute(&request).map_err(|error| error.detail())?;
                let crate::harness::prompt_catalog::RoleOutputV1::PlannerV3(output) =
                    crate::harness::prompt_catalog::validate_output_with_context(
                        crate::harness::prompt_catalog::PromptRole::PlannerV8,
                        &response.final_text,
                        &validation,
                    )?
                else {
                    return Err("planner returned an unexpected schema".into());
                };
                let mut output = output;
                output.validate()?;
                restrict_output_to_pass_mode(&mut output, pass_mode);
                Ok(output)
            })();
            let _ = done_tx.send(outcome);
        });
        Self { result, cancel }
    }

    pub(crate) fn take_result(
        &self,
    ) -> Option<Result<crate::harness::prompt_catalog::PlannerOutputV2, String>> {
        self.result.try_recv().ok()
    }

    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn restrict_output_to_pass_mode(
    output: &mut crate::harness::prompt_catalog::PlannerOutputV2,
    mode: PassMode,
) {
    if mode == PassMode::ReadinessAssessment {
        output.resolved_questions.clear();
    }
}

impl Drop for ClarificationPlanner {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub(crate) fn spec_revision(
    project: &super::session::Project,
    feature_uid: &str,
) -> Result<String, String> {
    let (feature_id, markdown) = project
        .state
        .active_features
        .iter()
        .find(|(_, markdown)| {
            crate::domain::ArtifactIdentity::from_markdown(markdown)
                .ok()
                .flatten()
                .is_some_and(|identity| identity.uid == feature_uid)
        })
        .ok_or_else(|| "the clarified feature is no longer active".to_owned())?;
    spec_revision_for_markdown(
        &project.state.planning_store,
        feature_uid,
        feature_id,
        markdown,
    )
}

pub(crate) fn spec_revision_for_markdown(
    store: &crate::artifacts::planning_store::PlanningStore,
    feature_uid: &str,
    feature_id: &str,
    markdown: &str,
) -> Result<String, String> {
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "the clarified feature has no stable identity".to_owned())?;
    if identity.uid != feature_uid {
        return Err("the clarified feature identity changed".into());
    }
    let contract = crate::core::workflow::feature_contract(markdown);
    crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        store, feature_id, &identity, markdown, &contract,
    )
    .map(|snapshot| snapshot.spec_revision)
}

mod persist;
pub(crate) use persist::persist;

#[cfg(test)]
mod tests {
    use super::{PassMode, restrict_output_to_pass_mode};

    #[test]
    fn readiness_assessment_does_not_apply_model_question_resolutions() {
        let mut output = crate::harness::prompt_catalog::PlannerOutputV2 {
            proposed_questions: Vec::new(),
            resolved_questions: vec![crate::harness::prompt_catalog::TechnicalResolutionV1 {
                question_uid: "question-1".into(),
                decision: "a technical choice".into(),
                rationale: "repository evidence".into(),
                selected_option_id: None,
                evidence_refs: vec!["assigned-repository:feature-1".into()],
            }],
            draft_changes: Vec::new(),
            readiness: crate::harness::prompt_catalog::ReadinessV2 {
                ready: false,
                blockers: Vec::new(),
                evidence: Vec::new(),
                assessed_axes: Vec::new(),
                acceptance_tests: Vec::new(),
            },
        };

        restrict_output_to_pass_mode(&mut output, PassMode::ReadinessAssessment);
        assert!(output.resolved_questions.is_empty());
    }

    #[test]
    fn clarification_continuation_keeps_supported_question_resolutions() {
        let mut output = crate::harness::prompt_catalog::PlannerOutputV2 {
            proposed_questions: Vec::new(),
            resolved_questions: vec![crate::harness::prompt_catalog::TechnicalResolutionV1 {
                question_uid: "question-1".into(),
                decision: "a technical choice".into(),
                rationale: "repository evidence".into(),
                selected_option_id: None,
                evidence_refs: vec!["assigned-repository:feature-1".into()],
            }],
            draft_changes: Vec::new(),
            readiness: crate::harness::prompt_catalog::ReadinessV2 {
                ready: false,
                blockers: Vec::new(),
                evidence: Vec::new(),
                assessed_axes: Vec::new(),
                acceptance_tests: Vec::new(),
            },
        };

        restrict_output_to_pass_mode(&mut output, PassMode::ClarificationContinuation);
        assert_eq!(output.resolved_questions.len(), 1);
    }
}
