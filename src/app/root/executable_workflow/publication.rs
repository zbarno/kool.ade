use super::*;
use crate::core::executable_workflow::PlanningBinding;

pub(super) fn start(
    project: &mut Project,
    uid: &str,
    binding: &PlanningBinding,
    key: DefinitionKey,
    subject: &str,
) -> anyhow::Result<Option<PlanningStage>> {
    let execution = binding.execution;
    let controller = &mut project.activity.planning_workflow;
    let delay = if matches!(binding.stage, PlanningStage::PublicationPending { .. }) {
        60
    } else {
        5
    };
    controller
        .group_checks
        .insert(execution, Instant::now() + Duration::from_secs(delay));
    let store = project.state.planning_store.clone();
    if !feature::publication::approval_recorded(&store, key, execution)? {
        return Ok(None);
    }
    let code = project.state.repo_root.clone();
    let subject = subject.to_owned();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let handle = std::thread::Builder::new()
        .name("workflow-pr-publication".into())
        .spawn(move || {
            match feature::publication::deliver(
                &store,
                &code,
                key,
                execution,
                &subject,
                worker_cancel,
            ) {
                Ok(stage) => Ok(stage),
                Err(error) => Ok(PlanningStage::PublicationPending {
                    subject,
                    reason: crate::error::redact_secrets(&error.to_string())
                        .chars()
                        .take(2048)
                        .collect(),
                }),
            }
        })?;
    controller.worker = Some(Worker {
        task: uid.into(),
        binding: binding.clone(),
        cancel,
        handle: Some(handle),
    });
    Ok(None)
}
