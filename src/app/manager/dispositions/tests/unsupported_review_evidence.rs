use super::*;
use std::{path::Path, process::Command};

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .expect("git is installed");
    assert!(output.status.success(), "git {args:?}");
}

fn feature(markdown: &str, id: &str, title: &str) -> String {
    crate::domain::ArtifactIdentity::preserve_markdown(markdown, None, id, title).unwrap()
}

fn contest(feature_id: &str, finding: &str, hash: &str) -> Work {
    let mut work = Work::new(
        String::new(),
        format!("Independent arbitration: {finding}"),
        "Assess the contested finding".into(),
        format!(
            "Snapshot hash: {hash}\nArbitration evidence: product-spec:reporting-contract\nArbitration evidence SHA-256: {}\nArbitration source quote: Empty results produce a valid file.\nArbitration rationale: The product specification directly requires a valid empty export.",
            "a".repeat(64)
        ),
    );
    work.kind = WorkKind::PlanReviewDisposition;
    work.status = WorkStatus::NeedsAttention;
    work.feature_id = Some(feature_id.into());
    work.key = format!("task:manager-plan-contest:{hash}:{finding}");
    work
}

#[test]
// Production boundary: persisted contest selection must guard issuance before claiming work,
// keep the blocked card and attempt budget intact across ticks, and continue to another contest.
// A predicate unit test cannot prove that Project persistence preserves those lifecycle effects.
// External dependencies: Git only; setup cost: one temporary repository and three contest cards.
fn unsupported_selector_stays_blocked_across_ticks_without_spending_budget() {
    let temp = tempfile::tempdir().unwrap();
    git(temp.path(), &["init", "-q"]);
    git(temp.path(), &["config", "user.name", "Fixture User"]);
    git(
        temp.path(),
        &["config", "user.email", "fixture@example.invalid"],
    );
    std::fs::write(temp.path().join("README.md"), "fixture\n").unwrap();
    git(temp.path(), &["add", "README.md"]);
    git(temp.path(), &["commit", "-qm", "fixture"]);
    let mut project = crate::app::session::test_support::project_from(temp.path());
    let base = "# CHG-021: Report exports\n\n## Intent\n\nHelp operators export reports.\n\n## Current Behavior\n\nReports cannot be exported.\n\n## Desired Behavior\n\nOperators can download reports.\n\n## Scope\n\n- CSV export\n\n## Requirements\n\n- REQ-001: Exports include selected rows.\n\n## Acceptance Criteria\n\n1. Empty results produce a valid file.\n";
    let unsupported = feature(
        &format!("{base}\n## Review Evidence\n\nsealed-workspace-byte-integrity-v1\n"),
        "CHG-021",
        "Report exports",
    );
    let invalid_selector = feature(
        &format!("{base}\n## Review Evidence\n\nunknown-selector-v9\n"),
        "CHG-022",
        "Invalid selector fixture",
    );
    let supported = feature(base, "CHG-023", "Audit exports");
    project.state.active_features = vec![
        ("CHG-021".into(), unsupported),
        ("CHG-022".into(), invalid_selector),
        ("CHG-023".into(), supported),
    ];
    let blocked_hash = "b".repeat(64);
    let invalid_hash = "d".repeat(64);
    let supported_hash = "c".repeat(64);
    project
        .planning_work
        .push(contest("CHG-021", "F-1", &blocked_hash));
    project
        .planning_work
        .push(contest("CHG-022", "F-2", &invalid_hash));
    project
        .planning_work
        .push(contest("CHG-023", "F-3", &supported_hash));
    project.save_planning_work().unwrap();

    let selected = next_plan_arbitration(&mut project).unwrap();
    assert_eq!(
        selected.0, "CHG-023",
        "a blocked contest must not stall later work"
    );
    assert_eq!(project.planning_work[0].status, WorkStatus::NeedsAttention);
    assert!(project.planning_work[0].detail.contains(
        "Arbitration blocked: this plan selects sealed-workspace-byte-integrity-v1 review evidence"
    ));
    assert_eq!(
        project.planning_work[0]
            .detail
            .lines()
            .filter(|line| line.starts_with("Arbitration attempt failed: ")
                || line.starts_with("Independent arbitration receipt: "))
            .count(),
        0,
        "unsupported evidence must not consume the arbitration attempt budget"
    );
    assert_eq!(project.planning_work[1].status, WorkStatus::NeedsAttention);
    assert!(
        project.planning_work[1]
            .detail
            .contains("Arbitration blocked: Review Evidence must name an exact supported selector")
    );
    assert_eq!(
        project.planning_work[1]
            .detail
            .lines()
            .filter(|line| line.starts_with("Arbitration attempt failed: ")
                || line.starts_with("Independent arbitration receipt: "))
            .count(),
        0,
        "invalid selector metadata must not consume the arbitration attempt budget"
    );
    let blocked_detail = project.planning_work[0].detail.clone();
    let invalid_detail = project.planning_work[1].detail.clone();

    for _ in 0..3 {
        assert!(next_plan_arbitration(&mut project).is_none());
    }
    assert_eq!(project.planning_work[0].status, WorkStatus::NeedsAttention);
    assert_eq!(project.planning_work[0].detail, blocked_detail);
    assert_eq!(project.planning_work[1].status, WorkStatus::NeedsAttention);
    assert_eq!(project.planning_work[1].detail, invalid_detail);
}
