use super::*;

mod dispatch_gates;
mod evidence_rejection;
mod feedback;
pub(super) mod new_rust_test_gate;
mod no_progress;
mod report;
pub(super) mod verify;

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    activity_root: Option<&Path>,
    dir: &Path,
    state: &mut Implementation,
    harness: &dyn AiHarness,
    runner: &Runner,
    user_context: Option<&str>,
    latest_decision_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    accrual: Option<&crate::core::time_accrual::AgentSpan>,
    computer_use: Option<&crate::core::implementation::ComputerUseRunContext>,
    force_author_correction: bool,
) -> anyhow::Result<Report> {
    // Report and verification corrections each have a limit of three; all share the original deadline.
    // Prior-run evidence is context, never part of this run's retry accounting.
    let prior_detail = state.detail.clone();
    if !prior_detail.is_empty() {
        crate::artifacts::atomic_write(
            &dir.join(format!(
                "{}-resume-context.txt",
                chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
            )),
            &prior_detail,
        )?;
    }
    let mut prior_failure = super::super::interrupted_context::prepare(state);
    let mut feedback = String::new();
    let mut latest_correction: Option<(&'static str, String)> = None;
    let mut previous_response = String::new();
    let mut known_failure_feedback_in_flight: Option<String> = None;
    let mut delivered_known_failure_feedback: Option<String> = None;
    let mut machine_repair_assignment = false;
    let mut machine_repair_context = String::new();
    let specification = state.approved_specification.clone().unwrap_or_default();
    let specification = if specification_matches_task(&state.ticket_text, &specification) {
        specification
    } else {
        "The saved feature specification names a different feature. Use the ticket and its approved product context; inspect the planning artifacts before making changes.".into()
    };
    let mut attempt = 0;
    let mut report_corrections = 0;
    let mut verification_corrections = 0;
    let mut harness_failures = 0;
    let mut previous_provider_failure = None;
    let mut healing_attempts = 0;
    let mut no_progress = no_progress::Tracker::load(dir)?;
    let mut evidence_rejection = evidence_rejection::Tracker::default();
    let mut evidence_strategy_to_deliver = false;
    let handoff_workspace = state
        .workspace_uid
        .as_ref()
        .zip(state.task_uid.as_ref())
        .map(|(project, task)| format!("{project}:{task}:{}", state.base_commit));
    let check_handoff = handoff_workspace
        .as_deref()
        .map(crate::harness::execution_security::ImplementationCheckHandoff::begin);
    let mut no_progress_strategy_to_deliver = no_progress::resume_strategy_if_pending(
        &mut no_progress,
        runner,
        dir,
        &state.task_repository,
    )?;
    let mut strategy_to_deliver = no_progress_strategy_to_deliver;
    let confirmed_app_owned_gates = dispatch_gates::confirmed_app_owned_gates(dir, state, runner);
    let report = loop {
        runner.remaining()?;
        attempt += 1;
        task_repository::validate_clone_path(state)?;
        RepositoryCache::verify_task_repository(&state.task_repository, runner)?;
        anyhow::ensure!(
            runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])?
                == state.branch,
            "Implementation changed branches; refusing to continue"
        );
        state.status = ImplementationStatus::Implementing;
        save(dir, state)?;
        runner.update(format!(
            "Implementing {} (attempt {attempt})…",
            state.ticket
        ));
        let status = runner.git(&state.task_repository, &["status", "--short"])?;
        let log = runner.git(&state.task_repository, &["log", "-5", "--oneline"])?;
        let stamp = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
        let history_evidence = history_preflight_context(
            runner,
            &state.task_repository,
            &state.base_commit,
            &state.ticket_text,
        )?;
        // This is a snapshot of the immutable base/history contract. A
        // fresh timestamped copy on every correction adds no evidence.
        let history_evidence_path = dir.join("history-preflight.txt");
        if fs::read_to_string(&history_evidence_path).ok().as_deref()
            != Some(history_evidence.as_str())
        {
            crate::artifacts::atomic_write(&history_evidence_path, &history_evidence)?;
        }
        let (prompt, report_path) = prompt::build(prompt::Context {
            state,
            status: &status,
            log: &log,
            specification: &specification,
            history_evidence: &history_evidence,
            user_context,
            prior_failure: &prior_failure,
            feedback: &feedback,
            previous_response: &previous_response,
            successful_checks: if attempt > 1 {
                check_handoff
                    .as_ref()
                    .map(crate::harness::execution_security::ImplementationCheckHandoff::commands)
                    .unwrap_or_default()
            } else {
                Vec::new()
            },
            dir,
            stamp,
        });
        let approved_reference = super::approved_reference::for_task(planning_store, state)?;
        let request = request::build(
            state,
            runner,
            prompt,
            approved_reference.as_deref(),
            request::DispatchContext {
                attempt,
                verification_corrections,
                machine_repair_assignment,
                force_author_correction,
                trusted_continuation_strategy: strategy_to_deliver,
                latest_decision_uid,
                latest_direction: validated_direction,
                confirmed_app_owned_gates: &confirmed_app_owned_gates,
            },
            computer_use,
        )?;
        // F7 accrual (AD-4): charge exactly the agent process lifetime.
        // The guard settles the workspace interval on every escape route
        // (Ok, Err-return, budget expiry, cancellation); the normal
        // fall-through settles it here so report parsing, verify-command
        // execution, and publication never join the bill.
        let span_guard = accrual.and_then(crate::core::time_accrual::span_begin);
        let provider_result = harness.execute(&request);
        let mut stage_out_archive_failure = check_handoff
            .as_ref()
            .and_then(crate::harness::execution_security::ImplementationCheckHandoff::take_stage_out_archive_failure);
        let mut focused_deferral = check_handoff.as_ref().and_then(
            crate::harness::execution_security::ImplementationCheckHandoff::take_focused_libtest_deferral,
        );
        let outcome = match provider_result {
            Ok(outcome) => {
                previous_provider_failure = None;
                if no_progress_strategy_to_deliver {
                    no_progress.mark_strategy_applied()?;
                }
                if let Some(feedback_id) = known_failure_feedback_in_flight.take() {
                    super::recovery::confirm_feedback_delivery(dir, Some(feedback_id.as_str()));
                    delivered_known_failure_feedback = Some(feedback_id);
                }
                outcome
            }
            Err(error) => {
                stage_out_archive_failure = None;
                focused_deferral = None;
                no_progress::clear_focused_deferral_sequence(&mut no_progress);
                runner.remaining()?;
                let detail = error.detail();
                crate::artifacts::atomic_write(
                        &dir.join(format!("{stamp}-harness-error.txt")),
                        &detail,
                    )
                    .map_err(|write_error| anyhow::anyhow!("Harness failed: {detail}\nCould not save diagnostics at {}: {write_error}. Check available disk space and permissions before resuming.", dir.display()))?;
                let provider_failure = retry::provider_failure_identity(&error);
                if let (Some((category, message)), Some((previous_category, previous_message))) =
                    (&provider_failure, &previous_provider_failure)
                    && category == previous_category
                    && message == previous_message
                {
                    state.detail = if retry::is_provider_infrastructure_failure(&error) {
                        "The same provider or MCP infrastructure failure repeated. The task workspace is preserved; do not repair provider infrastructure in the task repository. Restore the configured provider/MCP session, then Resume implementation once it is available.".into()
                    } else {
                        "The provider returned the same rejection twice. The task workspace is preserved; do not attempt repository self-repair for this provider rejection. Review the selected provider/model and retry only after the dispatch issue is addressed.".into()
                    };
                    save(dir, state)?;
                    anyhow::bail!("{}", state.detail);
                }
                previous_provider_failure = provider_failure;
                if let Some(failure) = retry::terminal_harness_failure(&error) {
                    let is_expiry = matches!(
                        error,
                        crate::error::AppError::ProviderCapabilityEvidenceExpired { .. }
                    );
                    let mut failure = failure;
                    if is_expiry
                        && let Some(context) =
                            super::correction_context::expired_dispatch_context_with_strategy(
                                latest_correction
                                    .as_ref()
                                    .map(|(phase, text)| (*phase, text.as_str())),
                                None,
                                &machine_repair_context,
                                machine_repair_assignment,
                                &prior_failure,
                                &failure.message,
                            )
                    {
                        failure.resume_context = Some(context);
                    }
                    state.detail = if failure.resume_context.is_some() {
                        super::super::execution::render_resume_detail(
                            &failure.message,
                            failure.resume_context.as_deref().unwrap_or_default(),
                        )
                    } else {
                        failure.message.clone()
                    };
                    save(dir, state)?;
                    return Err(anyhow::Error::new(status::FailureCause(failure)));
                }
                if let Ok(report) = fs::read_to_string(&report_path) {
                    crate::harness::HarnessOutcome {
                        final_text: report,
                        envelope: None,
                        stderr_tail: detail,
                    }
                } else {
                    harness_failures += 1;
                    feedback.push_str(&format!("\nHarness failure {harness_failures}: {detail}\n"));
                    state.detail = super::correction_context::bounded_diagnostic(&feedback);
                    save(dir, state)?;
                    if harness_failures >= 3 && retry::provider_failure_identity(&error).is_none() {
                        feedback.push_str("\nSELF-REPAIR REQUIRED: repeated harness failures. Diagnose their cause using the saved diagnostics, repair preventable causes in the task repository, and add a regression check. Do not repeat the same failed approach. Return the complete JSON report in your final response so Kool.ad/e can save it.\n");
                    }
                    anyhow::ensure!(
                        harness_failures <= 5,
                        "Harness recovery exhausted after {harness_failures} failures in this run. Latest failure: {detail}. Full diagnostics are preserved in {}",
                        dir.display()
                    );
                    runner.update(format!(
                        "Recovering harness failure {harness_failures}; existing work preserved…"
                    ));
                    continue;
                }
            }
        };
        if evidence_strategy_to_deliver {
            evidence_rejection.mark_strategy_applied();
        }
        if let Some(handle) = span_guard {
            handle.close(crate::core::time_accrual::StopReason::Completed);
        }
        let response = report::prepare(
            runner,
            dir,
            report_path,
            outcome,
            request.prompt_manifest.as_ref(),
            stamp,
        )?;
        machine_repair_assignment = response.machine_repair_assignment;
        machine_repair_context = response.machine_repair_context;
        let blocked_report = response.blocked_report;
        let no_progress_observation = no_progress::observe_report_with_focused_deferral(
            &mut no_progress,
            runner,
            dir,
            &state.task_repository,
            response.parsed.as_ref().ok(),
            stage_out_archive_failure,
            focused_deferral.map(|signal| signal.names_sha256),
        )?;
        let report_path = response.report_path;
        let outcome = response.outcome;
        let qa_correction_author = if let Some(planning_store) = planning_store
            && let Some(task_uid) = state.task_uid.as_deref()
            && let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
                .task_for_planning_item(task_uid)?
            && task.phase == crate::core::lifecycle::TaskPhase::Running
            && task.has_active_qa_correction()
        {
            Some(harness.current_execution_identity().ok_or_else(|| {
                anyhow::anyhow!(
                    "QA correction cannot be verified without the implementation author's controller identity"
                )
            }))
        } else {
            None
        };
        let corrective_author = if let Some(planning_store) = planning_store
            && let Some(task_uid) = state.task_uid.as_deref()
            && let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
                .task_for_planning_item(task_uid)?
            && task.corrective_plan.is_some()
            && matches!(
                task.phase,
                crate::core::lifecycle::TaskPhase::Repairing
                    | crate::core::lifecycle::TaskPhase::Running
            ) {
            Some(harness.current_execution_identity().ok_or_else(|| {
                anyhow::anyhow!(
                    "Corrective implementation cannot be verified without its author identity"
                )
            }))
        } else {
            None
        };
        let repair_lifecycle_task_uid = planning_store
            .zip(state.manager_repair_context.as_ref())
            .filter(|(_, repair)| state.task_uid.as_deref() == Some(repair.task_uid.as_str()))
            .and_then(|(planning_store, repair)| {
                crate::core::lifecycle::LifecycleStore::new(planning_store)
                    .task_for_planning_item(&repair.task_uid)
                    .ok()
                    .flatten()
                    .map(|task| task.task_uid)
            });
        let check_result = verify::run(
            activity_root,
            dir,
            state,
            runner,
            &report_path,
            stamp,
            approved_reference.as_deref(),
            user_context,
            latest_decision_uid,
            validated_direction,
            verify::VerificationHandoff {
                delivered_known_failure_feedback: delivered_known_failure_feedback.as_deref(),
                repair_lifecycle_task_uid: repair_lifecycle_task_uid.as_deref(),
                qa_correction_author: qa_correction_author.as_ref(),
                corrective_author: corrective_author.as_ref(),
                force_author_correction,
            },
            response.parsed,
        )?;
        let (failure, verification_failure, checklist_rejection) = match check_result {
            verify::ReportCheckResult::Passed(report) => {
                evidence_rejection.observe("", None);
                super::super::interrupted_context::clear(state);
                break report;
            }
            verify::ReportCheckResult::CorrectiveFeedback {
                detail,
                feedback_id,
            } => {
                prior_failure.clear();
                feedback.clear();
                known_failure_feedback_in_flight = Some(feedback_id);
                delivered_known_failure_feedback = None;
                (detail, true, false)
            }
            verify::ReportCheckResult::Failed {
                detail,
                verification_failure,
                checklist_evidence_rejection,
            } => (detail, verification_failure, checklist_evidence_rejection),
        };
        let evidence_observation = if checklist_rejection {
            let revision =
                super::checkpoint::workspace_revision(runner, dir, &state.task_repository)?;
            evidence_rejection.observe(&revision, Some(&failure))
        } else {
            evidence_rejection.observe("", None)
        };
        let phase = if verification_failure {
            "verification"
        } else {
            "report"
        };
        // The newly saved failure is now the authoritative correction context.
        state.interrupted_correction_context = None;
        evidence_strategy_to_deliver = evidence_observation.change_strategy;
        no_progress_strategy_to_deliver =
            no_progress::continuation_strategy(no_progress_observation);
        strategy_to_deliver = no_progress_strategy_to_deliver || evidence_strategy_to_deliver;
        latest_correction = Some((phase, failure.clone()));
        feedback::append_correction_feedback(
            &mut feedback,
            attempt,
            phase,
            &failure,
            evidence_observation.change_strategy,
            blocked_report,
        );
        if blocked_report {
            runner.update(format!(
                "Recovering reported blocker in the preserved task repository (attempt {attempt})…"
            ));
        }
        let bounded_feedback = super::correction_context::bounded_diagnostic(&feedback);
        state.detail = bounded_feedback.clone();
        save(dir, state)?;
        crate::artifacts::atomic_write(&dir.join(format!("{stamp}-correction.txt")), &failure)?;
        if evidence_observation.pause {
            return Err(evidence_rejection::terminal_failure(&failure));
        }
        if let Some(error) = no_progress::pause_after_correction(
            &mut no_progress,
            no_progress_observation,
            &machine_repair_context,
            &failure,
            &bounded_feedback,
        )? {
            return Err(error);
        }
        runner.remaining()?;
        let corrections = if verification_failure {
            &mut verification_corrections
        } else {
            &mut report_corrections
        };
        *corrections += 1;
        if *corrections > 3 {
            anyhow::ensure!(
                healing_attempts < 2,
                "Automatic correction limit and self-repair attempts exhausted for {phase} in this run ({attempt} attempts). Latest failure: {bounded_feedback}\nFull correction evidence is preserved in {}. Resume implementation starts a fresh attempt budget.",
                dir.display()
            );
            healing_attempts += 1;
            if previous_provider_failure.is_none() {
                feedback.push_str("\nSELF-REPAIR REQUIRED: ordinary retries are exhausted. Diagnose and fix the root cause in this task repository, add a regression check that reproduces the failure, and rerun the complete verification. Preserve existing task work and checks. Kool.ad/e will commit the verified repair atomically with this task.\n");
                runner.update(format!(
                    "Diagnosing root cause and self-repairing ({healing_attempts}/2)…"
                ));
            }
        }
        previous_response.clear();
        append_tail(&mut previous_response, &outcome.final_text);
        runner.update(format!(
            "Automatically correcting attempt {attempt}: {bounded_feedback}"
        ));
    };
    Ok(report)
}
