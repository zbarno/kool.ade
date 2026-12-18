use super::*;
#[path = "adoption/failed_checklist.rs"]
mod failed_checklist;
#[path = "adoption/fixture.rs"]
mod fixture;
use crate::{
    artifacts::planning_store::{PlanningStore, StoreMode},
    core::{
        lifecycle::LifecycleStore,
        planning_work::{self, Work},
    },
};
use fixture::{
    assert_distinct, bind_prior_decision, decision_from_parts, exhausted_task_for_adoption, hash,
    proposal,
};
#[path = "adoption/preparation.rs"]
mod preparation;
pub(crate) use preparation::prepare_corrective_adoption;

#[test]
// Production boundary: atomic LifecycleStore adoption plus its durable dispatch
// claim. Reducer tests cannot prove the decision and lifecycle snapshot commit
// together or survive reload. Local file-backed PlanningStore only; low setup,
// no Docker, SSH, provider, or desktop dependencies.
fn operator_corrective_adoption_is_atomic_one_shot_and_claimable() {
    let workspace = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(
        uuid::Uuid::new_v4(),
        workspace.path(),
        StoreMode::ManagedLocal,
    );
    let intent_uid = id();
    let planning_item_uid = id();
    let raw_instructions = vec![
        "require-new-rust-tests Address the new synthetic blocker".into(),
        "Keep authorization gates intact".into(),
    ];
    let prepared = crate::core::lifecycle::test_support::prepare_corrective_adoption(
        &store,
        &"f".repeat(64),
        &"a".repeat(64),
        &planning_item_uid,
        &intent_uid,
        &raw_instructions,
    );
    let running = prepared.running_task;
    let task_uid = running.task_uid.clone();
    assert_eq!(
        prepared.prior_decision.decision_uid,
        running
            .corrective_plan
            .as_ref()
            .unwrap()
            .prior_grant
            .direction_decision_uid
    );
    let prior_direction = prepared.prior_direction;
    let claimed_lifecycle = LifecycleStore::new(&store);

    let reviewed = claimed_lifecycle
        .apply_task_event(
            &task_uid,
            running.revision,
            &id(),
            crate::core::lifecycle::TaskEvent::ImplementationFinished {
                code_sha256: "b".repeat(64),
            },
        )
        .unwrap();
    let mut terminal_review = receipt(
        crate::core::lifecycle::GateActor::IndependentReviewer,
        crate::core::lifecycle::GateDecision::ChangesRequested,
        &task_uid,
    );
    terminal_review.subject_sha256 = "b".repeat(64);
    let terminal_predecessor_time = running
        .review_history
        .iter()
        .map(|review| review.recorded_at_unix_ms)
        .chain(std::iter::once(
            running
                .consolidated_repair
                .as_ref()
                .unwrap()
                .direction_created_at_unix_ms,
        ))
        .max()
        .unwrap();
    terminal_review.recorded_at_unix_ms = terminal_predecessor_time + 1;
    terminal_review.reviewer_run_id = Some(id());
    terminal_review.reviewer_session_id = Some(id());
    terminal_review.evidence_refs.extend([
        "synthetic-test-evidence-1".into(),
        "synthetic-test-evidence-2".into(),
        "review-checklist-evidence:v1".into(),
        "checklist-test-bindings-v1".into(),
        format!("review-receipt-sha256:{}", "c".repeat(64)),
    ]);
    let bounded = claimed_lifecycle
        .apply_task_event(
            &task_uid,
            reviewed.revision,
            &id(),
            crate::core::lifecycle::TaskEvent::CodeReview {
                receipt: terminal_review.clone(),
                reviewed_head_sha: "2".repeat(40),
                review_subject_sha256: "d".repeat(64),
            },
        )
        .unwrap();
    assert_eq!(bounded.review_history.len(), 13);
    assert_eq!(bounded.review_history.last(), Some(&terminal_review));
    assert!(!bounded.can_offer_corrective_plan());
    assert!(!bounded.can_receive_consolidated_repair_approval());
    assert!(!bounded.can_begin_consolidated_repair());
    assert!(bounded.validate().is_ok());

    failed_checklist::assert_model(&bounded, &terminal_review, &prior_direction);
}
