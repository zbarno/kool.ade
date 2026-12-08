use super::*;

/// Production boundary: an unchanged assessment that stopped on missing
/// requirements can be explicitly re-run after its external blocker changes.
/// This verifies the saved planning card and retry claim together; a reducer
/// test alone cannot prove the card is safely re-armed. Local Git and private
/// store fixtures only, with no Docker, provider, or network dependency.
#[test]
fn requirements_outstanding_can_be_reassessed_without_approving_the_plan() {
    let repo = repo("retry-requirements");
    let uid = feature_uid();
    let mut project = seed(&repo, &uid, true);
    let questions = crate::core::planning::QuestionStore::new(&project.state.planning_store);
    let (mut checklist, record_revision) = questions
        .load_readiness(&uid)
        .unwrap()
        .expect("seeded readiness exists");
    checklist.ready = false;
    checklist.blocker_notes = vec!["The assigned source could not be inspected.".into()];
    checklist.revision += 1;
    questions
        .save_readiness(&checklist, record_revision)
        .expect("blocked readiness persists");

    let effects = sync(&mut project);
    assert_eq!(effects.evaluations_wanted.len(), 1);
    let card = the_card(&project);
    let key = card.key.clone();
    let snapshot_hash = card
        .plan_confirmation
        .as_ref()
        .unwrap()
        .snapshot_content_hash
        .clone();
    assert_eq!(
        card.plan_confirmation.as_ref().unwrap().cause,
        Some(crate::core::planning_work::PlanNotReadyCause::RequirementsOutstanding)
    );
    assert!(!card.plan_confirmation.as_ref().unwrap().ready);

    super::super::retry_readiness(&mut project, &key, &snapshot_hash).unwrap();
    let retry = sync(&mut project).evaluations_wanted;
    assert_eq!(retry.len(), 1);
    assert_eq!(retry[0].feature_uid, uid);
    assert!(retry[0].interview_feature.is_none());
    let card = the_card(&project);
    let payload = card.plan_confirmation.as_ref().unwrap();
    assert!(!payload.ready, "retry never marks the plan ready");
    assert_eq!(card.status, WorkStatus::NeedsAttention);
    assert_eq!(payload.snapshot_content_hash, snapshot_hash);
    assert_eq!(
        payload.cause,
        Some(crate::core::planning_work::PlanNotReadyCause::RequirementsOutstanding)
    );
    assert!(sync(&mut project).evaluations_wanted.is_empty());
    remove_planning_store_for(&repo.root);
}
