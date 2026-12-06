use super::*;
pub(super) fn transition(project: &mut Project, uid: &str, result: anyhow::Result<PlanningStage>) {
    let Some(work) = project.planning_work.iter_mut().find(|w| w.uid == uid) else {
        return;
    };
    let Some(binding) = &mut work.planning_workflow else {
        return;
    };
    if result.as_ref().is_ok_and(|stage| stage == &binding.stage) {
        return;
    }
    let (stage, status, detail) = match result {
        Ok(PlanningStage::AwaitingAuthorRoute { phase, reason }) => {
            let detail = format!("{reason} Workflow generation will resume when the coding tool is available.");
            (PlanningStage::AwaitingAuthorRoute { phase, reason }, WorkStatus::NeedsAttention, detail)
        }
        Ok(PlanningStage::Running) => (
            PlanningStage::Running,
            WorkStatus::InProgress,
            "Running the planning workflow.".into(),
        ),
        Ok(stage @ PlanningStage::Review { .. }) => (
            stage,
            WorkStatus::InReview,
            "Review the discovery report in Planning workflow.".into(),
        ),
        Ok(stage @ PlanningStage::PlanReviewReady { .. }) => (
            stage,
            WorkStatus::InReview,
            "Planning draft ready for independent review.".into(),
        ),
        Ok(stage @ PlanningStage::NativePlanReview { .. }) => (
            stage,
            WorkStatus::InReview,
            "Open the Review and approve plan card for readiness and confirmation.".into(),
        ),
        Ok(stage @ PlanningStage::AwaitingPlanApproval { .. }) => (
            stage,
            WorkStatus::InReview,
            "Review the approved snapshot in Planning workflow and authorize implementation."
                .into(),
        ),
        Ok(PlanningStage::RuntimeQaRecipeAttention {revision,reason}) => (
            PlanningStage::RuntimeQaRecipeAttention {revision,reason:reason.clone()},WorkStatus::NeedsAttention,reason
        ),
        Ok(PlanningStage::PullRequestOpened {url}) => (PlanningStage::PullRequestOpened {url:url.clone()}, WorkStatus::Done, format!("Reviewed changes are open for review at {url}")),
        Ok(PlanningStage::PublicationPending {subject,reason}) => (PlanningStage::PublicationPending{subject,reason:reason.clone()}, WorkStatus::NeedsAttention, reason),
        Ok(PlanningStage::AwaitingPublication { subject }) => (PlanningStage::AwaitingPublication { subject }, WorkStatus::NeedsAttention, "The reviewed changes are ready for pull request preparation. Publication requires operator authorization.".into()),
        Ok(PlanningStage::AwaitingChildCompletion { remaining }) => (PlanningStage::AwaitingChildCompletion { remaining }, WorkStatus::InProgress, format!("Aggregate QA passed. The feature specification can be reconciled once the remaining child tasks finish ({remaining} pending).")),
        Ok(PlanningStage::SpecificationReconciled) => (PlanningStage::SpecificationReconciled,WorkStatus::InProgress,"The specification was reconciled against the reviewed code and observed QA. Publication authorization is pending.".into()),
        Ok(PlanningStage::SpecificationFindings{sequence}) => (PlanningStage::SpecificationFindings{sequence},WorkStatus::NeedsAttention,format!("Review the specification findings in feature history, revision {sequence}. Publication is waiting.")),
        Ok(PlanningStage::RuntimeQaReported {outcome}) => {
            let (status,detail) = match outcome {
                crate::runtime_qa::QaOutcome::Pass => (WorkStatus::InProgress, "Runtime QA passed. The reviewed revision is ready for specification reconciliation."),
                crate::runtime_qa::QaOutcome::Fail => (WorkStatus::NeedsAttention, "The Runtime QA reviewer requested changes. Open the findings for this revision."),
                crate::runtime_qa::QaOutcome::InfrastructureBlocked => (WorkStatus::NeedsAttention, "Runtime QA reported an infrastructure blocker. Inspect the run evidence."),
                crate::runtime_qa::QaOutcome::Incomplete => (WorkStatus::NeedsAttention, "Runtime QA was incomplete. Inspect the run evidence."),
            };
            (PlanningStage::RuntimeQaReported {outcome},status,detail.into())
        }
        Ok(PlanningStage::RuntimeQaArtifactsReady) => (PlanningStage::RuntimeQaArtifactsReady,WorkStatus::InProgress,
            "The reviewed runtime artifacts passed their build and startup checks. Runtime QA scenarios are pending.".into()),
        Ok(PlanningStage::AwaitingRuntimeQa) => (
            PlanningStage::AwaitingRuntimeQa,
            WorkStatus::InProgress,
            "Awaiting Runtime QA on the reviewed integration commit.".into(),
        ),
        Ok(PlanningStage::WorkReviewed) => (
            PlanningStage::WorkReviewed,
            WorkStatus::InProgress,
            "Independent review of the integrated changes passed.".into(),
        ),
        Ok(PlanningStage::ReviewFindings) => (
            PlanningStage::ReviewFindings,
            WorkStatus::NeedsAttention,
            "The independent reviewer recorded findings on the integrated revision.".into(),
        ),
        Ok(PlanningStage::WorkValidated) => (
            PlanningStage::WorkValidated,
            WorkStatus::InProgress,
            "The integrated changes passed the project quality gates.".into(),
        ),
        Ok(PlanningStage::AwaitingRepairRoute { reason }) => {
            let detail = format!("Waiting for the assigned repair worker. {reason}");
            (PlanningStage::AwaitingRepairRoute { reason }, WorkStatus::InProgress, detail)
        }
        Ok(PlanningStage::ValidationRepairPending) => (PlanningStage::ValidationRepairPending, WorkStatus::InProgress, "Integrated verification failed. A repair is pending for the recorded revision.".into()),
        Ok(PlanningStage::ValidationFailed) => (
            PlanningStage::ValidationFailed,
            WorkStatus::NeedsAttention,
            "Integrated verification failed. Inspect the validation result before repair.".into(),
        ),
        Ok(PlanningStage::WorkIntegrated) => (
            PlanningStage::WorkIntegrated,
            WorkStatus::InProgress,
            "The reviewed child changes are integrated locally and ready for validation.".into(),
        ),
        Ok(PlanningStage::ImplementingTasks) => (
            PlanningStage::ImplementingTasks,
            WorkStatus::InProgress,
            "The task group is active. Follow its implementation tasks on the board.".into(),
        ),
        Ok(PlanningStage::TasksGenerated) => (
            PlanningStage::TasksGenerated,
            WorkStatus::InProgress,
            "The approved task batch is recorded in the implementation workflow.".into(),
        ),
        Ok(PlanningStage::Decomposing) => (
            PlanningStage::Decomposing,
            WorkStatus::InProgress,
            crate::core::planning_work::DECOMPOSITION_DETAIL.into(),
        ),
        Ok(PlanningStage::WorkspacePrepared) => (
            PlanningStage::WorkspacePrepared,
            WorkStatus::InProgress,
            "The implementation workspace is prepared on the assigned revision.".into(),
        ),
        Ok(PlanningStage::ImplementationPlanned) => (
            PlanningStage::ImplementationPlanned,
            WorkStatus::InProgress,
            "The implementation workflow is ready to inspect.".into(),
        ),
        Ok(PlanningStage::PlanApproved) => (
            PlanningStage::PlanApproved,
            WorkStatus::InProgress,
            "The implementation plan was approved.".into(),
        ),
        Ok(PlanningStage::Finished) => (
            PlanningStage::Finished,
            WorkStatus::InReview,
            "Discovery workflow complete. The implementation plan still requires review.".into(),
        ),
        Err(error) => (
            PlanningStage::NeedsAttention,
            WorkStatus::NeedsAttention,
            error.to_string(),
        ),
        _ => return,
    };
    if matches!(
        binding.stage,
        PlanningStage::Decomposing
            | PlanningStage::TasksGenerated
            | PlanningStage::ImplementingTasks
            | PlanningStage::AwaitingPublication { .. }
            | PlanningStage::PublicationPending { .. }
            | PlanningStage::AwaitingRepairRoute { .. }
            | PlanningStage::ValidationRepairPending
            | PlanningStage::WorkIntegrated
            | PlanningStage::WorkValidated
            | PlanningStage::WorkReviewed
            | PlanningStage::AwaitingRuntimeQa
            | PlanningStage::RuntimeQaRecipeAttention { .. }
            | PlanningStage::RuntimeQaArtifactsReady
            | PlanningStage::AwaitingChildCompletion { .. }
            | PlanningStage::SpecificationFindings { .. }
            | PlanningStage::SpecificationReconciled
            | PlanningStage::RuntimeQaReported { .. }
    ) {
        let expected = binding.clone();
        match save_integration_stage(
            &project.state.planning_store,
            uid,
            &expected,
            stage,
            status,
            detail,
        ) {
            Ok(saved) => *work = saved,
            Err(error) => project.activity.pending.push(format!(
                "Could not persist the integration workflow transition: {error}"
            )),
        }
        return;
    }
    let sync = matches!(stage, PlanningStage::NativePlanReview { .. });
    if stage == PlanningStage::PlanApproved && binding.approved_planning_run.is_none() {
        binding.approved_planning_run = Some(binding.planning_run());
        binding.pending_planning_run = None;
    }
    binding.stage = stage;
    work.status = status;
    work.detail = detail;
    if let Err(error) = project.save_planning_work() {
        project.activity.pending_planning_work = true;
        project
            .activity
            .pending
            .push(format!("Could not save workflow progress: {error}"));
    } else if sync {
        let effects = crate::app::root::plan_confirmation_sync::sync_for_announcement(project);
        project.activity.pending.extend(effects.announcements);
    }
}

// Child lifecycle workers append to the same root's history. Apply only the
// observed transition to the latest root, fenced by its binding and revision.
pub(super) fn save_integration_stage(
    store: &crate::artifacts::planning_store::PlanningStore,
    uid: &str,
    expected: &crate::core::executable_workflow::PlanningBinding,
    stage: PlanningStage,
    status: WorkStatus,
    detail: String,
) -> anyhow::Result<crate::core::planning_work::Work> {
    use crate::core::planning_work::{load_one, record_changes};
    let id = Uuid::parse_str(uid)?;
    let _guard = crate::core::writer_gate::acquire();
    let mut root = load_one(store, id)?;
    if root.planning_workflow.as_ref() != Some(expected)
        || root.task_intent_archived_at_ms.is_some()
        || crate::persistence::cancelled_work::load(store)?
            .contains(&crate::persistence::cancelled_work::planning_id(uid))
        || root
            .git_intents
            .get("root")
            .map(|intent| &intent.approval_revision)
            != expected.git_intent_revision.as_ref()
    {
        return Ok(root);
    }
    root.planning_workflow.as_mut().unwrap().stage = stage;
    root.status = status;
    root.detail = detail;
    let (changes, checks) = record_changes(store, &[root])?;
    store.transaction_with_record_revisions(&changes, &checks)?;
    load_one(store, id)
}

pub(crate) fn confirm(
    project: &mut Project,
    key: DefinitionKey,
    execution: Uuid,
    subject: &str,
) -> anyhow::Result<()> {
    let uid = key.task_intent.to_string();
    let work = project
        .planning_work
        .iter()
        .find(|work| work.uid == uid)
        .ok_or_else(|| anyhow::anyhow!("task no longer available"))?;
    anyhow::ensure!(work.task_intent_archived_at_ms.is_none() &&
        !project.cancelled_work.contains(&crate::persistence::cancelled_work::planning_id(&uid))
        && work.planning_workflow.as_ref().is_some_and(|binding|binding.execution==execution &&
            matches!(&binding.stage, PlanningStage::Review{subject:expected} if expected==subject)),
        "the displayed discovery review is no longer active");
    discovery::approve(&project.state.planning_store, key, execution, subject)?;
    transition(project, &uid, Ok(PlanningStage::Running));
    Ok(())
}

pub(crate) fn resume_after_approval(project: &mut Project, key: DefinitionKey) {
    transition(
        project,
        &key.task_intent.to_string(),
        Ok(PlanningStage::Running),
    );
}

pub(super) fn bind_native(
    project: &mut Project,
    key: DefinitionKey,
    uid: &str,
    binding: &crate::core::executable_workflow::PlanningBinding,
    node: &str,
    subject: &str,
) -> anyhow::Result<()> {
    let work = project
        .planning_work
        .iter()
        .find(|work| work.uid == uid)
        .ok_or_else(|| anyhow::anyhow!("task is missing"))?;
    let store = &project.state.planning_store;
    anyhow::ensure!(
        binding.template == PlanningTemplate::Feature,
        "unexpected plan review assignment"
    );
    anyhow::ensure!(
        work.feature_id.is_none() && work.feature_uid.is_none(),
        "task already has a native feature; reconcile before binding another plan"
    );
    let (assigned, execution) = binding.phase_run(key.task_intent, SourceFile::Planning);
    anyhow::ensure!(assigned == key, "The assigned planning run changed.");
    let draft = feature::bind_native_plan(
        store,
        key,
        execution,
        node,
        subject,
        work.original_goal.as_deref().unwrap_or(&work.request),
        &project.state.baseline_planning_revision,
    )?;
    let root = project
        .planning_work
        .iter_mut()
        .find(|w| w.uid == uid)
        .expect("selected work");
    root.feature_id = Some(draft.feature_id.clone());
    root.feature_uid = Some(draft.feature_uid);
    project
        .state
        .active_features
        .retain(|(id, _)| id != &draft.feature_id);
    project
        .state
        .active_features
        .push((draft.feature_id, draft.markdown));
    project.state.baseline_planning_revision = draft.revision;
    Ok(())
}
