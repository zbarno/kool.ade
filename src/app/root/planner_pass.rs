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

impl ClarificationPlanner {
    pub(crate) fn start(
        project: &super::session::Project,
        feature_uid: String,
        plan_revision: u64,
        harness: Box<dyn AiHarness>,
    ) -> Self {
        let (progress_tx, _progress_rx) = mpsc::channel::<LiveProgress>();
        let (done_tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let prepared = crate::core::source_workspace::AssignedSource::for_feature(
            &project.state.planning_store,
            &project.planning_work,
            &feature_uid,
        )
        .and_then(|source| {
            Ok((
                render(project, &feature_uid, plan_revision, source.as_ref())?,
                source,
            ))
        });
        let store = project.state.planning_store.clone();
        let repo_root = project.state.repo_root.clone();
        std::thread::spawn(move || {
            let outcome = (|| {
                let ((rendered, validation), source) = prepared?;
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
                    computer_use: None,
                };
                if request.cancel.load(Ordering::Relaxed) {
                    return Err("clarification planning was cancelled".into());
                }
                let response = harness.execute(&request).map_err(|error| error.detail())?;
                let crate::harness::prompt_catalog::RoleOutputV1::PlannerV3(output) =
                    crate::harness::prompt_catalog::validate_output_with_context(
                        crate::harness::prompt_catalog::PromptRole::PlannerV7,
                        &response.final_text,
                        &validation,
                    )?
                else {
                    return Err("planner returned an unexpected schema".into());
                };
                output.validate()?;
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
