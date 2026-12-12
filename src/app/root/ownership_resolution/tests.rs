use super::*;

use crate::app::root::{Screen, board_tests::fixture};
use crate::core::planning_work::{PlanConfirmationV1, PlanNotReadyCause, TaskIntentCycleV1, Work};

fn active_feature_document(uid: &str) -> String {
    format!(
        "# FEAT-SYNTHETIC: Ownership fixture\n\n<!-- koolade-artifact-id:v1 {{\"uid\":\"{uid}\",\"displayId\":\"FEAT-SYNTHETIC\",\"title\":\"Ownership fixture\"}} -->\n\n<!-- koolade-change:v1 {{\"schemaVersion\":2,\"uid\":\"{uid}\",\"displayId\":\"FEAT-SYNTHETIC\",\"status\":\"ready\"}} -->\n"
    )
}

fn root(feature_uid: &str, key: &str, status: WorkStatus) -> Work {
    let mut root = Work::new(
        key.into(),
        "Synthetic request".into(),
        "Plan it".into(),
        "Draft".into(),
    );
    root.kind = WorkKind::Feature;
    root.status = status;
    root.feature_uid = Some(feature_uid.into());
    root.task_intent_uid = Some(root.uid.clone());
    let cycle_uid = root.uid.clone();
    root.task_intent_cycle_uid = Some(cycle_uid.clone());
    root.task_intent_cycles.push(TaskIntentCycleV1 {
        uid: cycle_uid,
        sequence: 1,
        goal: "Synthetic request".into(),
        work_uid: root.uid.clone(),
        started_at_ms: None,
    });
    root
}

#[test]
fn clarification_planner_fence_matches_exact_feature_and_fails_closed_without_identity() {
    assert!(super::clarification_planner_conflicts(
        true,
        None,
        None,
        "feature-a"
    ));
    assert!(super::clarification_planner_conflicts(
        true,
        Some(&("feature-a".into(), 3, "revision".into())),
        None,
        "feature-a"
    ));
    assert!(!super::clarification_planner_conflicts(
        true,
        Some(&("feature-b".into(), 3, "revision".into())),
        None,
        "feature-a"
    ));
    assert!(super::clarification_planner_conflicts(
        false,
        None,
        Some(&("feature-a".into(), 3)),
        "feature-a"
    ));
}

#[test]
// Exercises the production UI-command dispatch through the private planning
// store: a parked root may be detached while its liveness child and history
// remain, and replaying the stale selection must leave persisted state intact.
// Unit tests cannot prove this save/reload/dispatch boundary; the fixture uses
// a local temp repository and no Docker, SSH, provider, or network services.
fn dispatch_persists_safe_in_review_competitor_detachment_and_rejects_stale_selection() {
    let mut app = fixture();
    let Screen::Connected(project) = &mut app.screen else {
        panic!("fixture must be connected");
    };
    let feature_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let mut canonical = root(&feature_uid, "task:canonical", WorkStatus::Todo);
    let canonical_uid = canonical.uid.clone();
    let canonical_cycle = canonical.task_intent_cycle_uid.clone().unwrap();
    let competing = root(&feature_uid, "task:competing", WorkStatus::InReview);
    let competing_uid = competing.uid.clone();
    let competing_cycle = competing.task_intent_cycle_uid.clone().unwrap();
    let child = crate::core::planning_work::liveness_recovery_task(
        &competing,
        &competing_cycle,
        "A prior liveness check parked this root.",
    );
    assert_eq!(child.status, WorkStatus::Todo);

    let blocker = "Human-readable ownership explanation.".to_owned();
    let feature_tail = feature_uid
        .replace('-', "")
        .chars()
        .take(12)
        .collect::<String>();
    let cycle_segment = canonical_cycle
        .replace('-', "")
        .chars()
        .take(8)
        .collect::<String>();
    let mut card = Work::new(
        format!("plan-confirmation-{feature_tail}-{cycle_segment}"),
        "Review plan".into(),
        "Review".into(),
        blocker.clone(),
    );
    card.kind = WorkKind::PlanConfirmation;
    card.status = WorkStatus::NeedsAttention;
    card.feature_uid = Some(feature_uid.clone());
    card.task_intent_uid = Some(canonical_uid.clone());
    card.task_intent_cycle_uid = Some(canonical_cycle.clone());
    card.parent_uid = Some(canonical_uid.clone());
    card.plan_confirmation = Some(PlanConfirmationV1 {
        schema_version: crate::core::planning_work::PLAN_CONFIRMATION_SCHEMA,
        feature_uid: feature_uid.clone(),
        snapshot_content_hash: "a".repeat(64),
        snapshot_spec_revision: "fixture-revision".into(),
        pin_is_published: false,
        ready: false,
        cause: Some(PlanNotReadyCause::AmbiguousTaskIntentOwnership),
        blockers: vec![blocker],
        evaluation_prompted_for: None,
        interview_refresh: None,
        readiness_refresh: None,
        announced_ready: None,
        evaluated_at_unix_ms: 1,
    });
    canonical.feature_id = Some("FEAT-SYNTHETIC".into());
    project.planning_work = vec![canonical, competing, child, card];
    let feature = active_feature_document(&feature_uid);
    project.state.active_features = vec![("FEAT-SYNTHETIC".into(), feature)];
    project.state.active_feature = project.state.active_features.first().cloned();
    let revision = crate::core::planning_work::save_expected(
        &project.state.planning_store,
        &project.planning_work,
        &project.state.baseline_planning_revision,
    )
    .unwrap();
    project.state.baseline_planning_revision = revision;
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    let card_uid = project
        .planning_work
        .iter()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .unwrap()
        .uid
        .clone();
    let card_key = project
        .planning_work
        .iter()
        .find(|item| item.uid == card_uid)
        .unwrap()
        .key
        .clone();
    let before_busy_dispatch = serde_json::to_vec(
        &crate::core::planning_work::load(&project.state.planning_store).unwrap(),
    )
    .unwrap();
    project.state.active_features.clear();
    project.state.active_feature = None;
    app.dispatch_ui_command(crate::ui::ApplicationCommand::ResolvePlanOwnership {
        card_uid: Some(card_uid.clone()),
        feature_uid: feature_uid.clone(),
        canonical_uid: canonical_uid.clone(),
        canonical_cycle_uid: canonical_cycle.clone(),
        competing_uid: competing_uid.clone(),
        competing_cycle_uid: competing_cycle.clone(),
    });
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!();
    };
    assert_eq!(
        serde_json::to_vec(
            &crate::core::planning_work::load(&project.state.planning_store).unwrap()
        )
        .unwrap(),
        before_busy_dispatch,
        "existing-card recovery must reject when the exact active feature is unavailable"
    );
    assert!(
        app.toasts
            .last_message()
            .unwrap()
            .contains("exact active feature identity")
    );
    let feature = active_feature_document(&feature_uid);
    project.state.active_features = vec![("FEAT-SYNTHETIC".into(), feature)];
    project.state.active_feature = project.state.active_features.first().cloned();
    project.active_planning_work = Some(card_key);

    app.dispatch_ui_command(crate::ui::ApplicationCommand::ResolvePlanOwnership {
        card_uid: Some(card_uid.clone()),
        feature_uid: feature_uid.clone(),
        canonical_uid: canonical_uid.clone(),
        canonical_cycle_uid: canonical_cycle.clone(),
        competing_uid: competing_uid.clone(),
        competing_cycle_uid: competing_cycle.clone(),
    });
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!();
    };
    assert_eq!(
        serde_json::to_vec(
            &crate::core::planning_work::load(&project.state.planning_store).unwrap()
        )
        .unwrap(),
        before_busy_dispatch,
        "ownership recovery must wait while its readiness card owns active planning work"
    );
    project.active_planning_work = None;
    project.activity.pending_clarification_planner = Some((feature_uid.clone(), 4));
    app.dispatch_ui_command(crate::ui::ApplicationCommand::ResolvePlanOwnership {
        card_uid: Some(card_uid.clone()),
        feature_uid: feature_uid.clone(),
        canonical_uid: canonical_uid.clone(),
        canonical_cycle_uid: canonical_cycle.clone(),
        competing_uid: competing_uid.clone(),
        competing_cycle_uid: competing_cycle.clone(),
    });
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!();
    };
    assert_eq!(
        serde_json::to_vec(
            &crate::core::planning_work::load(&project.state.planning_store).unwrap()
        )
        .unwrap(),
        before_busy_dispatch,
        "ownership recovery must wait for a queued clarification Planner for this feature"
    );
    project.activity.pending_clarification_planner = None;

    app.dispatch_ui_command(crate::ui::ApplicationCommand::ResolvePlanOwnership {
        card_uid: Some(card_uid.clone()),
        feature_uid: feature_uid.clone(),
        canonical_uid: canonical_uid.clone(),
        canonical_cycle_uid: canonical_cycle,
        competing_uid: competing_uid.clone(),
        competing_cycle_uid: competing_cycle.clone(),
    });

    let Screen::Connected(project) = &mut app.screen else {
        unreachable!();
    };
    let persisted = crate::core::planning_work::load(&project.state.planning_store).unwrap();
    let detached = persisted
        .iter()
        .find(|item| item.uid == competing_uid)
        .unwrap();
    assert!(detached.feature_uid.is_none());
    assert_eq!(detached.status, WorkStatus::InReview);
    let child = persisted
        .iter()
        .find(|item| item.parent_uid.as_deref() == Some(competing_uid.as_str()))
        .unwrap();
    assert!(child.feature_uid.is_none());
    assert_eq!(child.status, WorkStatus::Todo);
    let before_stale_dispatch = serde_json::to_vec(&persisted).unwrap();
    let canonical_cycle_uid = project
        .planning_work
        .iter()
        .find(|item| item.uid == canonical_uid)
        .and_then(|item| item.task_intent_cycle_uid.clone())
        .unwrap();
    app.dispatch_ui_command(crate::ui::ApplicationCommand::ResolvePlanOwnership {
        card_uid: Some(card_uid),
        feature_uid,
        canonical_uid,
        canonical_cycle_uid,
        competing_uid,
        competing_cycle_uid: competing_cycle,
    });
    let Screen::Connected(project) = &app.screen else {
        unreachable!();
    };
    assert_eq!(
        serde_json::to_vec(
            &crate::core::planning_work::load(&project.state.planning_store).unwrap(),
        )
        .unwrap(),
        before_stale_dispatch,
        "a stale selection must not mutate the persisted planning graph"
    );
}

#[path = "tests/no_card.rs"]
mod no_card;
