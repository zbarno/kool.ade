use super::*;
use crate::{
    artifacts::planning_store::{PlanningStore, StoreMode},
    core::executable_workflow::{
        ObservedEvent, SourceFile, StoredDefinition, Transition, WorkflowJournal, WorkflowSource,
    },
};

/// Exercises the persisted definition and execution identities used by Task Details.
/// In-memory graph comparison alone cannot detect a journal from the wrong version.
/// Only creates a synthetic planning store in a temporary directory.
#[test]
fn sparse_saved_versions_and_run_histories_keep_their_own_graphs() {
    let temp = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(Uuid::new_v4(), temp.path(), StoreMode::ManagedLocal);
    let a = DefinitionKey {
        task_intent: Uuid::new_v4(),
        phase: SourceFile::Planning,
        version: NonZeroU32::MIN,
    };
    let b = DefinitionKey {
        version: NonZeroU32::new(3).unwrap(),
        ..a
    };
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/executable-workflow/planning.py"
    ));
    let ir = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/executable-workflow/compiled.json"
    ));
    StoredDefinition::create(&store, a, source, ir).unwrap();
    // All spans move down a line. Only the renamed node changes behavior metadata.
    let revised = format!("# Revised description\n{source}")
        .replace("Discover project context", "Inspect context");
    let digest = WorkflowSource::new(a.phase, &revised).digest().to_owned();
    let mut candidate: serde_json::Value = serde_json::from_str(ir).unwrap();
    candidate["source_digest"] = digest.clone().into();
    for node in candidate["nodes"].as_array_mut().unwrap() {
        if node["node_id"] == "discover" {
            node["display_name"] = "Inspect context".into();
        }
        let span = &mut node["span"];
        span["source_digest"] = digest.clone().into();
        for endpoint in ["start", "end"] {
            let line = span[endpoint]["line"].as_u64().unwrap() + 1;
            span[endpoint]["line"] = line.into();
        }
    }
    StoredDefinition::create(&store, b, &revised, &candidate.to_string()).unwrap();
    let old = StoredDefinition::load(&store, a).unwrap();
    let new = StoredDefinition::load(&store, b).unwrap();
    assert_eq!(old.python_source(), source);
    assert_eq!(new.python_source(), revised);
    use sha2::{Digest, Sha256};
    for definition in [&old, &new] {
        let encoded = serde_json::to_vec(&definition.graph.canonical_ir().unwrap()).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(encoded)),
            definition.graph.digest()
        );
    }
    let diff = diff::compare(&old, &new);
    assert_eq!(diff.changed, ["Inspect context (discover)"]);
    assert_eq!(diff.moved.len(), 3);
    assert!(diff.new_approvals.is_empty());
    assert!(diff.affected_prior_nodes.is_empty());
    assert!(diff.added.is_empty() && diff.removed.is_empty());
    let c = DefinitionKey {
        version: NonZeroU32::new(4).unwrap(),
        ..a
    };
    StoredDefinition::create(
        &store,
        c,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-planning.py"
        )),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-planning.json"
        )),
    )
    .unwrap();
    let feature = StoredDefinition::load(&store, c).unwrap();
    let replaced = diff::compare(&new, &feature);
    assert!(!replaced.new_approvals.is_empty());
    assert!(
        replaced
            .removed
            .iter()
            .any(|item| item == "Connection · discover → approve")
    );
    assert!(
        replaced
            .added
            .iter()
            .any(|item| item.starts_with("Connection · "))
    );
    for (key, definition) in [(a, old), (b, new)] {
        let run = Uuid::new_v4();
        WorkflowJournal::open(&store, key, run)
            .unwrap()
            .append(ObservedEvent {
                execution: run,
                graph_digest: definition.graph.digest().into(),
                observed_at: chrono::Utc::now(),
                sequence: 1,
                schema_version: 1,
                transition: Transition::Activated,
            })
            .unwrap();
        assert_eq!(executions(&store, key).unwrap(), [run]);
        let other = if key == a { b } else { a };
        assert!(
            WorkflowJournal::open(&store, other, run)
                .unwrap()
                .read()
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(
        versions(&store, a).unwrap(),
        [a.version, b.version, c.version]
    );
    assert!(executions(&store, c).unwrap().is_empty());
    assert!(
        versions(
            &store,
            DefinitionKey {
                phase: SourceFile::Implementation,
                ..a
            }
        )
        .unwrap()
        .is_empty()
    );
}
