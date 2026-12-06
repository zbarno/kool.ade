use super::*;

/// Use the real receipt chain above to exercise separate execution identities.
/// Persist only synthetic fixture changes and restore the original task projection.
pub(super) fn check(
    store: &crate::artifacts::planning_store::PlanningStore,
    key: DefinitionKey,
    original_execution: Uuid,
    expected: &feature::ImplementationInput,
) {
    use crate::core::{
        executable_workflow::PlanningRun,
        planning_work::{load_one, record_changes},
    };
    let original = load_one(store, key.task_intent).unwrap();
    let save = |binding| {
        let mut work = load_one(store, key.task_intent).unwrap();
        work.planning_workflow = binding;
        let (changes, checks) = record_changes(store, &[work]).unwrap();
        store
            .transaction_with_record_revisions(&changes, &checks)
            .unwrap();
    };
    let mut work = original.clone();
    let run = PlanningRun {
        version: key.version,
        execution: original_execution,
    };
    assert_eq!(
        work.planning_workflow
            .as_ref()
            .unwrap()
            .approved_planning_run,
        Some(run)
    );
    let replacement = Uuid::new_v4();
    work.planning_workflow.as_mut().unwrap().execution = replacement;
    save(work.planning_workflow.clone());
    assert!(feature::implementation_input(store, key, original_execution).is_err());
    assert!(
        feature::implementation_input(store, key, replacement)
            .is_ok_and(|input| &input == expected)
    );
    let revised = DefinitionKey {
        version: 2.try_into().unwrap(),
        ..key
    };
    assert!(feature::implementation_input(store, revised, replacement).is_err());
    work.planning_workflow
        .as_mut()
        .unwrap()
        .approved_planning_run = Some(PlanningRun {
        version: revised.version,
        ..run
    });
    save(work.planning_workflow.clone());
    assert!(feature::implementation_input(store, key, replacement).is_err());
    // Old roots have no explicit planning link and used one execution for both phases.
    let binding = work.planning_workflow.as_mut().unwrap();
    binding.execution = original_execution;
    binding.approved_planning_run = None;
    save(work.planning_workflow);
    assert!(
        feature::implementation_input(store, key, original_execution)
            .is_ok_and(|input| &input == expected)
    );
    save(original.planning_workflow);
}

/// A settled v1 workflow can start and discard a replacement using its original
/// native approval receipt. The existing rootless fixture supplies real saved
/// definitions, a paused journal, and the board action without new dependencies.
pub(super) fn check_legacy_replacement(
    app: &mut KooladeApp,
    key: DefinitionKey,
    execution: Uuid,
    expected: &feature::ImplementationInput,
) {
    use crate::core::planning_work::{load_one, record_changes};
    use crate::ui::Surface;

    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let store = project.state.planning_store.clone();
    let mut work = load_one(&store, key.task_intent).unwrap();
    let binding = work.planning_workflow.as_mut().unwrap();
    let approved = binding.approved_planning_run.take().unwrap();
    assert_eq!(binding.approved_plan_run(), approved);
    let (changes, checks) = record_changes(&store, &[work]).unwrap();
    store
        .transaction_with_record_revisions(&changes, &checks)
        .unwrap();
    let before = app.workflow_history(key, execution).unwrap();
    let sequence = before.last().unwrap().sequence;
    assert!(
        app.request_workflow_replan(key, execution, "Add a regression check.")
            .is_err()
    );
    app.set_workflow_paused(key, execution, sequence, true)
        .unwrap();
    let paused = app.workflow_history(key, execution).unwrap();
    app.request_workflow_replan(key, execution, "Add a regression check.")
        .unwrap();
    let pending = load_one(&store, key.task_intent)
        .unwrap()
        .planning_workflow
        .unwrap();
    assert_eq!(pending.approved_planning_run, Some(approved));
    let replacement = pending.pending_planning_run.unwrap();
    assert!(replacement.version > approved.version);
    assert_ne!(replacement.execution, approved.execution);
    app.discard_workflow_replan(key, execution).unwrap();
    assert!(
        feature::implementation_input(&store, key, execution).is_ok_and(|input| &input == expected)
    );
    assert_eq!(
        serde_json::to_vec(&app.workflow_history(key, execution).unwrap()).unwrap(),
        serde_json::to_vec(&paused).unwrap()
    );
    app.set_workflow_paused(key, execution, paused.last().unwrap().sequence, false)
        .unwrap();
}
