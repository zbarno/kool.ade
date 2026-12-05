use super::*;

/// The private store must retain the blocked interview across a reload and
/// bind its dispatch to the original route. A pure reducer test cannot cover
/// save/reload or provider selection. Uses one temporary local Git repository.
#[test]
fn deferred_interview_survives_reload_and_requires_the_original_route() {
    use crate::app::root::plan_confirmation_sync::prepare_interview;
    let repo = repo("deferred-interview");
    let uid = feature_uid();
    let draft = spec_body(&uid).replace(r#""status":"ready""#, r#""status":"draft""#);
    let mut project = seed_body(&repo, &uid, true, draft);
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
    for model in ["other-model", "fixture-model"] {
        assert!(
            !prepare_interview(
                &mut project,
                &key,
                Some(route.clone()),
                Some("verifying".into())
            )
            .unwrap()
        );
        project.planning_work =
            crate::core::planning_work::load(&project.state.planning_store).unwrap();
        assert_eq!(
            the_card(&project)
                .plan_confirmation
                .as_ref()
                .unwrap()
                .interview_refresh
                .as_ref(),
            Some(&route)
        );
        assert!(sync(&mut project).evaluations_wanted.is_empty());
        let result = prepare_interview(
            &mut project,
            &key,
            Some(crate::harness::CapabilityRefreshBindingV1 {
                selected_model: model.to_owned(),
                observed_at_unix_ms: 100,
                ..route.clone()
            }),
            None,
        );
        if model == route.selected_model {
            assert_eq!(result, Ok(true));
        } else {
            assert!(result.unwrap_err().contains("changed"));
        }
        project.planning_work =
            crate::core::planning_work::load(&project.state.planning_store).unwrap();
        assert!(
            the_card(&project)
                .plan_confirmation
                .as_ref()
                .unwrap()
                .interview_refresh
                .is_none()
        );
    }
    let hash = the_card(&project)
        .plan_confirmation
        .as_ref()
        .unwrap()
        .snapshot_content_hash
        .clone();
    assert!(super::super::retry_interview(&mut project, &key, "obsolete").is_err());
    assert!(sync(&mut project).evaluations_wanted.is_empty());
    super::super::retry_interview(&mut project, &key, &hash).unwrap();
    assert_eq!(sync(&mut project).evaluations_wanted.len(), 1);
    assert!(sync(&mut project).evaluations_wanted.is_empty());
    remove_planning_store_for(&repo.root);
}
