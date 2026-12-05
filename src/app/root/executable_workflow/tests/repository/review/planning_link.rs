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
