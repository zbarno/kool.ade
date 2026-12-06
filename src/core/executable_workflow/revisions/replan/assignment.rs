use super::*;

pub(crate) fn pending_git_intent(
    store: &PlanningStore,
    task: Uuid,
    binding: &PlanningBinding,
    current: Option<&GitIntentV1>,
) -> anyhow::Result<Option<GitIntentV1>> {
    let Some(run) = binding
        .pending_planning_run
        .filter(|_| binding.approved_planning_run.is_some())
    else {
        return Ok(current.cloned());
    };
    let (predecessor, execution) = binding.phase_run(task, SourceFile::Implementation);
    let request: Request = serde_json::from_slice(&store.read(request_path(predecessor, run))?)?;
    anyhow::ensure!(
        request.predecessor == predecessor
            && request.predecessor_execution == execution
            && request.replacement == run,
        "The replacement planning request changed."
    );
    let Some(replacement) = request.replacement_git_intent else {
        return Ok(current.cloned());
    };
    let current =
        current.ok_or_else(|| anyhow::anyhow!("The predecessor Git assignment is unavailable."))?;
    replacement.validate()?;
    anyhow::ensure!(
        binding.git_intent_revision.as_ref() == Some(&current.approval_revision)
            && replacement.repository_id == current.repository_id
            && replacement.publication_mode == current.publication_mode,
        "The replacement Git assignment is outside the approved repository or publication mode."
    );
    Ok(Some(replacement))
}
