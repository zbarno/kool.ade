use crate::artifacts::planning_store::PlanningStore;
use crate::core::lifecycle::{LifecycleStore, TaskEvent, TaskPhase};
use sha2::Digest as _;

#[cfg(test)]
#[path = "task_progress/tests.rs"]
mod tests;

fn repair_begin_event(task: &crate::core::lifecycle::TaskRecord) -> TaskEvent {
    if task.can_begin_consolidated_repair() {
        TaskEvent::BeginConsolidatedRepair
    } else {
        TaskEvent::BeginRepair
    }
}

pub(in crate::core::implementation) fn record_implementation_finished(
    planning_store: &PlanningStore,
    planning_item_uid: &str,
    code_sha256: &str,
) -> anyhow::Result<()> {
    let store = LifecycleStore::new(planning_store);
    let Some(mut task) = store.task_for_planning_item(planning_item_uid)? else {
        return Ok(());
    };
    if authenticated_corrective_candidate_replay(&task, code_sha256) {
        return Ok(());
    }
    if task.corrective_plan.is_some()
        && (task.implementation_sha256.as_deref() == Some(code_sha256)
            || task
                .review_history
                .iter()
                .any(|review| review.subject_sha256 == code_sha256))
    {
        anyhow::bail!(
            "corrective implementation must differ from every historically reviewed diff"
        );
    }
    if task.implementation_sha256.as_deref() == Some(code_sha256) {
        return Ok(());
    }
    let task_namespace = uuid::Uuid::parse_str(&task.task_uid)?;
    let event_uid = |stage: &str| {
        uuid::Uuid::new_v5(
            &task_namespace,
            format!("implementation-progress:v1:{stage}:{code_sha256}").as_bytes(),
        )
        .hyphenated()
        .to_string()
    };
    if task.phase == TaskPhase::Ready {
        task = store.apply_task_event(
            &task.task_uid,
            task.revision,
            &event_uid("start"),
            TaskEvent::Start,
        )?;
    }
    if task.phase == TaskPhase::Repairing {
        task = store.apply_task_event(
            &task.task_uid,
            task.revision,
            &event_uid("repair"),
            repair_begin_event(&task),
        )?;
    }
    if task.phase == TaskPhase::Running {
        store.apply_task_event(
            &task.task_uid,
            task.revision,
            &event_uid("finished"),
            TaskEvent::ImplementationFinished {
                code_sha256: code_sha256.to_owned(),
            },
        )?;
        return Ok(());
    }
    anyhow::bail!(
        "verified implementation cannot advance lifecycle task from {:?} with a different code hash",
        task.phase
    )
}

pub(in crate::core::implementation) fn resume_saved_corrective_candidate(
    planning_store: &PlanningStore,
    dir: &std::path::Path,
    state: &crate::core::implementation::Implementation,
    runner: &crate::core::implementation::Runner,
) -> anyhow::Result<bool> {
    if !matches!(
        state.status,
        crate::core::implementation::ImplementationStatus::ReadyToPublish
            | crate::core::implementation::ImplementationStatus::Preparing
    ) {
        return Ok(false);
    }
    let Some(planning_item_uid) = state.task_uid.as_deref() else {
        return Ok(false);
    };
    let store = LifecycleStore::new(planning_store);
    let Some(task) = store.task_for_planning_item(planning_item_uid)? else {
        return Ok(false);
    };
    if !matches!(task.phase, TaskPhase::Repairing | TaskPhase::Running)
        || task.corrective_plan.is_none()
        || !task
            .consolidated_repair
            .as_ref()
            .is_some_and(|authorization| {
                authorization.consumed && authorization.corrective_plan.is_some()
            })
    {
        return Ok(false);
    }
    let expected_head = state
        .verified_head
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("saved corrective candidate has no verified head"))?;
    anyhow::ensure!(
        runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == expected_head
            && runner
                .git(
                    &state.task_repository,
                    &["status", "--porcelain", "--untracked-files=all"],
                )?
                .is_empty(),
        "saved corrective candidate changed before lifecycle recovery"
    );
    let diff_path = dir.join("code-review-subject.patch");
    runner.git_to_file_bounded(
        &state.task_repository,
        &["diff", "--binary", &format!("{}...HEAD", state.base_commit)],
        &diff_path,
        crate::core::implementation::MAX_REVIEW_DIFF_BYTES,
    )?;
    let code_sha256 = format!("{:x}", sha2::Sha256::digest(std::fs::read(diff_path)?));
    record_implementation_finished(planning_store, planning_item_uid, &code_sha256)?;
    Ok(true)
}

fn authenticated_corrective_candidate_replay(
    task: &crate::core::lifecycle::TaskRecord,
    code_sha256: &str,
) -> bool {
    corrective_candidate_replay_matches(
        task.phase,
        task.corrective_plan.is_some(),
        task.consolidated_repair
            .as_ref()
            .is_some_and(|authorization| authorization.consumed),
        task.consolidated_repair
            .as_ref()
            .is_some_and(|authorization| authorization.corrective_plan.is_some()),
        task.implementation_sha256.as_deref(),
        code_sha256,
    )
}

fn corrective_candidate_replay_matches(
    phase: TaskPhase,
    has_plan: bool,
    grant_consumed: bool,
    grant_has_plan: bool,
    recorded_hash: Option<&str>,
    candidate_hash: &str,
) -> bool {
    phase == TaskPhase::ReReview
        && has_plan
        && grant_consumed
        && grant_has_plan
        && recorded_hash == Some(candidate_hash)
}
