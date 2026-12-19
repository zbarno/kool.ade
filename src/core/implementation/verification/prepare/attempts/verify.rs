use super::*;
mod blocked_report;
mod evidence;
mod new_rust_tests;
use blocked_report::failed_report;
pub(super) use evidence::ChecklistMarkerRejection;
pub(in crate::core::implementation::verification::prepare) use evidence::validate_batch_work_evidence;
pub(crate) use evidence::validate_direction_checklist_evidence;
pub(in crate::core::implementation) use new_rust_tests::is_direct_test_forwarder;
pub(in crate::core::implementation::verification::prepare) use new_rust_tests::validate_opt_in_checklist;

pub(super) enum ReportCheckResult {
    Passed(Report),
    CorrectiveFeedback {
        detail: String,
        feedback_id: String,
    },
    Failed {
        detail: String,
        verification_failure: bool,
        checklist_evidence_rejection: bool,
    },
}

pub(super) struct VerificationHandoff<'a> {
    pub(super) delivered_known_failure_feedback: Option<&'a str>,
    pub(super) repair_lifecycle_task_uid: Option<&'a str>,
    pub(super) qa_correction_author:
        Option<&'a anyhow::Result<crate::harness::ReviewExecutionIdentity>>,
    pub(super) corrective_author:
        Option<&'a anyhow::Result<crate::harness::ReviewExecutionIdentity>>,
    pub(super) force_author_correction: bool,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    activity_root: Option<&Path>,
    dir: &Path,
    state: &mut Implementation,
    runner: &Runner,
    report_path: &Path,
    stamp: i64,
    approved_reference: Option<&str>,
    user_context: Option<&str>,
    latest_decision_uid: Option<&str>,
    latest_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    handoff: VerificationHandoff<'_>,
    report: anyhow::Result<Report>,
) -> anyhow::Result<ReportCheckResult> {
    let VerificationHandoff {
        delivered_known_failure_feedback,
        repair_lifecycle_task_uid,
        qa_correction_author,
        corrective_author,
        force_author_correction,
    } = handoff;
    let mut failure = None;
    let mut verification_failure = false;
    let mut report = match report {
        Ok(report) => report,
        Err(error) => {
            return Ok(ReportCheckResult::Failed {
                detail: error.to_string(),
                verification_failure,
                checklist_evidence_rejection: false,
            });
        }
    };
    if external_blocker(&report) {
        let detail = external_blocker_detail(&report, report_path);
        state.detail = detail.clone();
        save(dir, state)?;
        return Err(anyhow::Error::new(status::FailureCause(Failure::new(
            FailureKind::ExternalPrerequisite,
            RecoveryDisposition::UserAction,
            detail,
        ))));
    }
    if let Err(error) = validate_report(&report, &state.ticket_text) {
        return Ok(failed_report(
            error.to_string(),
            verification_failure,
            error
                .downcast_ref::<evidence::ChecklistMarkerRejection>()
                .is_some(),
            &report,
            state,
            repair_lifecycle_task_uid,
            latest_direction,
            latest_decision_uid,
            &state.task_repository,
            runner,
        ));
    }
    if let Some(repair) = state.manager_repair_context.as_ref()
        && let Err(error) =
            validate_batch_work_evidence(&report, repair, latest_direction, latest_decision_uid)
    {
        return Ok(ReportCheckResult::Failed {
            detail: error.to_string(),
            verification_failure,
            checklist_evidence_rejection: error
                .downcast_ref::<evidence::ChecklistMarkerRejection>()
                .is_some(),
        });
    }
    if force_author_correction
        && state.manager_repair_context.is_none()
        && let Err(error) =
            validate_direction_checklist_evidence(&report, latest_direction, latest_decision_uid)
    {
        return Ok(ReportCheckResult::Failed {
            detail: format!("{error:#}"),
            verification_failure,
            checklist_evidence_rejection: error
                .downcast_ref::<evidence::ChecklistMarkerRejection>()
                .is_some(),
        });
    }

    let opt_in_new_tests = if let Some(repair) = state.manager_repair_context.as_ref() {
        match new_rust_test_gate::validate_before_checks(
            &report,
            repair,
            latest_direction,
            latest_decision_uid,
            &state.task_repository,
            runner,
        ) {
            Ok(citations) => citations,
            Err(error) => {
                return Ok(ReportCheckResult::Failed {
                    detail: format!("{error:#}"),
                    verification_failure: false,
                    checklist_evidence_rejection: true,
                });
            }
        }
    } else {
        None
    };

    state.status = ImplementationStatus::Verifying;
    save(dir, state)?;
    let task_gates = initial_reconciliation::support::required_task_checks_at_commit(
        &state.task_repository,
        runner,
        &state.base_commit,
    )?;
    let plan = match plan_commands(dir, &report.verification, &task_gates, &[]) {
        Ok(plan) => Some(plan),
        Err(error) => {
            failure = Some(error.to_string());
            None
        }
    };
    if let Some(plan) = &plan {
        let (candidate_binding, candidate_revision) = recovery::binding(
            runner,
            dir,
            state,
            approved_reference,
            user_context,
            latest_decision_uid,
        )?;
        let mut candidate = recovery::AcceptedCandidate::new(
            candidate_binding,
            candidate_revision,
            report.clone(),
            plan.commands.clone(),
        )?;
        if let Some(author) = qa_correction_author {
            let author = author
                .as_ref()
                .map_err(|error| anyhow::anyhow!("{error:#}"))?;
            anyhow::ensure!(
                uuid::Uuid::parse_str(&author.execution_id)
                    .is_ok_and(|id| id.hyphenated().to_string() == author.execution_id)
                    && uuid::Uuid::parse_str(&author.session_id)
                        .is_ok_and(|id| id.hyphenated().to_string() == author.session_id),
                "QA correction author identity is invalid"
            );
            candidate
                .bind_qa_correction_author(author.execution_id.clone(), author.session_id.clone());
        }
        if let Some(author) = corrective_author {
            let author = author
                .as_ref()
                .map_err(|error| anyhow::anyhow!("{error:#}"))?;
            anyhow::ensure!(
                uuid::Uuid::parse_str(&author.execution_id)
                    .is_ok_and(|id| id.hyphenated().to_string() == author.execution_id)
                    && uuid::Uuid::parse_str(&author.session_id)
                        .is_ok_and(|id| id.hyphenated().to_string() == author.session_id),
                "Corrective implementation author identity is invalid"
            );
            candidate
                .bind_corrective_author(author.execution_id.clone(), author.session_id.clone());
        }
        if let Some(detail) = recovery::known_failure_feedback(
            dir,
            state.task_uid.as_deref(),
            &candidate,
            delivered_known_failure_feedback,
        ) {
            return Ok(ReportCheckResult::CorrectiveFeedback {
                detail: detail.detail,
                feedback_id: detail.id,
            });
        }
        candidate.save(dir)?;
        initial_reconciliation::support::generated::quarantine_untrusted_ignored(
            runner, state, dir,
        )?;
        let mut evidence = Vec::new();
        match checks::run(checks::Run {
            runner, activity_root, state, dir, plan, stamp,
            evidence: &mut evidence, candidate: &mut candidate,
        }) {
            Ok(Some(error)) => {
                recovery::AcceptedCandidate::clear(dir)?;
                verification_failure = true;
                failure = Some(error);
            }
            Ok(None) => {}
            Err(error)
                if error
                    .downcast_ref::<crate::core::implementation::runner::VerificationOutcomeUnknown>()
                    .is_some() =>
            {
                return Err(anyhow::Error::new(status::FailureCause(Failure::new(
                    FailureKind::Verification,
                    RecoveryDisposition::DoNotRetry,
                    format!("Verification outcome unknown; implementation is preserved and no correction was dispatched. {error}"),
                ))));
            }
            Err(error)
                if error
                    .downcast_ref::<recovery::AcceptedInputStale>()
                    .is_some()
                    || error
                        .downcast_ref::<crate::core::implementation::runner::VerificationReceiptStale>()
                        .is_some() =>
            {
                return Err(anyhow::Error::new(status::FailureCause(Failure::new(
                    FailureKind::Verification,
                    RecoveryDisposition::DoNotRetry,
                    format!("Verification checkpoint is stale and its outcome may be unresolved. {error}"),
                ))));
            }
            Err(error) => return Err(error),
        }
        if failure.is_none() {
            let verified_tests = match new_rust_test_gate::validate_after_checks(
                opt_in_new_tests.as_deref(),
                &evidence,
            ) {
                Ok(bindings) => bindings,
                Err(error) => {
                    recovery::AcceptedCandidate::clear(dir)?;
                    return Ok(ReportCheckResult::Failed {
                        detail: format!("{error:#}"),
                        verification_failure: false,
                        checklist_evidence_rejection: true,
                    });
                }
            };
            new_rust_test_gate::attach_verified_commands(&mut report, verified_tests.as_deref())?;
            report.verification.clone_from(&plan.commands);
        }
    }

    anyhow::ensure!(
        runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])? == state.branch,
        "Implementation changed branches; refusing to publish"
    );
    if failure.is_none()
        && let Err(error) = runner.git(&state.task_repository, &["diff", "--check"])
    {
        recovery::AcceptedCandidate::clear(dir)?;
        verification_failure = true;
        failure = Some(format!("git diff --check failed: {error}"));
    }
    if let Some(detail) = failure {
        return Ok(ReportCheckResult::Failed {
            detail,
            verification_failure,
            checklist_evidence_rejection: false,
        });
    }
    Ok(ReportCheckResult::Passed(report))
}
