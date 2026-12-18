use super::*;
use crate::artifacts::planning_store::PlanningStore;
use crate::core::implementation::status::FailureCause;
mod resume_state;
mod source;
mod task_state;
#[cfg(test)]
pub(crate) use resume_state::mark_resume_started;
#[cfg(test)]
pub(crate) use resume_state::mark_resume_started_for_action;
pub(crate) use resume_state::render_resume_detail;
#[cfg(test)]
pub(crate) use resume_state::terminal_failure_detail;
pub(crate) use resume_state::{
    mark_resume_started_for_action_with_verification_recovery, record_failed_attempt,
};

pub fn run(
    repo: &Path,
    ticket: &str,
    harness: &dyn AiHarness,
    cancel: Arc<AtomicBool>,
    progress: Sender<LiveProgress>,
) -> anyhow::Result<Implementation> {
    run_with_project_options(
        repo,
        repo,
        ticket,
        RunOptions {
            harness,
            cancel,
            progress,
            gh: "gh",
            publication_mode: PublicationMode::HoldForReview,
            require_independent_checks: false,
            user_context: None,
            latest_decision_uid: None,
            validated_direction: None,
            auto_publish_gate: None,
            claim_lease: None,
            computer_use: None,
        },
    )
}
pub(super) fn run_with_project_options(
    planning_root: &Path,
    repo: &Path,
    ticket: &str,
    options: RunOptions<'_>,
) -> anyhow::Result<Implementation> {
    let store = PlanningStore::new(
        uuid::Uuid::nil(),
        planning_root,
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    run_with_planning_store_options(&store, planning_root, repo, ticket, options)
}

pub(super) fn run_with_planning_store_options(
    planning_store: &PlanningStore,
    state_root: &Path,
    repo: &Path,
    ticket: &str,
    options: RunOptions<'_>,
) -> anyhow::Result<Implementation> {
    run_with_code_root_and_task_repo_options(
        planning_store,
        state_root,
        repo,
        repo,
        ticket,
        options,
    )
}

pub(crate) fn run_with_code_root_and_task_repo_options(
    planning_store: &PlanningStore,
    state_root: &Path,
    code_root: &Path,
    repo: &Path,
    ticket: &str,
    options: RunOptions<'_>,
) -> anyhow::Result<Implementation> {
    let RunOptions {
        harness,
        cancel,
        progress,
        gh,
        publication_mode,
        require_independent_checks,
        user_context,
        latest_decision_uid,
        validated_direction,
        auto_publish_gate,
        claim_lease,
        computer_use,
    } = options;
    let active_progress = progress.clone();
    let migration_gate = crate::artifacts::locks::acquire_project_state_gate(state_root)?;
    anyhow::ensure!(
        target_repository_with_store(planning_store, code_root, ticket)?.canonicalize()?
            == repo.canonicalize()?,
        "Implementation checkout does not match the task repository manifest"
    );
    let mut runner = Runner {
        gh: gh.into(),
        runtime_config_source: Some(repo.to_path_buf()),
        deadline: Instant::now() + crate::core::turn::configured_turn_timeout(),
        cancel,
        progress,
        authorization_verifier: claim_lease.as_ref().map(|claim| {
            Arc::new(claim.clone())
                as Arc<dyn crate::execution::session::AuthorizationGenerationVerifier>
        }),
    };
    let (text, task_uid, metadata) = read_ticket_and_identity(planning_store, ticket)?;
    let group_slot = crate::core::executable_workflow::feature::group::claim(
        planning_store,
        task_uid.as_deref(),
        metadata.as_ref(),
        &text,
    )?;
    // Child work stays local until the graph's publication activity obtains
    // independent authority for the reviewed, integrated change.
    let publication_mode = if group_slot.is_some() {
        PublicationMode::HoldForReview
    } else {
        publication_mode
    };
    let group_attempt = if let Some(slot) = group_slot {
        let slot = Arc::new(slot);
        let attempt = slot.attempt();
        if let Some(claim) = &claim_lease {
            claim.bind_workflow_child(attempt.telemetry_scope())?;
        }
        runner.authorization_verifier = Some(slot.fence(runner.authorization_verifier.take()));
        Some(attempt)
    } else {
        None
    };
    let mut telemetry_harness = super::telemetry::CaptureHarness::new(
        harness,
        state_root,
        repo,
        &text,
        metadata.as_ref(),
        task_uid.as_deref(),
    );
    telemetry_harness.workflow_child = group_attempt
        .as_ref()
        .map(|attempt| attempt.telemetry_scope());
    let harness: &dyn AiHarness = &telemetry_harness;
    let accrual = crate::core::time_accrual::span_for_ticket_with_store(
        planning_store,
        state_root,
        &text,
        metadata.as_ref(),
        task_uid.as_deref(),
    );
    let dir = state_dir_for_task(state_root, ticket, task_uid.as_deref())?;
    fs::create_dir_all(&dir)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("run.lock"))?;
    lock.try_lock().map_err(|_| {
        anyhow::anyhow!("This ticket is already being implemented in another Kool.ad/e instance")
    })?;
    let _active_telemetry = super::telemetry::ActiveSpan::new(&telemetry_harness, active_progress);
    let prerequisite = group_attempt
        .as_ref()
        .map(|attempt| attempt.prerequisite_base(code_root, runner.cancel.clone()))
        .transpose()?
        .flatten();
    let mut state = task_state::load_or_create(task_state::Request {
        planning_store,
        state_root,
        code_root,
        repo,
        ticket,
        text: &text,
        task_uid: task_uid.as_deref(),
        metadata: &metadata,
        publication_mode,
        dir: &dir,
        prerequisite: prerequisite.as_ref(),
        runner: &runner,
    })?;
    if state.task_repository_kind == TaskRepositoryKind::Clone {
        task_repository::validate_task_path(state_root, &state)?;
    }
    if let Some(verifier) = super::self_improvement::authorize_resolved_task_source(
        planning_store,
        state_root,
        dir.join("state.json"),
        task_uid.as_deref(),
        metadata.as_ref(),
        &state,
        runner.authorization_verifier.clone(),
    )? {
        runner.authorization_verifier = Some(verifier);
    }
    if state.pr_url.is_none() && state.merged_commit.is_none() {
        state.auto_merge = publication_mode == PublicationMode::AutoPublish;
    }
    if state.status == ImplementationStatus::Completed
        && !should_retry_pr_publication(planning_store, &state, publication_mode)?
    {
        return Ok(state);
    }
    let lifecycle_repository = state
        .repository_cache
        .clone()
        .ok_or_else(|| anyhow::anyhow!("Saved repository cache path is missing"))?;
    save(&dir, &state)?;
    if let Some(start) = &prerequisite {
        verification::prepare_prerequisite_workspace(
            &lifecycle_repository,
            &dir,
            &mut state,
            &start.commit,
            &runner,
        )?;
    }
    if let Some(attempt) = &group_attempt {
        attempt.started()?;
    }
    drop(migration_gate);
    let mut qa_author_dispatch_validated = false;
    let result = runner
        .check_storage(&dir)
        .and_then(|_| runner.check_storage(&state.task_repository))
        .and_then(|_| {
            let saved_repository_cache = state
                .repository_cache
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Saved repository cache path is missing"))?;
            anyhow::ensure!(
                saved_repository_cache.canonicalize()? == lifecycle_repository.canonicalize()?,
                "Lifecycle repository argument does not match the saved repository cache"
            );
            lifecycle::execute(
                lifecycle::LifecycleExecutionContext {
                    planning_store,
                    state_root,
                },
                &lifecycle_repository,
                &dir,
                &mut state,
                harness,
                &runner,
                &mut qa_author_dispatch_validated,
                ExecutionPolicy {
                    activity_root: Some(code_root),
                    user_context,
                    latest_decision_uid,
                    validated_direction,
                    publication_mode,
                    require_independent_checks,
                    auto_publish_gate: auto_publish_gate.as_deref(),
                    accrual,
                    claim_lease: claim_lease.as_ref(),
                    computer_use: computer_use.as_ref(),
                },
            )
        });
    let lease_lost = claim_lease
        .as_ref()
        .is_some_and(crate::core::task_claim::ClaimLeaseHandle::is_lost);
    let result = if lease_lost && result.is_ok() {
        Err(anyhow::Error::new(FailureCause(Failure::new(
            FailureKind::LeaseLost,
            RecoveryDisposition::UserAction,
            "The local task execution fence was lost or could not be verified. Publication stopped and the task repository is preserved. Reacquire the local task fence before resuming.",
        ))))
    } else {
        result
    };
    if let Err(error) = result {
        let error = if lease_lost {
            anyhow::Error::new(FailureCause(Failure::new(
                FailureKind::LeaseLost,
                RecoveryDisposition::UserAction,
                format!(
                    "The local task execution fence was lost or could not be verified. Publication stopped and the task repository is preserved. Reacquire the local task fence before resuming. Previous operation: {error:#}"
                ),
            )))
        } else {
            error
        };
        if lease_lost {
            // The task record belongs to whichever worker now holds the
            // fence. Preserve the clone on disk and leave all later writes to
            // the current claimant.
            return Err(error);
        }
        // The execution runner may already be cancelled or past its deadline.
        // Use a short-lived runner for read-only workspace capture, retaining
        // the authorization verifier after the lease-loss check above.
        let workspace_capture_runner = Runner {
            gh: runner.gh.clone(),
            runtime_config_source: runner.runtime_config_source.clone(),
            deadline: Instant::now() + Duration::from_secs(30),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: runner.progress.clone(),
            authorization_verifier: runner.authorization_verifier.clone(),
        };
        let error = match lifecycle::record_failed_qa_correction_workspace(
            planning_store,
            &dir,
            &state,
            &workspace_capture_runner,
            qa_author_dispatch_validated,
        ) {
            Ok(()) => error,
            Err(snapshot_error) => anyhow::anyhow!(
                "{error:#}\nCould not bind the interrupted QA correction workspace: {snapshot_error:#}; dirty correction work will be rejected on resume"
            ),
        };
        if publication_mode == PublicationMode::CreatePullRequest
            && publication::preserve_done_after_failure(
                planning_store,
                &dir,
                &mut state,
                None,
                &error,
            )?
        {
            return Err(error);
        }
        state.status = if runner.cancel.load(Ordering::SeqCst) {
            ImplementationStatus::Interrupted
        } else {
            ImplementationStatus::Blocked
        };
        state.detail = resume_state::terminal_failure_detail(&error);
        if let Err(save_error) = save(&dir, &state) {
            anyhow::bail!(
                "{error:#}\nCould not persist the failed task state at {}: {save_error:#}. Check available disk space and permissions, then Resume implementation.",
                dir.display()
            );
        }
        if let Some(attempt) = &group_attempt {
            attempt.finished(None)?;
            let scope = attempt.telemetry_scope();
            if let Some(claim) = &claim_lease
                && let Some(remote) = claim.unresolved_workflow_execution(&scope)?
            {
                crate::core::executable_workflow::feature::group::observe_remote_recovery(
                    planning_store,
                    &scope,
                    remote,
                    None,
                )?;
            }
        }
        return Err(error);
    }
    if let Some(attempt) = &group_attempt {
        attempt.finished(state.verified_head.as_deref())?;
    }
    // Completion is already durable. Reclamation has its own bounded budget
    // and records failure without turning a published task back into a failure.
    let cleanup_runner = Runner {
        gh: runner.gh.clone(),
        runtime_config_source: runner.runtime_config_source.clone(),
        deadline: Instant::now() + Duration::from_secs(120),
        cancel: runner.cancel.clone(),
        progress: runner.progress.clone(),
        authorization_verifier: runner.authorization_verifier.clone(),
    };
    cleanup::run(&lifecycle_repository, &dir, &mut state, &cleanup_runner);
    if let Err(error) = save(&dir, &state) {
        if state.status != ImplementationStatus::Completed {
            return Err(error);
        }
        state.cleanup.error = Some(format!(
            "Could not save cleanup outcome: {error:#}. {}",
            state
                .cleanup
                .error
                .as_deref()
                .unwrap_or("Cleanup will be checked again on the next refresh.")
        ));
    }
    Ok(state)
}

fn should_retry_pr_publication(
    store: &crate::artifacts::planning_store::PlanningStore,
    state: &Implementation,
    mode: PublicationMode,
) -> anyhow::Result<bool> {
    if mode != PublicationMode::CreatePullRequest
        || state.pr_url.is_some()
        || state.merged_commit.is_some()
    {
        return Ok(false);
    }
    let Some(task_uid) = state.task_uid.as_deref() else {
        return Ok(false);
    };
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(store);
    let Some(task) = lifecycle.task_for_planning_item(task_uid)? else {
        return Ok(false);
    };
    let Some(work_uid) = task.pr_work_item_uid.as_deref() else {
        return Ok(false);
    };
    let work = lifecycle.load_pr_preparation(work_uid)?;
    Ok(matches!(
        work.status,
        crate::core::lifecycle::PullRequestPreparationStatus::AwaitingAuthorization
            | crate::core::lifecycle::PullRequestPreparationStatus::Publishing
            | crate::core::lifecycle::PullRequestPreparationStatus::NeedsAttention
    ))
}

mod code_review;
pub(crate) use code_review::arbitrate_code_review_finding;

#[cfg(test)]
pub(super) fn persist_source_plan_before_task_state(
    planning_root: &Path,
    repo: &Path,
    ticket: &str,
    runner: &Runner,
) -> anyhow::Result<()> {
    let planning_store = PlanningStore::new(
        uuid::Uuid::nil(),
        planning_root,
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    let (_, task_uid, metadata) = read_ticket_and_identity(&planning_store, ticket)?;
    let dir = state_dir_for_task(planning_root, ticket, task_uid.as_deref())?;
    fs::create_dir_all(&dir)?;
    source::resolve(source::Request {
        planning_store: &planning_store,
        code_root: repo,
        dir: &dir,
        ticket,
        metadata: metadata.as_ref(),
        runner,
    })?;
    Ok(())
}

#[cfg(test)]
pub(super) fn prepare_task_repository_before_reconciliation(
    planning_root: &Path,
    repo: &Path,
    ticket: &str,
    runner: &Runner,
) -> anyhow::Result<Implementation> {
    let planning_store = PlanningStore::new(
        uuid::Uuid::nil(),
        planning_root,
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    let (text, task_uid, metadata) = read_ticket_and_identity(&planning_store, ticket)?;
    let dir = state_dir_for_task(planning_root, ticket, task_uid.as_deref())?;
    fs::create_dir_all(&dir)?;
    let mut state = task_state::load_or_create(task_state::Request {
        planning_store: &planning_store,
        state_root: planning_root,
        code_root: repo,
        repo,
        ticket,
        text: &text,
        task_uid: task_uid.as_deref(),
        metadata: &metadata,
        publication_mode: PublicationMode::HoldForReview,
        prerequisite: None,
        dir: &dir,
        runner,
    })?;
    let workspace_repository = state
        .repository_cache
        .clone()
        .unwrap_or_else(|| repo.to_path_buf());
    crate::core::implementation::verification::prepare_task_workspace(
        &workspace_repository,
        &dir,
        &mut state,
        runner,
    )?;
    Ok(state)
}
