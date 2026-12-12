use super::*;

#[test]
// Production boundary: matching failed probe observations and route state
// cross the private planning-store write/reload boundary. Reducer tests cannot
// prove write rollback or watermark durability. Dependencies: local temporary
// repository only; no service. Setup cost: low.
fn failed_matching_readiness_probe_advances_its_durable_observation_once() {
    use crate::app::root::plan_confirmation_sync::prepare_readiness;
    let repo = repo("failed-readiness-probe-watermark");
    let uid = feature_uid();
    let mut project = seed(&repo, &uid, false);
    let key = sync(&mut project)
        .evaluations_wanted
        .pop()
        .unwrap()
        .work_key;
    let route = crate::harness::CapabilityRefreshBindingV1 {
        provider_id: "codex".into(),
        role: crate::execution::contract::HarnessRole::PlanningAnalyst,
        work_category: "planning".into(),
        selected_model: "fixture-model".into(),
        requested_model: None,
        observed_at_unix_ms: 42,
    };
    prepare_readiness(
        &mut project,
        &key,
        Some(route.clone()),
        Some("verifying".into()),
    )
    .unwrap();
    let snapshot_hash = the_card(&project)
        .plan_confirmation
        .as_ref()
        .unwrap()
        .snapshot_content_hash
        .clone();
    assert!(super::super::retry_readiness(&mut project, &key, &snapshot_hash).is_err());
    assert_eq!(
        the_card(&project)
            .plan_confirmation
            .as_ref()
            .unwrap()
            .readiness_refresh
            .as_ref(),
        Some(&route),
        "explicit retry leaves an unrelated in-progress verification untouched"
    );
    let failed_observation = crate::harness::CapabilityRefreshBindingV1 {
        observed_at_unix_ms: 100,
        ..route.clone()
    };
    assert!(
        prepare_readiness(
            &mut project,
            &key,
            Some(failed_observation.clone()),
            Some("verification failed".into())
        )
        .unwrap_err()
        .contains("verification failed")
    );
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    assert_eq!(
        the_card(&project)
            .plan_confirmation
            .as_ref()
            .unwrap()
            .readiness_refresh
            .as_ref(),
        Some(&failed_observation),
        "the failed observation watermark survives reload"
    );
    assert!(
        prepare_readiness(
            &mut project,
            &key,
            Some(failed_observation.clone()),
            Some("verification failed".into())
        )
        .unwrap_err()
        .contains("verification failed")
    );
    assert_eq!(
        the_card(&project)
            .plan_confirmation
            .as_ref()
            .unwrap()
            .readiness_refresh
            .as_ref(),
        Some(&failed_observation),
        "the same probe does not advance or rewrite the watermark"
    );
    let durable_root = project.state.planning_store.root.clone();
    project.state.planning_store.root = std::path::PathBuf::from("/proc/self");
    let unwritten_observation = crate::harness::CapabilityRefreshBindingV1 {
        observed_at_unix_ms: 200,
        ..route
    };
    assert!(
        prepare_readiness(
            &mut project,
            &key,
            Some(unwritten_observation),
            Some("verification failed".into())
        )
        .unwrap_err()
        .contains("could not be recorded")
    );
    assert_eq!(
        the_card(&project)
            .plan_confirmation
            .as_ref()
            .unwrap()
            .readiness_refresh
            .as_ref(),
        Some(&failed_observation),
        "a failed write leaves the previous in-memory watermark intact"
    );
    project.state.planning_store.root = durable_root;
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    assert_eq!(
        the_card(&project)
            .plan_confirmation
            .as_ref()
            .unwrap()
            .readiness_refresh
            .as_ref(),
        Some(&failed_observation),
        "a failed write leaves the previous durable watermark intact"
    );
    remove_planning_store_for(&repo.root);
}
#[test]
// Production boundary: terminal Planner failure keeps the route recoverable,
// while manual retry clears its exact durable route and process guard. Pure helper tests
// cannot prove persistence, prompt re-arming, or route replacement. Dependencies:
// local temporary repository only; no service. Setup cost: low.
fn failed_readiness_result_keeps_recovery_and_explicit_retry_clears_only_its_guard() {
    use crate::app::root::plan_confirmation_sync::{prepare_readiness, settle_readiness_result};
    let repo = repo("failed-readiness-result-recovery");
    let uid = feature_uid();
    let mut project = seed(&repo, &uid, false);
    let key = sync(&mut project)
        .evaluations_wanted
        .pop()
        .unwrap()
        .work_key;
    let route = crate::harness::CapabilityRefreshBindingV1 {
        provider_id: "codex".into(),
        role: crate::execution::contract::HarnessRole::PlanningAnalyst,
        work_category: "planning".into(),
        selected_model: "fixture-model".into(),
        requested_model: None,
        observed_at_unix_ms: 42,
    };
    prepare_readiness(
        &mut project,
        &key,
        Some(route.clone()),
        Some("verifying".into()),
    )
    .unwrap();
    let payload = the_card(&project).plan_confirmation.as_ref().unwrap();
    let retry_key = (
        key.clone(),
        payload.feature_uid.clone(),
        payload.snapshot_spec_revision.clone(),
    );
    project.activity.readiness_planner_work = Some(retry_key.clone());
    settle_readiness_result(&mut project, Some(retry_key.clone()), false);
    assert!(
        project
            .activity
            .failed_readiness_retries
            .contains(&retry_key)
    );
    assert_eq!(project.activity.readiness_planner_work, None);

    let unrelated = (
        key.clone(),
        retry_key.1.clone(),
        "different-spec".to_owned(),
    );
    project
        .activity
        .failed_readiness_retries
        .insert(unrelated.clone());
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    assert_eq!(
        the_card(&project)
            .plan_confirmation
            .as_ref()
            .unwrap()
            .readiness_refresh
            .as_ref(),
        Some(&route),
        "a terminal Planner failure leaves the restart recovery route durable"
    );
    let snapshot_hash = the_card(&project)
        .plan_confirmation
        .as_ref()
        .unwrap()
        .snapshot_content_hash
        .clone();
    super::super::retry_readiness(&mut project, &key, &snapshot_hash)
        .expect("explicit retry remains available while deferred recovery is saved");
    assert!(
        !project
            .activity
            .failed_readiness_retries
            .contains(&retry_key)
    );
    assert!(
        project
            .activity
            .failed_readiness_retries
            .contains(&unrelated)
    );
    let payload = the_card(&project).plan_confirmation.as_ref().unwrap();
    assert_eq!(payload.readiness_refresh, None);
    assert_eq!(payload.evaluation_prompted_for, None);
    assert_eq!(
        sync(&mut project).evaluations_wanted.len(),
        1,
        "manual retry clears the stale route and re-arms fresh dispatch"
    );
    remove_planning_store_for(&repo.root);
}
