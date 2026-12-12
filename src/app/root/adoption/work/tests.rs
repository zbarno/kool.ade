use super::*;

#[test]
fn documentation_refresh_cannot_finish_without_document_updates() {
    use crate::core::planning_work::{Work, WorkKind, WorkStatus};
    let temp = tempfile::tempdir().unwrap();
    let code_root = temp.path().join("code");
    std::fs::create_dir_all(&code_root).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(["-C"])
            .arg(&code_root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Fixture User"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    std::fs::write(code_root.join("README.md"), "fixture\n").unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-qm", "fixture code"]);
    let mut project = crate::app::session::test_support::project_from(&code_root);
    let store = crate::artifacts::planning_store::PlanningStore::for_code_repository(
        project.state.planning_store.project_id,
        temp.path().join("private-state"),
        &code_root,
    );
    project.state = crate::core::state::PlannerState::load_with_store(&code_root, &store).unwrap();
    let mut work = Work::new(
        "task:docs".into(),
        "Refresh docs".into(),
        "Inspect docs".into(),
        "".into(),
    );
    work.kind = WorkKind::DocumentationRefresh;
    project.planning_work.push(work);
    for (updates, expected) in [
        (Vec::new(), WorkStatus::NeedsAttention),
        (
            vec![("product:overview".into(), "Verified documentation".into())],
            WorkStatus::Done,
        ),
    ] {
        let outcome = applied(project.state.clone(), updates);
        update(&mut project, "task:docs", &outcome, false, false, false);
        assert_eq!(project.planning_work[0].status, expected);
    }
}

fn applied(state: crate::core::state::PlannerState, updates: Vec<(String, String)>) -> TurnOutcome {
    TurnOutcome::Applied {
        state: Box::new(state),
        receipt: crate::core::apply::ApplyReceipt {
            draft_written: false,
            items_written: false,
            summary: "Fixture".into(),
            changed_store_paths: vec![],
        },
        normalized: Box::new(crate::core::validation::NormalizedTurn {
            assistant_message: "Refresh complete".into(),
            change_summary: None,
            document_updates: updates,
            planning_tasks: vec![],
            task_intent_context: None,
            change_status_updates: Default::default(),
            additional_planning_artifacts: vec![],
            added: vec![],
            updates: vec![],
            resolved: vec![],
            next_question_id: None,
            requested_action: None,
            follow_up_task: None,
            warnings: vec![],
            workflow: None,
            task_batch: None,
            plan_comparison: None,
        }),
        save_result: Ok("fixture".into()),
        elapsed: std::time::Duration::ZERO,
        stderr_tail: String::new(),
    }
}

#[test]
fn only_a_current_review_card_reply_rearms_an_eligible_assessment() {
    use crate::core::planning_work::{PlanConfirmationV1, PlanNotReadyCause, Work, WorkKind};
    let mut app = crate::app::root::board_tests::fixture();
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let key = "plan-confirmation:test";
    let mut work = Work::new(key.into(), "Plan".into(), "Review".into(), String::new());
    work.kind = WorkKind::PlanConfirmation;
    work.plan_confirmation = Some(PlanConfirmationV1 {
        schema_version: 1,
        feature_uid: uuid::Uuid::new_v4().to_string(),
        snapshot_content_hash: "a".repeat(64),
        snapshot_spec_revision: "b".repeat(64),
        pin_is_published: false,
        ready: false,
        cause: Some(PlanNotReadyCause::AssessmentNeeded),
        blockers: vec!["Missing assessment".into()],
        interview_refresh: None,
        readiness_refresh: None,
        evaluation_prompted_for: Some("b".repeat(64)),
        announced_ready: None,
        evaluated_at_unix_ms: 1,
    });
    project.planning_work.push(work);
    let outcome = applied(project.state.clone(), vec![]);
    for (cause, task_reply, superseded, should_rearm) in [
        (PlanNotReadyCause::AssessmentNeeded, false, false, false),
        (PlanNotReadyCause::AssessmentNeeded, true, true, false),
        (PlanNotReadyCause::AssessmentNeeded, true, false, true),
        (
            PlanNotReadyCause::RequirementsOutstanding,
            true,
            false,
            true,
        ),
        (PlanNotReadyCause::MalformedDocument, true, false, false),
    ] {
        let card = project
            .planning_work
            .iter_mut()
            .find(|w| w.key == key)
            .unwrap();
        let payload = card.plan_confirmation.as_mut().unwrap();
        payload.evaluation_prompted_for = Some(payload.snapshot_spec_revision.clone());
        payload.cause = Some(cause);
        update(project, key, &outcome, false, task_reply, superseded);
        let card = project.planning_work.iter().find(|w| w.key == key).unwrap();
        let payload = card.plan_confirmation.as_ref().unwrap();
        assert!(!payload.ready);
        assert_eq!(payload.evaluation_prompted_for.is_none(), should_rearm);
    }
}
