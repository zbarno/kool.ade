use super::{WorkStatus, unready_interview};
use crate::core::planning_work::{Work, WorkKind};
use crate::harness::prompt_catalog::{ReviewOutcomeV1 as Outcome, ReviewVerdictV1};
use crate::ui::{ApplicationCommand, card_test_support::CardProbe, feature_approval::Action};

fn verdict(hash: &str, outcome: Outcome, pass: bool) -> ReviewVerdictV1 {
    ReviewVerdictV1 {
        subject_hash: hash.into(),
        examined_files: vec![],
        tested_evidence_ids: vec![],
        unexamined_areas: vec![],
        pass,
        outcome: Some(outcome),
        coverage: vec![],
        findings: vec![],
        untested: vec![],
    }
}

fn action(verdict: Option<ReviewVerdictV1>, confirmed: bool) -> Action {
    let hash = "a".repeat(64);
    Action {
        id: "FEATURE-TEST".into(),
        specification: "Synthetic plan".into(),
        approved: confirmed,
        user_confirmed: confirmed,
        ready: true,
        plan_snapshot: Some(crate::core::lifecycle::PlanSnapshotV1 {
            schema_version: 1,
            uid: "snapshot".into(),
            feature_uid: "feature-uid".into(),
            feature_id: "FEATURE-TEST".into(),
            capability_id: None,
            review_evidence: None,
            original_goal_ref: "goal".into(),
            original_goal: "Synthetic goal".into(),
            intent: "test".into(),
            outcome: "test".into(),
            current_state: "old".into(),
            target_behavior: "new".into(),
            scope: vec![],
            non_goals: vec![],
            requirements: vec![],
            acceptance_criteria: vec![],
            architecture: "test".into(),
            dependencies: vec![],
            risks: vec![],
            security_constraints: vec![],
            test_strategy: "test".into(),
            deployment_notes: String::new(),
            open_questions: vec![],
            deferred_assumptions: vec![],
            decisions: String::new(),
            spec_revision: "3".into(),
            approval_contract_sha256: hash.clone(),
            content_hash: hash,
            author_run_id: Some("run".into()),
            author_session_id: None,
        }),
        review_verdict: verdict,
        prepare_tasks: false,
        retry_review: true,
        compare_plans: false,
        plan_comparison: None,
        review_recovery: false,
    }
}

fn work() -> Work {
    let mut payload = unready_interview();
    payload.ready = true;
    payload.cause = None;
    let mut work = Work::new(
        "work".into(),
        "Review plan".into(),
        "Synthetic goal".into(),
        "Ready".into(),
    );
    work.kind = WorkKind::PlanConfirmation;
    work.status = WorkStatus::InProgress;
    work.feature_id = Some("FEATURE-TEST".into());
    work.plan_confirmation = Some(payload);
    work
}

fn frame(
    receipt: Option<ReviewVerdictV1>,
    confirmed: bool,
    busy: bool,
    include_action: bool,
) -> (egui::FullOutput, CardProbe) {
    let mut surface = CardProbe::default();
    if include_action {
        surface.actions.push(action(receipt, confirmed));
    }
    surface.busy = busy;
    let work = work();
    let board = crate::ui::planning_board::ViewModel::default();
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            super::super::paint(ui, &mut surface, &work, &[], &board);
        });
    });
    output.textures_delta.clear();
    (output, surface)
}

fn contains(output: &egui::FullOutput, text: &str) -> bool {
    output
        .shapes
        .iter()
        .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(text)))
}

fn retry_click(busy: bool) -> Vec<ApplicationCommand> {
    let mut surface = CardProbe::default();
    surface.actions.push(action(
        Some(verdict(&"a".repeat(64), Outcome::ReviewUnable, false)),
        true,
    ));
    surface.busy = busy;
    let work = work();
    let board = crate::ui::planning_board::ViewModel::default();
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            super::super::paint(ui, &mut surface, &work, &[], &board);
        });
    });
    let pos = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Retry independent review" => {
                Some(t.pos + t.galley.mesh_bounds.center().to_vec2())
            }
            _ => None,
        })
        .expect("retry control is rendered");
    output.textures_delta.clear();
    let mut events = vec![egui::Event::PointerMoved(pos)];
    events.extend(
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }),
    );
    let mut output = ctx.run_ui(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                super::super::paint(ui, &mut surface, &work, &[], &board);
            });
        },
    );
    output.textures_delta.clear();
    surface.dispatched
}

fn preapproval_retry_click(busy: bool) -> Vec<ApplicationCommand> {
    let mut surface = CardProbe::default();
    surface.actions.push(action(None, false));
    surface.busy = busy;
    let mut work = work();
    let payload = work.plan_confirmation.as_mut().unwrap();
    payload.ready = false;
    payload.cause = Some(crate::core::planning_work::PlanNotReadyCause::AssessmentNeeded);
    payload.evaluation_prompted_for = Some(payload.snapshot_spec_revision.clone());
    work.status = WorkStatus::NeedsAttention;
    let board = crate::ui::planning_board::ViewModel::default();
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            super::super::paint(ui, &mut surface, &work, &[], &board);
        });
    });
    let pos = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Retry readiness check" => {
                Some(t.pos + t.galley.mesh_bounds.center().to_vec2())
            }
            _ => None,
        })
        .expect("pre-approval retry control is rendered");
    output.textures_delta.clear();
    let mut events = vec![egui::Event::PointerMoved(pos)];
    events.extend(
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }),
    );
    let mut output = ctx.run_ui(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                super::super::paint(ui, &mut surface, &work, &[], &board);
            });
        },
    );
    output.textures_delta.clear();
    surface.dispatched
}

/// Full production painter boundary: receipts drive rendered Task Details copy and retry availability.
/// Headless egui verifies pixels-facing text and interaction; synthetic state, no external services.
#[test]
fn full_plan_confirmation_painter_renders_receipt_states_and_retry() {
    let hash = "a".repeat(64);
    let (pass, _) = frame(Some(verdict(&hash, Outcome::Pass, true)), true, false, true);
    assert!(contains(&pass, "Plan review complete"));
    assert!(!contains(&pass, "review is running"));
    let (fail, _) = frame(
        Some(verdict(&hash, Outcome::BlockingFindings, false)),
        true,
        false,
        true,
    );
    assert!(contains(&fail, "Independent review found issues"));
    assert!(!contains(&fail, "review is running"));
    let (unable, _) = frame(
        Some(verdict(&hash, Outcome::ReviewUnable, false)),
        true,
        false,
        true,
    );
    assert!(contains(&unable, "Plan review is paused"));
    assert!(!contains(&unable, "review is running"));
    let (stale_verdict, _) = frame(
        Some(verdict(&"b".repeat(64), Outcome::Pass, true)),
        true,
        false,
        true,
    );
    assert!(contains(&stale_verdict, "Plan status unavailable"));
    assert!(contains(
        &stale_verdict,
        "Approval and review details are unavailable for this plan"
    ));
    assert!(!contains(
        &stale_verdict,
        "Independent plan review is running"
    ));
    assert!(!contains(
        &stale_verdict,
        "Kool.ad/e is finishing the independent review"
    ));
    assert!(!contains(&stale_verdict, "Your approval is recorded"));
    assert!(!contains(&stale_verdict, "Nothing is approved"));
    let (preapproval, _) = frame(None, false, false, true);
    assert!(contains(&preapproval, "Nothing is approved"));
    assert!(!contains(&preapproval, "independent review is running"));
    assert!(!contains(&preapproval, "Preparing the plan for review"));
    assert!(!contains(&preapproval, "checking the current plan"));
    let (missing_action, _) = frame(None, false, false, false);
    assert!(contains(&missing_action, "Plan status unavailable"));
    assert!(contains(
        &missing_action,
        "Approval and review details are unavailable for this plan"
    ));
    assert!(!contains(
        &missing_action,
        "Independent plan review is running"
    ));
    assert!(!contains(&missing_action, "independent review is running"));
    assert!(!contains(&missing_action, "review is in progress"));
    assert!(!contains(&missing_action, "review is active"));
    assert!(!contains(
        &missing_action,
        "waiting on the independent plan review"
    ));
    assert!(!contains(&missing_action, "Nothing is approved"));
    assert!(!contains(&missing_action, "Your approval is recorded"));
    assert!(
        matches!(retry_click(false).as_slice(), [ApplicationCommand::ApproveFeatureForBoard { id }] if id == "FEATURE-TEST")
    );
    assert!(retry_click(true).is_empty());
    assert!(matches!(
        preapproval_retry_click(false).as_slice(),
        [ApplicationCommand::RetryPlanReadiness { work_key, .. }] if work_key == "work"
    ));
    assert!(preapproval_retry_click(true).is_empty());
}
