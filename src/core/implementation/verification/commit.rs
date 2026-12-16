use super::*;
use sha2::Digest as _;

pub(super) fn finalize_verified(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    dir: &Path,
    state: &mut Implementation,
    runner: &Runner,
    report: Report,
    head: &str,
    correction_baseline: Option<&str>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == head,
        "Agent changed commit history; refusing a non-atomic task commit"
    );
    initial_reconciliation::support::generated::stage_task(runner, state, dir)?;
    ensure_correction_has_changes(runner, &state.task_repository, correction_baseline)?;
    if !runner
        .git(&state.task_repository, &["diff", "--cached", "--name-only"])?
        .is_empty()
    {
        runner.git(
            &state.task_repository,
            &[
                "commit",
                "-m",
                &format!("Implement {}", title(&state.ticket_text)),
            ],
        )?;
    }
    anyhow::ensure!(
        initial_reconciliation::support::generated::clean(runner, state, dir)?,
        "Task repository is not clean after verification and commit; resume to review"
    );
    let changed_paths = runner.git(
        &state.task_repository,
        &[
            "diff",
            "--name-only",
            &format!("{}...HEAD", state.base_commit),
        ],
    )?;
    if changed_paths.is_empty() && !permits_evidence_only_completion(&state.ticket_text) {
        return Err(anyhow::Error::new(status::FailureCause(Failure::new(
            FailureKind::NoImplementationChanges,
            RecoveryDisposition::ExplicitResume,
            "No implementation changes relative to the starting commit; no PR created",
        ))));
    }
    state.verified_head = Some(runner.git(&state.task_repository, &["rev-parse", "HEAD"])?);
    if let Some(planning_store) = planning_store
        && let Some(task_uid) = state.task_uid.as_deref()
    {
        let diff_path = dir.join("code-review-subject.patch");
        runner.git_to_file_bounded(
            &state.task_repository,
            &["diff", "--binary", &format!("{}...HEAD", state.base_commit)],
            &diff_path,
            super::super::MAX_REVIEW_DIFF_BYTES,
        )?;
        let diff_sha256 = format!("{:x}", sha2::Sha256::digest(std::fs::read(diff_path)?));
        super::super::lifecycle::record_implementation_finished(
            planning_store,
            task_uid,
            &diff_sha256,
        )?;
    }
    state.task_repository_commits.insert(
        state.task_repository.to_string_lossy().into_owned(),
        state.verified_head.clone().unwrap(),
    );
    state.detail = report.summary.clone();
    crate::artifacts::atomic_write(
        &dir.join("verified-report.json"),
        &serde_json::to_string_pretty(&report)?,
    )?;
    crate::artifacts::atomic_write(&dir.join("pr-body.md"), &pr_body(state, &report))?;
    if changed_paths.is_empty() {
        // An evidence-only ticket completes at its unchanged immutable base.
        state.merged_commit = state.verified_head.clone();
        state.status = ImplementationStatus::Completed;
        save(dir, state)?;
        return Ok(());
    }
    state.status = ImplementationStatus::ReadyToPublish;
    save(dir, state)
}

fn ensure_correction_has_changes(
    runner: &Runner,
    repository: &Path,
    correction_baseline: Option<&str>,
) -> anyhow::Result<()> {
    let Some(baseline) = correction_baseline else {
        return Ok(());
    };
    let current_head = runner.git(repository, &["rev-parse", "HEAD"])?;
    let staged = runner.git(repository, &["diff", "--cached", "--name-only", "-z"])?;
    validate_correction_changes(baseline, &current_head, &staged)
}

fn validate_correction_changes(
    baseline: &str,
    current_head: &str,
    staged_paths: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        current_head != baseline || !staged_paths.trim().is_empty(),
        "Author correction produced no implementation edits; the previously verified report and lifecycle evidence were preserved"
    );
    Ok(())
}

#[cfg(test)]
#[test]
/// This exercises `finalize_verified` against Git, proving a no-edit correction exits before the
/// verified report or lifecycle evidence changes. A pure guard test cannot prove call ordering.
/// External dependency: Git; setup cost: one temporary repository and sentinel evidence files.
fn no_edit_correction_preserves_verified_artifacts() {
    use std::{
        process::Command,
        sync::{Arc, atomic::AtomicBool, mpsc},
        time::{Duration, Instant},
    };

    let dir = tempfile::tempdir().unwrap();
    let repository = dir.path().join("task");
    std::fs::create_dir(&repository).unwrap();
    let run_git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(&repository)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    run_git(&["init", "--quiet", "--initial-branch=main"]);
    run_git(&["config", "user.name", "Test User"]);
    run_git(&["config", "user.email", "test@example.invalid"]);
    std::fs::write(repository.join("source.txt"), "verified source\n").unwrap();
    run_git(&["add", "source.txt"]);
    run_git(&["commit", "--quiet", "-m", "verified source"]);
    let baseline = run_git(&["rev-parse", "HEAD"]);
    let (progress, _receiver) = mpsc::channel();
    let runner = Runner {
        gh: "unused".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(60),
        cancel: Arc::new(AtomicBool::new(false)),
        progress,
        authorization_verifier: None,
    };
    let prior_report = b"previous verified report";
    let author = b"previous verified author";
    let lifecycle = b"previous lifecycle QA receipt";
    std::fs::write(dir.path().join("verified-report.json"), prior_report).unwrap();
    std::fs::write(dir.path().join("verified-author-identity-v1.json"), author).unwrap();
    std::fs::write(dir.path().join("lifecycle-receipt.json"), lifecycle).unwrap();

    let mut state: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "task.md",
        "ticket_text": "# Task\n\nFeature: 00000000-0000-4000-8000-000000000001\n",
        "branch": "topic/task",
        "base": "main",
        "base_commit": baseline.clone(),
        "task_repository": repository.clone(),
        "task_repository_kind": "clone",
        "status": "verifying",
        "detail": "",
        "pr_url": null,
        "verified_head": baseline.clone()
    }))
    .unwrap();
    let replacement_report = Report {
        status: ReportStatus::Complete,
        blocker_disposition: BlockerDisposition::None,
        summary: "replacement report".into(),
        acceptance_criteria: Vec::new(),
        verification: Vec::new(),
        remaining: Vec::new(),
        human_choices: Vec::new(),
    };

    let result = finalize_verified(
        None,
        dir.path(),
        &mut state,
        &runner,
        replacement_report,
        &baseline,
        Some(&baseline),
    );

    assert!(result.is_err_and(|error| error.to_string().contains("no implementation edits")));
    assert_eq!(state.verified_head.as_deref(), Some(baseline.as_str()));
    assert_eq!(
        std::fs::read(dir.path().join("verified-report.json")).unwrap(),
        prior_report
    );
    assert_eq!(
        std::fs::read(dir.path().join("verified-author-identity-v1.json")).unwrap(),
        author
    );
    assert_eq!(
        std::fs::read(dir.path().join("lifecycle-receipt.json")).unwrap(),
        lifecycle
    );
}
