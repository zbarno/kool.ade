use super::*;

use crate::{
    core::{
        git_intent::{GitIntentSelectionV1, PublicationModeV1},
        implementation::issue_source::{GitHubIssue, GitHubIssueSource},
        planning_work::{self, WorkKind},
    },
    ui::ApplicationCommand,
};

// Exercise New Task dispatch and private persistence across a change of origin.
// Parsing tests cannot prove that dispatch rechecks scope before saving. The
// existing board fixture uses one temporary Git checkout and no network or provider.
#[test]
fn new_task_saves_issue_evidence_only_for_the_current_primary_origin() {
    const ORIGIN: &str = "https://github.com/example/fixture.git";
    const OTHER_ORIGIN: &str = "https://github.com/example/other.git";
    const GOAL: &str = "Preserve selection when reopening the board";
    let git = |path: &std::path::Path, args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let mut app = crate::app::root::board_tests::fixture_with_origin(|path| {
        git(path, &["remote", "add", "origin", ORIGIN]);
        git(path, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(
            path,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        );
        ORIGIN.into()
    });
    app.task_harness = Some(Box::new(StoppedHarness {
        wait_for_cancel: true,
    }));
    let Screen::Connected(project) = &app.screen else {
        panic!("fixture must be connected");
    };
    let checkout = project.state.repo_root.clone();
    let store = project.state.planning_store.clone();
    // Branch approval queries the advertised remote branch. A temporary
    // operator Git config serves both synthetic origins from the local fixture
    // without weakening the production ban on repository-local rewrites.
    let config = tempfile::NamedTempFile::new().unwrap();
    let local_url = url::Url::from_file_path(&checkout).unwrap();
    std::fs::write(
        config.path(),
        format!("[url \"{local_url}\"]\n\tinsteadOf = {ORIGIN}\n\tinsteadOf = {OTHER_ORIGIN}\n"),
    )
    .unwrap();
    let mut environment = crate::test_support::ProcessEnvironmentGuard::new();
    environment.set("GIT_CONFIG_GLOBAL", config.path());
    let original_count = planning_work::load(&store).unwrap().len();
    let source = GitHubIssueSource {
        repository: "github.com/example/fixture".into(),
        issue: GitHubIssue {
            id: "I_fixture_14".into(),
            number: 14,
            url: "https://github.com/example/fixture/issues/14".into(),
            title: "Board loses selection after reopening".into(),
            body: "Select a task, close the board, then reopen it.".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        },
        source_digest: "a".repeat(64),
    };
    let create = || ApplicationCommand::CreatePlanningTask {
        kind: WorkKind::Bug,
        description: GOAL.into(),
        parent_uid: None,
        issue_source: Some(Box::new(source.clone())),
        git_intents: std::collections::BTreeMap::from([(
            "root".into(),
            GitIntentSelectionV1 {
                source_ref: "main".into(),
                destination_ref: "main".into(),
                publication_mode: PublicationModeV1::HoldForReview,
            },
        )]),
        routing_overrides: Default::default(),
    };

    git(&checkout, &["remote", "set-url", "origin", OTHER_ORIGIN]);
    app.dispatch_ui_command(create());
    assert_eq!(
        app.toasts.last_message(),
        Some("The issue must belong to the primary GitHub repository selected for this task."),
    );
    assert_eq!(planning_work::load(&store).unwrap().len(), original_count);

    git(&checkout, &["remote", "set-url", "origin", ORIGIN]);
    app.dispatch_ui_command(create());
    drop(environment);
    let saved = planning_work::load(&store).unwrap();
    assert_eq!(saved.len(), original_count + 1);
    let task = saved.last().unwrap();
    assert_eq!(task.kind, WorkKind::Bug);
    assert_eq!(task.original_goal.as_deref(), Some(GOAL));
    assert_eq!(task.github_issue_source.as_ref(), Some(&source));
    app.cancel_task_reply(&task.key);
    complete(&mut app);
}
