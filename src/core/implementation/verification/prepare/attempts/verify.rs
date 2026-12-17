use super::*;

pub(super) enum ReportCheckResult {
    Passed(Report),
    CorrectiveFeedback {
        detail: String,
        feedback_id: String,
    },
    Failed {
        detail: String,
        verification_failure: bool,
    },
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
    delivered_known_failure_feedback: Option<&str>,
    report: anyhow::Result<Report>,
) -> anyhow::Result<ReportCheckResult> {
    let mut failure = None;
    let mut verification_failure = false;
    let mut report = match report {
        Ok(report) => report,
        Err(error) => {
            return Ok(ReportCheckResult::Failed {
                detail: error.to_string(),
                verification_failure,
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
        return Ok(ReportCheckResult::Failed {
            detail: error.to_string(),
            verification_failure,
        });
    }
    if let Some(repair) = state.manager_repair_context.as_ref()
        && let Err(error) = validate_batch_work_evidence(&report, repair)
    {
        return Ok(ReportCheckResult::Failed {
            detail: error.to_string(),
            verification_failure,
        });
    }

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
        });
    }
    Ok(ReportCheckResult::Passed(report))
}

pub(in crate::core::implementation::verification::prepare) fn validate_batch_work_evidence(
    report: &Report,
    repair: &crate::core::implementation::ManagerRepairContextV1,
) -> anyhow::Result<()> {
    if repair.is_runtime_qa() || repair.code_review_findings.is_empty() {
        return Ok(());
    }
    let assigned = std::iter::once(repair.work_id.as_str()).chain(
        repair
            .code_review_findings
            .iter()
            .map(|finding| finding.work_id.as_str()),
    );
    let mut missing = Vec::new();
    let mut duplicate = Vec::new();
    for work_id in assigned {
        let token = format!("work_id={work_id}");
        let mut count = 0usize;
        let mut substantive = false;
        for criterion in &report.acceptance_criteria {
            let parts = criterion.evidence.split_whitespace().collect::<Vec<_>>();
            for (index, _) in parts.iter().enumerate().filter(|(_, part)| **part == token) {
                count += 1;
                let end = parts[index + 1..]
                    .iter()
                    .position(|part| part.starts_with("work_id="))
                    .map_or(parts.len(), |offset| index + 1 + offset);
                substantive |= parts[index + 1..end]
                    .iter()
                    .flat_map(|part| part.chars())
                    .filter(|ch| ch.is_alphanumeric())
                    .count()
                    >= 12;
            }
        }
        if count == 0 {
            missing.push(work_id.to_owned());
        } else if count > 1 {
            duplicate.push(work_id.to_owned());
        } else if !substantive {
            missing.push(work_id.to_owned());
        }
    }
    anyhow::ensure!(
        duplicate.is_empty() && missing.is_empty(),
        "Multi-finding code-review report needs one exact work_id token and substantive acceptance_criteria evidence for each assigned item; missing IDs: [{}]; duplicate IDs: [{}]",
        missing.join(", "),
        duplicate.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod batch_evidence_tests {
    use super::*;

    fn repair() -> crate::core::implementation::ManagerRepairContextV1 {
        crate::core::implementation::ManagerRepairContextV1 {
            work_id: "00000000-0000-4000-8000-000000000001".into(),
            task_uid: "00000000-0000-4000-8000-000000000010".into(),
            finding_id: "finding-one".into(),
            finding_fingerprint: None,
            reviewed_subject_hash: "a".repeat(64),
            reviewed_head_sha: "b".repeat(40),
            evidence_ref: format!("code-review-finding:{}", "c".repeat(24)),
            manager_reason: "A sufficiently detailed reason".into(),
            finding_record: "finding record".into(),
            reviewed_receipt_binding: Some("d".repeat(64)),
            code_review_findings: vec![
                crate::core::implementation::ManagerCodeReviewRepairFindingV1 {
                    work_id: "00000000-0000-4000-8000-000000000002".into(),
                    finding_id: "finding-two".into(),
                    finding_fingerprint: "e".repeat(64),
                    evidence_ref: format!("code-review-finding:{}", "f".repeat(24)),
                    manager_reason: "Another sufficiently detailed reason".into(),
                    finding_record: "another finding record".into(),
                },
            ],
        }
    }

    fn report(evidence: &str) -> Report {
        Report {
            status: crate::core::implementation::report::ReportStatus::Complete,
            blocker_disposition: crate::core::implementation::report::BlockerDisposition::None,
            summary: "Repair is complete".into(),
            acceptance_criteria: vec![crate::core::implementation::report::Criterion {
                criterion: "Ticket criterion remains unchanged".into(),
                evidence: evidence.into(),
            }],
            verification: vec!["cargo test".into()],
            remaining: Vec::new(),
            human_choices: Vec::new(),
        }
    }

    const FIRST: &str = "00000000-0000-4000-8000-000000000001";
    const SECOND: &str = "00000000-0000-4000-8000-000000000002";

    #[test]
    fn rejects_partial_batch_evidence_and_accepts_all_work_ids() {
        let repair = repair();
        assert!(validate_batch_work_evidence(
            &report(&format!("work_id={FIRST} Fixed the first assigned finding with a focused regression check.")),
            &repair
        )
        .unwrap_err()
        .to_string()
        .contains(SECOND));
        validate_batch_work_evidence(
            &report(&format!("work_id={FIRST} Fixed first assigned finding with focused regression evidence. work_id={SECOND} Fixed second assigned finding with focused regression evidence.")),
            &repair,
        )
        .unwrap();
    }

    #[test]
    fn rejects_duplicate_ids_and_substring_only_ids() {
        let repair = repair();
        let duplicate = format!(
            "work_id={FIRST} First finding evidence is substantive. work_id={FIRST} Duplicate first finding evidence. work_id={SECOND} Second finding evidence is substantive."
        );
        assert!(validate_batch_work_evidence(&report(&duplicate), &repair).is_err());
        let substring = format!(
            "prefixwork_id={FIRST} First finding evidence is substantive. work_id={SECOND} Second finding evidence is substantive."
        );
        assert!(validate_batch_work_evidence(&report(&substring), &repair).is_err());
    }

    #[test]
    fn each_work_id_requires_its_own_following_proof_segment() {
        let repair = repair();
        let evidence = format!(
            "work_id={FIRST} Fixed both assigned findings with a focused regression check. work_id={SECOND}"
        );
        assert!(
            validate_batch_work_evidence(&report(&evidence), &repair)
                .unwrap_err()
                .to_string()
                .contains(SECOND)
        );
    }
}
