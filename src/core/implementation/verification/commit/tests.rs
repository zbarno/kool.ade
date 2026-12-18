use super::*;

#[test]
fn no_op_correction_keeps_pending_report_separate_from_verified_report() {
    let dir = tempfile::tempdir().unwrap();
    let prior_report = b"previous verified report";
    let pending_report = b"new pending report";
    std::fs::write(dir.path().join("verified-report.json"), prior_report).unwrap();

    persist_pending_qa_report(dir.path(), pending_report).unwrap();
    let no_op = validate_correction_changes("baseline", "baseline", "");

    assert!(no_op.is_err());
    assert_eq!(
        std::fs::read(dir.path().join("verified-report.json")).unwrap(),
        prior_report
    );
    assert_eq!(
        std::fs::read(dir.path().join(QA_CORRECTION_PENDING_REPORT_FILE)).unwrap(),
        pending_report
    );
}

#[test]
fn precommit_receipt_rejects_a_different_parent_or_tree() {
    let parent = "a".repeat(40);
    let tree = "b".repeat(40);
    assert!(precommit_commit_matches(&parent, &tree, &parent, &tree));
    assert!(!precommit_commit_matches(
        &parent,
        &tree,
        &"c".repeat(40),
        &tree
    ));
    assert!(!precommit_commit_matches(
        &parent,
        &tree,
        &parent,
        &"d".repeat(40)
    ));
}

#[test]
/// Simulates interruption at the former lifecycle/report gap: the recoverable report and state
/// must already be durable before the lifecycle transition can be attempted.
fn verified_candidate_is_persisted_before_lifecycle_advancement() {
    let dir = tempfile::tempdir().unwrap();
    let mut state: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "task.md",
        "ticket_text": "# Task\n\nFeature: 00000000-0000-4000-8000-000000000001\n",
        "branch": "topic/task",
        "base": "main",
        "base_commit": "a".repeat(40),
        "task_repository": dir.path().join("task"),
        "task_repository_kind": "clone",
        "status": "verifying",
        "detail": ""
    }))
    .unwrap();
    state.verified_head = Some("b".repeat(40));
    state.status = ImplementationStatus::ReadyToPublish;
    let report = Report {
        status: ReportStatus::Complete,
        blocker_disposition: BlockerDisposition::None,
        summary: "verified corrective candidate".into(),
        acceptance_criteria: Vec::new(),
        verification: Vec::new(),
        remaining: Vec::new(),
        human_choices: Vec::new(),
    };

    persist_verified_candidate(dir.path(), &state, &report).unwrap();

    let saved_report: Report =
        serde_json::from_slice(&std::fs::read(dir.path().join("verified-report.json")).unwrap())
            .unwrap();
    let saved_state =
        crate::core::implementation::read_state_file(&dir.path().join("state.json")).unwrap();
    assert_eq!(saved_report.summary, report.summary);
    assert_eq!(saved_state.verified_head, state.verified_head);
    assert_eq!(saved_state.status, ImplementationStatus::ReadyToPublish);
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
        VerifiedCommitBinding {
            head: &baseline,
            correction_baseline: Some(&baseline),
            qa_correction_author: None,
            corrective_author: None,
        },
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
