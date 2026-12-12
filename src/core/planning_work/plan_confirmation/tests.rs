//! Unit-level proofs for the canonical plan-confirmation reconciler:
//! idempotence, duplicate collapse, exclusion, multi-feature independence,
//! prompt-once semantics, and lifecycle-status protection. End-to-end flows
//! (real assessment turns, approvals, drift) live in app-level tests.

use super::*;

fn feature_uid() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

struct Fixture {
    _code: tempfile::TempDir,
    state: PlannerState,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let code_root = temp.path().join("code");
    std::fs::create_dir_all(&code_root).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-C"])
            .arg(&code_root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Fixture User"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    std::fs::write(code_root.join("README.md"), "fixture\n").unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-qm", "fixture"]);
    let project = crate::app::session::test_support::project_from(&code_root);
    Fixture {
        _code: temp,
        state: project.state,
    }
}

fn draft_body(uid: &str) -> String {
    format!(
        "# FEAT-TEST: Saved views\n\n<!-- koolade-artifact-id:v1 {{\"uid\":\"{uid}\",\"displayId\":\"FEAT-TEST\",\"title\":\"Saved views\"}} -->\n\n## Intent\n\nAnalysts want reusable saved views so daily context is never lost.\n\n## Current Behavior\n\nViews cannot be saved.\n\n## Desired Behavior\n\nAnalysts can save, list, and reopen saved views.\n\n## Scope\n\n- Persist and restore named views\n- Out of scope: sharing views across users\n\n## Affected Product Areas\n\nView gallery and persistence.\n\n## Requirements\n\n- REQ-001: Saved views are restored after restart.\n\n## Decisions and Assumptions\n\n- Views are stored locally.\n\n## Acceptance Criteria\n\n1. A saved view can be reopened.\n2. The saved list survives relaunch.\n\n<!-- koolade-change:v1 {{\"schemaVersion\":1,\"uid\":\"{uid}\",\"displayId\":\"CHG-TEST\",\"status\":\"draft\"}} -->\n"
    )
}

fn intent_root(feature_uid: &str) -> Work {
    let mut root = Work::new(
        "task:intent-root".into(),
        "Saved views".into(),
        "Plan saved views".into(),
        "Starting".into(),
    );
    root.kind = WorkKind::Feature;
    root.feature_uid = Some(feature_uid.to_owned());
    root
}

fn with_feature(fixture: &Fixture, feature_id: &str, body: &str) -> PlannerState {
    let mut state = fixture.state.clone();
    state.active_features = vec![(feature_id.to_owned(), body.to_owned())];
    state
}

fn run(state: &PlannerState, work: &mut Vec<Work>) -> anyhow::Result<PlanConfirmationReport> {
    super::reconcile(state, work, &std::collections::BTreeSet::new())
}

#[path = "tests/publication.rs"]
mod publication;

#[test]
fn unanchored_features_create_no_card() {
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&feature_uid()));
    let mut work = Vec::new();
    let report = run(&state, &mut work).unwrap();
    assert!(!report.changed);
    assert!(work.is_empty());
}

#[test]
fn duplicate_roots_refresh_existing_stale_card_into_recoverable_ambiguity() {
    let uid = feature_uid();
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&uid));
    let mut first_root = intent_root(&uid);
    first_root.task_intent_uid = Some(first_root.uid.clone());
    first_root.task_intent_cycle_uid = Some(uuid::Uuid::new_v4().hyphenated().to_string());
    let first_cycle = first_root.task_intent_cycle_uid.clone().unwrap();
    let mut work = vec![first_root];
    run(&state, &mut work).unwrap();
    let card_index = work
        .iter()
        .position(|item| item.kind == WorkKind::PlanConfirmation)
        .unwrap();
    let card_uid = work[card_index].uid.clone();
    let pinned_task_uid = work[card_index].parent_uid.clone();
    work[card_index]
        .plan_confirmation
        .as_mut()
        .unwrap()
        .snapshot_spec_revision = "stale-revision".into();
    let mut competing = intent_root(&uid);
    competing.uid = uuid::Uuid::new_v4().hyphenated().to_string();
    competing.task_intent_uid = Some(competing.uid.clone());
    competing.task_intent_cycle_uid = Some(uuid::Uuid::new_v4().hyphenated().to_string());
    let competing_uid = competing.uid.clone();
    let competing_cycle = competing.task_intent_cycle_uid.clone().unwrap();
    work.push(competing);

    let report = run(&state, &mut work).unwrap();
    assert!(report.changed);
    assert!(report.evaluations_wanted.is_empty());
    assert_eq!(
        work.iter()
            .filter(|item| item.kind.starts_task_intent())
            .count(),
        2
    );
    let card = work.iter().find(|item| item.uid == card_uid).unwrap();
    assert_eq!(
        card.parent_uid, pinned_task_uid,
        "existing card pin is preserved"
    );
    assert_eq!(card.status, WorkStatus::NeedsAttention);
    assert_eq!(
        card.plan_confirmation.as_ref().unwrap().cause,
        Some(PlanNotReadyCause::AmbiguousTaskIntentOwnership)
    );
    let reason = &card.plan_confirmation.as_ref().unwrap().blockers[0];
    assert!(reason.contains(&competing_uid));
    assert!(reason.contains(&competing_cycle));
    assert!(reason.contains(&first_cycle));
    assert!(reason.contains("explicitly reconcile"));
    assert!(
        card.detail
            .contains("Multiple TaskIntent roots claim feature UID")
    );
}

#[test]
fn unique_root_reconnect_refreshes_the_same_card_idempotently() {
    let uid = feature_uid();
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&uid));
    let mut work = vec![intent_root(&uid)];
    run(&state, &mut work).unwrap();
    let card_uid = work
        .iter()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .unwrap()
        .uid
        .clone();
    let first = run(&state, &mut work).unwrap();
    assert!(!first.changed);
    assert_eq!(
        work.iter()
            .filter(|item| item.kind == WorkKind::PlanConfirmation)
            .count(),
        1
    );
    assert_eq!(
        work.iter()
            .find(|item| item.kind == WorkKind::PlanConfirmation)
            .unwrap()
            .uid,
        card_uid
    );
}

#[test]
fn explicit_resolution_detaches_only_selected_feature_links_and_preserves_identity_history() {
    let feature = feature_uid();
    let mut canonical = intent_root(&feature);
    canonical.status = WorkStatus::Todo;
    let canonical_uid = canonical.uid.clone();
    let mut competing = intent_root(&feature);
    competing.uid = uuid::Uuid::new_v4().hyphenated().to_string();
    competing.key = format!("task:{}", competing.uid);
    competing.status = WorkStatus::NeedsAttention;
    let competing_uid = competing.uid.clone();
    let mut work = vec![canonical, competing];
    super::super::normalize_task_intents(&mut work);
    let canonical_cycle = work[0].task_intent_cycle_uid.clone().unwrap();
    let competing_cycle = work[1].task_intent_cycle_uid.clone().unwrap();
    let original_cycles = work[1].task_intent_cycles.clone();
    let mut child = Work::new(
        "task:child".into(),
        "Child task".into(),
        "Child".into(),
        "Child detail".into(),
    );
    child.status = WorkStatus::Todo;
    child.parent_uid = Some(competing_uid.clone());
    child.task_intent_uid = Some(competing_uid.clone());
    child.task_intent_cycle_uid = Some(competing_cycle.clone());
    child.feature_uid = Some(feature.clone());
    child.feature_id = Some("F1".into());
    let child_uid = child.uid.clone();
    work.push(child);
    super::resolve_competing_root(
        &mut work,
        &canonical_uid,
        &canonical_cycle,
        &competing_uid,
        &competing_cycle,
    )
    .unwrap();
    assert_eq!(work[0].feature_uid.as_deref(), Some(feature.as_str()));
    assert_eq!(work[1].uid, competing_uid);
    assert!(work[1].feature_uid.is_none());
    assert_eq!(
        work[1].task_intent_uid.as_deref(),
        Some(competing_uid.as_str())
    );
    assert_eq!(
        work[1].task_intent_cycle_uid.as_deref(),
        Some(competing_cycle.as_str())
    );
    assert_eq!(work[1].task_intent_cycles, original_cycles);
    let child = work.iter().find(|item| item.uid == child_uid).unwrap();
    assert!(child.feature_uid.is_none());
    assert_eq!(child.parent_uid.as_deref(), Some(competing_uid.as_str()));
    assert_eq!(
        child.task_intent_uid.as_deref(),
        Some(competing_uid.as_str())
    );
}

#[test]
fn ambiguous_roots_without_card_stay_unassigned_until_exact_recovery_choice() {
    let fx = fixture();
    let feature = feature_uid();
    let body = draft_body(&feature);
    let state = with_feature(&fx, "FEAT-TEST", &body);
    let mut work = vec![intent_root(&feature), intent_root(&feature)];
    work[0].status = WorkStatus::Todo;
    work[1].status = WorkStatus::Todo;
    work[1].uid = uuid::Uuid::new_v4().hyphenated().to_string();
    work[1].key = format!("task:{}", work[1].uid);
    super::super::normalize_task_intents(&mut work);

    run(&state, &mut work).unwrap();
    assert!(
        !work
            .iter()
            .any(|item| item.kind == WorkKind::PlanConfirmation)
    );
    let keep = work[1].uid.clone();
    let keep_cycle = work[1].task_intent_cycle_uid.clone().unwrap();
    let detach = work[0].uid.clone();
    let detach_cycle = work[0].task_intent_cycle_uid.clone().unwrap();
    super::resolve_competing_root(&mut work, &keep, &keep_cycle, &detach, &detach_cycle).unwrap();
    assert_eq!(work[1].feature_uid.as_deref(), Some(feature.as_str()));
    assert!(work[0].feature_uid.is_none());
}

#[test]
fn explicit_resolution_rejects_stale_cycle_identity_without_mutation() {
    let feature = feature_uid();
    let mut canonical = intent_root(&feature);
    canonical.status = WorkStatus::Todo;
    let canonical_uid = canonical.uid.clone();
    let mut competing = intent_root(&feature);
    competing.uid = uuid::Uuid::new_v4().hyphenated().to_string();
    competing.status = WorkStatus::Todo;
    let competing_uid = competing.uid.clone();
    let mut work = vec![canonical, competing];
    super::super::normalize_task_intents(&mut work);
    let before = work.clone();
    let competing_cycle = work[1].task_intent_cycle_uid.clone().unwrap();
    let error = super::resolve_competing_root(
        &mut work,
        &canonical_uid,
        "stale-cycle",
        &competing_uid,
        &competing_cycle,
    )
    .unwrap_err();
    assert!(error.to_string().contains("Canonical cycle identity"));
    assert_eq!(work[1].feature_uid, before[1].feature_uid);
}

#[test]
fn unready_plan_creates_one_needs_attention_card_and_is_idempotent() {
    let uid = feature_uid();
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&uid));
    let mut work = vec![intent_root(&uid)];

    let first = run(&state, &mut work).unwrap();
    assert!(first.changed);
    assert_eq!(work.len(), 2, "exactly one canonical card per feature");
    let card = work
        .iter()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .expect("card");
    assert_eq!(card.status, WorkStatus::NeedsAttention);
    assert!(card.detail.contains("not ready for approval"));
    assert_eq!(
        card.plan_confirmation.as_ref().unwrap().cause,
        Some(PlanNotReadyCause::AssessmentNeeded)
    );
    assert_eq!(first.evaluations_wanted.len(), 1);
    assert_eq!(first.announcements.len(), 1);

    // Second identical pass: strictly a no-op, no re-notification, no second
    // evaluation prompt.
    let snapshot_before = work.clone();
    let second = run(&state, &mut work).unwrap();
    assert!(!second.changed, "steady state must not churn the record");
    assert!(second.evaluations_wanted.is_empty());
    assert!(second.announcements.is_empty());
    assert_eq!(work, snapshot_before);
}

#[test]
fn malformed_document_blocks_without_evaluating() {
    let uid = feature_uid();
    let body = format!(
        "No heading, only a marker.\n\n<!-- koolade-change:v1 {{\"schemaVersion\":1,\"uid\":\"{uid}\",\"displayId\":\"CHG-BAD\",\"status\":\"draft\"}} -->\n"
    );
    let fx = fixture();
    let state = with_feature(&fx, "F1", &body);
    let mut work = vec![intent_root(&uid)];
    let report = run(&state, &mut work).unwrap();
    let card = work
        .iter()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .expect("card");
    assert_eq!(card.status, WorkStatus::NeedsAttention);
    assert_eq!(
        card.plan_confirmation.as_ref().unwrap().cause,
        Some(PlanNotReadyCause::MalformedDocument)
    );
    assert!(card.detail.contains("artifact identity"));
    assert!(
        report.evaluations_wanted.is_empty(),
        "malformed documents must not burn evaluation turns"
    );
}

#[test]
fn unresolved_criterion_reference_is_visible_on_the_blocked_card() {
    let uid = feature_uid();
    let body =
        draft_body(&uid).replace("restored after restart.", "restored after restart (AC-1).");
    let fx = fixture();
    let state = with_feature(&fx, "F1", &body);
    let mut work = vec![intent_root(&uid)];
    let report = run(&state, &mut work).unwrap();
    let card = work
        .iter()
        .find(|work| work.kind == WorkKind::PlanConfirmation)
        .unwrap();
    let payload = card.plan_confirmation.as_ref().unwrap();
    assert_eq!(card.status, WorkStatus::NeedsAttention);
    assert!(!payload.ready);
    assert!(
        payload
            .blockers
            .iter()
            .any(|reason| reason.contains("REQ-001")
                && reason.contains("unknown acceptance criterion AC-1."))
    );
    assert!(report.evaluations_wanted.is_empty());
}

#[test]
fn duplicate_canonical_cards_collapse_to_one() {
    let uid = feature_uid();
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&uid));
    let mut work = vec![intent_root(&uid)];
    run(&state, &mut work).unwrap();
    let keeper = work
        .iter()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .expect("card")
        .uid
        .clone();
    let stray_source = work
        .iter()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .expect("card")
        .clone();
    let mut stray = stray_source;
    stray.uid = uuid::Uuid::new_v4().hyphenated().to_string();
    stray.key = "plan-confirmation-stray".into();
    work.push(stray);
    assert_eq!(work.len(), 3);

    let report = run(&state, &mut work).unwrap();
    assert!(report.changed);
    assert_eq!(report.duplicates_removed, 1);
    let survivors: Vec<_> = work
        .iter()
        .filter(|item| item.kind == WorkKind::PlanConfirmation)
        .collect();
    assert_eq!(survivors.len(), 1);
    assert_eq!(survivors[0].uid, keeper, "best-evidenced card survives");
}

#[test]
fn excluded_key_is_left_alone() {
    let uid = feature_uid();
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&uid));
    let mut work = vec![intent_root(&uid)];
    run(&state, &mut work).unwrap();
    let key = work
        .iter()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .expect("card")
        .key
        .clone();
    let before = work.clone();

    let mut excluded = std::collections::BTreeSet::new();
    excluded.insert(key);
    let report = super::reconcile(&state, &mut work, &excluded).unwrap();
    assert!(!report.changed);
    assert_eq!(work, before);
}

#[test]
fn excluded_duplicate_defers_the_whole_pass() {
    let uid = feature_uid();
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&uid));
    let mut work = vec![intent_root(&uid)];
    run(&state, &mut work).unwrap();
    let stray_source = work
        .iter()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .expect("card")
        .clone();
    let mut stray = stray_source;
    stray.uid = uuid::Uuid::new_v4().hyphenated().to_string();
    stray.key = "plan-confirmation-stray-busy".into();
    work.push(stray);

    let mut excluded = std::collections::BTreeSet::new();
    excluded.insert("plan-confirmation-stray-busy".to_owned());
    let before = work.clone();
    let report = super::reconcile(&state, &mut work, &excluded).unwrap();
    assert!(
        !report.changed,
        "an excluded duplicate must not be collapsed"
    );
    assert_eq!(report.duplicates_removed, 0);
    assert_eq!(
        work, before,
        "no card is touched while any is owned by a writer"
    );
}

#[test]
fn two_features_get_independent_cards() {
    let uid_a = feature_uid();
    let uid_b = feature_uid();
    let fx = fixture();
    let mut state = with_feature(&fx, "FA", &draft_body(&uid_a));
    state
        .active_features
        .push(("FB".into(), draft_body(&uid_b)));
    let mut work = vec![intent_root(&uid_a), intent_root(&uid_b)];

    let report = run(&state, &mut work).unwrap();
    assert!(report.changed);
    let cards: Vec<_> = work
        .iter()
        .filter(|item| item.kind == WorkKind::PlanConfirmation)
        .collect();
    assert_eq!(cards.len(), 2);
    assert_ne!(cards[0].key, cards[1].key);
    let linked: Vec<String> = cards
        .iter()
        .filter_map(|card| card.feature_uid.clone())
        .collect();
    assert!(linked.contains(&uid_a));
    assert!(linked.contains(&uid_b));
}

#[test]
fn prompt_stamp_flip_on_quiet_pass_marks_changed() {
    // A store-resident card whose evaluation stamp was never persisted must
    // still get its stamp saved on the next pass, even when no other field
    // changed — otherwise every pass re-prompts an evaluation turn.
    let uid = feature_uid();
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&uid));
    let mut work = vec![intent_root(&uid)];
    run(&state, &mut work).unwrap();
    let card_index = work
        .iter()
        .position(|item| item.kind == WorkKind::PlanConfirmation)
        .unwrap();
    work[card_index]
        .plan_confirmation
        .as_mut()
        .unwrap()
        .evaluation_prompted_for = None;

    let report = run(&state, &mut work).unwrap();
    assert!(
        report.changed,
        "a stamp-only flip is a payload change and must be persisted"
    );
    assert_eq!(report.evaluations_wanted.len(), 1);

    // Steady state afterwards: stamp sticks, no re-prompt, no churn.
    let settled = work.clone();
    let second = run(&state, &mut work).unwrap();
    assert!(!second.changed);
    assert!(second.evaluations_wanted.is_empty());
    assert_eq!(work, settled);
}

#[test]
fn evaluation_stamp_cleared_once_and_excluded_cards_unstamped() {
    fn seeded_card(ready: bool, stamp: Option<&str>) -> Work {
        let mut card = Work::new(
            "plan-confirmation-seed".into(),
            "Seed".into(),
            "seed".into(),
            "Starting".into(),
        );
        card.kind = WorkKind::PlanConfirmation;
        card.feature_id = Some("F1".into());
        card.plan_confirmation = Some(PlanConfirmationV1 {
            schema_version: PLAN_CONFIRMATION_SCHEMA,
            feature_uid: "fid".into(),
            snapshot_content_hash: "a".repeat(64),
            snapshot_spec_revision: "rev-1".into(),
            pin_is_published: false,
            ready,
            cause: if ready {
                None
            } else {
                Some(PlanNotReadyCause::AssessmentNeeded)
            },
            blockers: if ready {
                vec![]
            } else {
                vec!["waiting".into()]
            },
            interview_refresh: None,
            readiness_refresh: None,
            evaluation_prompted_for: stamp.map(str::to_owned),
            announced_ready: None,
            evaluated_at_unix_ms: 1,
        });
        card
    }
    let empty = std::collections::BTreeSet::new();

    // Only work that can actually dispatch receives a durable prompt stamp.
    let mut pair = vec![seeded_card(false, None), seeded_card(false, None)];
    pair[1].key = "plan-confirmation-second".into();
    for index in 0..2 {
        let mut pass = super::PlanConfirmationReport::default();
        super::reduce::manage_evaluation_prompts(&mut pair, &mut pass, &empty);
        assert_eq!(pass.evaluations_wanted.len(), 1);
        assert_eq!(pass.evaluations_wanted[0].work_key, pair[index].key);
        assert_eq!(
            pair.iter()
                .filter(|card| card
                    .plan_confirmation
                    .as_ref()
                    .unwrap()
                    .evaluation_prompted_for
                    .is_some())
                .count(),
            index + 1
        );
    }

    // An unfinished unscoped interview gets exactly one feature-bound attempt.
    let mut legacy = seeded_card(false, Some("interview:rev-1"));
    legacy.plan_confirmation.as_mut().unwrap().cause = Some(PlanNotReadyCause::InterviewNeeded);
    for expected in [1, 0] {
        let mut pass = super::PlanConfirmationReport::default();
        super::reduce::manage_evaluation_prompts(
            std::slice::from_mut(&mut legacy),
            &mut pass,
            &empty,
        );
        assert_eq!(pass.evaluations_wanted.len(), expected);
    }

    // A completed assessment must not consume the separate scoped interview.
    let mut card = seeded_card(false, Some("rev-1"));
    for (cause, expected) in [
        (PlanNotReadyCause::OpenFeatureQuestions, None),
        (PlanNotReadyCause::InterviewNeeded, Some("F1")),
        (PlanNotReadyCause::InterviewNeeded, None),
    ] {
        card.plan_confirmation.as_mut().unwrap().cause = Some(cause);
        let mut pass = super::PlanConfirmationReport::default();
        super::reduce::manage_evaluation_prompts(
            std::slice::from_mut(&mut card),
            &mut pass,
            &empty,
        );
        assert_eq!(
            pass.evaluations_wanted.len(),
            usize::from(expected.is_some())
        );
        assert_eq!(
            pass.evaluations_wanted
                .first()
                .and_then(|request| request.interview_feature.as_deref()),
            expected
        );
    }

    // Ready card with a lingering stamp: clears once, then stays quiet.
    let mut work = vec![seeded_card(true, Some("rev-1"))];
    let mut report = super::PlanConfirmationReport::default();
    super::reduce::manage_evaluation_prompts(&mut work, &mut report, &empty);
    assert!(report.changed, "the clear must persist exactly once");
    assert!(
        work[0]
            .plan_confirmation
            .as_ref()
            .unwrap()
            .evaluation_prompted_for
            .is_none()
    );
    let mut calm = super::PlanConfirmationReport::default();
    super::reduce::manage_evaluation_prompts(&mut work, &mut calm, &empty);
    assert!(!calm.changed, "steady state must not churn");

    // Promotable card that is excluded (in-flight turn) is left untouched:
    // no stamp, no evaluation request, no spurious changed flag.
    let mut work = vec![seeded_card(false, None)];
    let mut excluded = std::collections::BTreeSet::new();
    excluded.insert(work[0].key.clone());
    let before = work[0].clone();
    let mut report = super::PlanConfirmationReport::default();
    super::reduce::manage_evaluation_prompts(&mut work, &mut report, &excluded);
    assert!(!report.changed);
    assert!(report.evaluations_wanted.is_empty());
    assert_eq!(work[0], before);
}

#[test]
fn in_progress_cards_are_protected_from_generic_lifecycle_demotion() {
    use crate::core::planning_work::reconcile_inactive;
    let uid = feature_uid();
    let fx = fixture();
    let state = with_feature(&fx, "F1", &draft_body(&uid));
    let mut work = vec![intent_root(&uid)];
    run(&state, &mut work).unwrap();
    let card = work
        .iter_mut()
        .find(|item| item.kind == WorkKind::PlanConfirmation)
        .expect("card");
    card.status = WorkStatus::InProgress; // e.g. review running
    let before = card.status;

    reconcile_inactive(&state, &mut work, Some("some-other-turn:"));

    assert_eq!(
        work.iter()
            .find(|item| item.kind == WorkKind::PlanConfirmation)
            .unwrap()
            .status,
        before,
        "generic inactive reconciliation must never demote canonical cards"
    );
}

#[test]
fn payload_serde_roundtrip_is_closed() {
    let base = PlanConfirmationV1 {
        schema_version: PLAN_CONFIRMATION_SCHEMA,
        feature_uid: feature_uid(),
        snapshot_content_hash: "b".repeat(64),
        snapshot_spec_revision: "c".repeat(64),
        pin_is_published: false,
        ready: true,
        cause: None,
        blockers: Vec::new(),
        interview_refresh: None,
        readiness_refresh: None,
        evaluation_prompted_for: None,
        announced_ready: None,
        evaluated_at_unix_ms: 1,
    };
    let parsed: PlanConfirmationV1 =
        serde_json::from_slice(&serde_json::to_vec(&base).unwrap()).unwrap();
    assert_eq!(parsed, base);
    assert!(parsed.validate().is_ok());
    // Closed schema: unknown fields must be rejected on deserialization.
    let encoded = serde_json::to_string(&base).unwrap();
    let mut tampered = String::from("{\"rogueField\":true,");
    tampered.push_str(&encoded[1..]);
    assert!(serde_json::from_str::<PlanConfirmationV1>(&tampered).is_err());
    // Semantic consistency: a "ready" payload cannot carry blockers.
    let broken = PlanConfirmationV1 {
        blockers: vec!["still open".into()],
        ..base.clone()
    };
    assert!(broken.validate().is_err());
    let blocked = PlanConfirmationV1 {
        ready: false,
        cause: Some(PlanNotReadyCause::AssessmentNeeded),
        blockers: vec!["unfinished".into()],
        ..base
    };
    assert!(blocked.validate().is_ok());
}
