use super::*;
use crate::artifacts::planning_store::StoreMode;
use std::num::NonZeroU32;

/// A crash can leave either the first replacement event or its full paused
/// prefix on disk. Reopening each real journal verifies recovery is idempotent.
/// Uses one temporary synthetic store without providers or external services.
#[test]
fn replacement_journal_recovers_from_a_partial_seed_without_permitting_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(Uuid::new_v4(), dir.path(), StoreMode::ManagedLocal);
    let key = DefinitionKey {
        task_intent: Uuid::new_v4(),
        phase: SourceFile::Implementation,
        version: NonZeroU32::new(2).unwrap(),
    };
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/executable-workflow/feature-implementation.py"
    ));
    let ir = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/executable-workflow/feature-implementation.json"
    ));
    StoredDefinition::create(&store, key, source, ir).unwrap();
    let definition = StoredDefinition::load_for_execution(&store, key).unwrap();
    let digest = definition.graph.digest();
    let execution = Uuid::new_v4();
    let open = || WorkflowJournal::open(&store, key, execution).unwrap();
    open()
        .append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: digest.into(),
            sequence: 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::Activated,
        })
        .unwrap();
    for _ in 0..2 {
        prepare_paused_journal(&open(), execution, digest).unwrap();
        let events = open().read().unwrap();
        assert_eq!(events.len(), 2);
        let view = crate::core::executable_workflow::ExecutionView::replay(
            &definition.graph,
            execution,
            &events,
        )
        .unwrap();
        assert!(!view.control.allows_dispatch());
    }
    open()
        .append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: digest.into(),
            sequence: 3,
            observed_at: chrono::Utc::now(),
            transition: Transition::Resumed,
        })
        .unwrap();
    assert!(prepare_paused_journal(&open(), execution, digest).is_err());
    assert_eq!(open().read().unwrap().len(), 3);
}
