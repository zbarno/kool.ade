mod control;
mod phase_runs;
use super::{PlannedGraph, SourceFile, WorkflowSource};
use serde_json::{Value, json};

const SOURCE: &str = include_str!("../../../tests/fixtures/executable-workflow/planning.py");
const COMPILED: &[u8] = include_bytes!("../../../tests/fixtures/executable-workflow/compiled.json");

fn parse(value: &Value) -> Result<PlannedGraph, String> {
    PlannedGraph::from_compiler(
        &serde_json::to_vec(value).unwrap(),
        &WorkflowSource::new(SourceFile::Planning, SOURCE),
    )
}

#[test]
fn compiler_fixture_maps_to_exact_source_and_order_independent_identity() {
    let source = WorkflowSource::new(SourceFile::Planning, SOURCE);
    let graph = PlannedGraph::from_compiler(COMPILED, &source).unwrap();
    assert_eq!(graph.nodes().len(), 3);
    assert_eq!(graph.edges().len(), 2);
    let approval = graph
        .nodes()
        .iter()
        .find(|node| node.node_id == "approve")
        .unwrap();
    let excerpt = source.excerpt(&approval.span).unwrap();
    assert!(excerpt.starts_with("w.approval("));
    assert!(excerpt.ends_with("depends_on=[discovery],\n)"));
    let mut value: Value = serde_json::from_slice(COMPILED).unwrap();
    value["nodes"].as_array_mut().unwrap().reverse();
    value["edges"].as_array_mut().unwrap().reverse();
    assert_eq!(graph.digest(), parse(&value).unwrap().digest());
}

#[test]
fn edited_source_or_unrepresentable_dependency_graph_fails_closed() {
    let wrong_source = WorkflowSource::new(SourceFile::Planning, &SOURCE[1..]);
    assert!(PlannedGraph::from_compiler(COMPILED, &wrong_source).is_err());
    let original: Value = serde_json::from_slice(COMPILED).unwrap();
    let mut cycle = original.clone();
    cycle["edges"].as_array_mut().unwrap().push(json!({
        "from": "approve", "to": "discover", "edge_id": "approve.discover", "edge_type": "dependency"
    }));
    assert!(parse(&cycle).err().unwrap().contains("cycle"));
    let mut dangling = original;
    dangling["edges"][0]["from"] = json!("missing");
    dangling["edges"][0]["edge_id"] = json!("missing.approve");
    assert!(parse(&dangling).is_err());
}

#[test]
fn immutable_definition_survives_reopen_and_conflicting_retries() {
    use super::{DefinitionKey, StoredDefinition};
    use crate::artifacts::planning_store::{PlanningStore, StoreMode};
    use uuid::Uuid;
    let temp = tempfile::tempdir().unwrap();
    let project = Uuid::new_v4();
    let store = || PlanningStore::new(project, temp.path(), StoreMode::ManagedLocal);
    let key = DefinitionKey {
        task_intent: Uuid::new_v4(),
        phase: SourceFile::Planning,
        version: 1.try_into().unwrap(),
    };
    let legacy_revision = store().revision().unwrap();
    let compiled = std::str::from_utf8(COMPILED).unwrap();
    StoredDefinition::create(&store(), key, SOURCE, compiled).unwrap();
    StoredDefinition::create(&store(), key, SOURCE, compiled).unwrap();
    assert_eq!(store().revision().unwrap(), legacy_revision);
    let conflict = compiled.replace("Discover project context", "Different label");
    assert!(StoredDefinition::create(&store(), key, SOURCE, &conflict).is_err());
    let saved = StoredDefinition::load(&store(), key).unwrap();
    assert!(saved.origin.is_none());
    let authored_key = DefinitionKey {
        version: 2.try_into().unwrap(),
        ..key
    };
    let origin = super::GenerationOrigin {
        execution: Uuid::new_v4(),
        attempt: 1.try_into().unwrap(),
        invocation_sha256: "a".repeat(64),
        validator_version: 1,
        reason: "Repository baseline changed".into(),
    };
    let save = |origin| {
        StoredDefinition::create_authored(&store(), authored_key, SOURCE, compiled, origin)
    };
    save(origin.clone()).unwrap();
    save(origin.clone()).unwrap();
    let different = super::GenerationOrigin {
        execution: Uuid::new_v4(),
        ..origin.clone()
    };
    assert!(save(different).is_err());
    assert_eq!(
        StoredDefinition::load(&store(), authored_key)
            .unwrap()
            .origin,
        Some(origin)
    );
    assert_eq!(saved.graph.nodes().len(), 3);
    assert!(
        saved
            .graph
            .nodes()
            .iter()
            .all(|node| saved.source().excerpt(&node.span).is_some())
    );
}

#[test]
fn approval_wait_survives_reopen_and_each_replay_prefix_has_only_observed_edges() {
    use super::{
        DefinitionKey, ExecutionView, NodeStatus, ObservedEvent, StoredDefinition, Transition,
        WorkflowJournal,
    };
    use crate::artifacts::planning_store::{PlanningStore, StoreMode};
    use uuid::Uuid;
    let temp = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(Uuid::new_v4(), temp.path(), StoreMode::ManagedLocal);
    let key = DefinitionKey {
        task_intent: Uuid::new_v4(),
        phase: SourceFile::Planning,
        version: std::num::NonZeroU32::MIN,
    };
    StoredDefinition::create(&store, key, SOURCE, std::str::from_utf8(COMPILED).unwrap()).unwrap();
    let definition = StoredDefinition::load(&store, key).unwrap();
    let execution = Uuid::new_v4();
    let journal = || WorkflowJournal::open(&store, key, execution).unwrap();
    let record = |sequence, transition| ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: definition.graph.digest().to_owned(),
        sequence,
        observed_at: chrono::Utc::now(),
        transition,
    };
    let subject = "1".repeat(64);
    let transitions = [
        Transition::Activated,
        Transition::Started {
            node: "discover".into(),
        },
        Transition::Succeeded {
            node: "discover".into(),
        },
        Transition::Traversed {
            edge: "discover.approve".into(),
        },
        Transition::Started {
            node: "approve".into(),
        },
        Transition::ApprovalRequested {
            node: "approve".into(),
            subject: subject.clone(),
        },
    ];
    for (index, transition) in transitions.into_iter().enumerate() {
        journal()
            .append(record(index as u64 + 1, transition))
            .unwrap();
    }
    let prefix = journal().read().unwrap();
    let waiting = ExecutionView::replay(&definition.graph, execution, &prefix).unwrap();
    assert_eq!(waiting.nodes["approve"], NodeStatus::Waiting);
    assert!(waiting.traversed.contains("discover.approve"));
    assert!(!waiting.traversed.contains("approve.complete"));
    assert!(
        journal()
            .append(record(
                7,
                Transition::Succeeded {
                    node: "approve".into()
                }
            ))
            .is_err()
    );
    assert!(
        journal()
            .append(record(
                7,
                Transition::ApprovalRecorded {
                    node: "approve".into(),
                    subject: "2".repeat(64),
                    receipt: Uuid::new_v4()
                }
            ))
            .is_err()
    );
    let rest = [
        Transition::ApprovalRecorded {
            node: "approve".into(),
            subject,
            receipt: Uuid::new_v4(),
        },
        Transition::Traversed {
            edge: "approve.complete".into(),
        },
        Transition::Started {
            node: "complete".into(),
        },
        Transition::Succeeded {
            node: "complete".into(),
        },
        Transition::Completed,
    ];
    for (index, transition) in rest.into_iter().enumerate() {
        journal()
            .append(record(index as u64 + 7, transition))
            .unwrap();
    }
    let history = journal().read().unwrap();
    assert!(
        ExecutionView::replay(&definition.graph, execution, &history)
            .unwrap()
            .completed
    );
    assert_eq!(
        ExecutionView::replay(&definition.graph, execution, &history[..6]).unwrap(),
        waiting
    );
}

#[test]
fn discovery_policy_binds_the_approval_to_its_exact_producer_and_denies_other_effects() {
    use super::discovery::DiscoveryPlan;
    let original: Value = serde_json::from_slice(COMPILED).unwrap();
    let graph = parse(&original).unwrap();
    assert_eq!(DiscoveryPlan::validate(&graph).unwrap().approve, "approve");
    for (pointer, replacement) in [
        (
            "/nodes/0/arguments/capability",
            "github.publish_pr_if_authorized",
        ),
        ("/nodes/1/arguments/subject/node", "complete"),
        ("/nodes/1/arguments/subject/output", "receipt_ref"),
        ("/nodes/1/arguments/kind", "implementation_plan"),
        ("/template", "feature-implementation-v1"),
    ] {
        let mut bad = original.clone();
        *bad.pointer_mut(pointer).unwrap() = json!(replacement);
        let graph = parse(&bad).unwrap();
        assert!(DiscoveryPlan::validate(&graph).is_err(), "{pointer}");
    }
}

#[test]
fn discovery_driver_reopens_at_review_and_requires_the_displayed_subject() {
    use super::{
        DefinitionKey, StoredDefinition,
        discovery::{self, DiscoveryProgress},
    };
    use crate::artifacts::planning_store::{PlanningStore, StoreMode};
    use uuid::Uuid;
    let temp = tempfile::tempdir().unwrap();
    let project = Uuid::new_v4();
    let reopen = || PlanningStore::new(project, temp.path(), StoreMode::ManagedLocal);
    let key = DefinitionKey {
        task_intent: Uuid::new_v4(),
        phase: SourceFile::Planning,
        version: std::num::NonZeroU32::MIN,
    };
    StoredDefinition::create(
        &reopen(),
        key,
        SOURCE,
        std::str::from_utf8(COMPILED).unwrap(),
    )
    .unwrap();
    let execution = Uuid::new_v4();
    let advance = || discovery::advance(&reopen(), key, execution).unwrap();
    for _ in 0..6 {
        assert_eq!(advance(), DiscoveryProgress::Advanced);
    }
    let DiscoveryProgress::AwaitingReview { subject } = advance() else {
        panic!("missing review gate")
    };
    assert!(discovery::approve(&reopen(), key, execution, &"f".repeat(64)).is_err());
    assert_eq!(
        advance(),
        DiscoveryProgress::AwaitingReview {
            subject: subject.clone()
        }
    );
    discovery::approve(&reopen(), key, execution, &subject).unwrap();
    assert!(discovery::approve(&reopen(), key, execution, &subject).is_err());
    for _ in 0..4 {
        assert_eq!(advance(), DiscoveryProgress::Advanced);
    }
    assert_eq!(advance(), DiscoveryProgress::Completed);
    assert_eq!(advance(), DiscoveryProgress::Completed);
}

#[test]
fn typed_prerequisites_replay_only_after_their_observed_inputs() {
    use super::{ExecutionView, ObservedEvent, Transition};
    let mut candidate: Value = serde_json::from_slice(COMPILED).unwrap();
    let parse_legacy = {
        let mut legacy = candidate.clone();
        legacy["edges"][1]["edge_type"] = json!("dependency");
        parse(&legacy).unwrap()
    };
    assert_ne!(parse_legacy.digest(), parse(&candidate).unwrap().digest());
    candidate["edges"][0]["edge_type"] = json!("approval");
    assert!(parse(&candidate).is_err());
    candidate["edges"][0]["edge_type"] = json!("join");
    assert!(parse(&candidate).is_err());
    candidate["edges"][0]["edge_type"] = json!("dependency");
    candidate["edges"].as_array_mut().unwrap().push(json!({
        "edge_id":"discover.complete", "from":"discover", "to":"complete", "edge_type":"join"
    }));
    let graph = parse(&candidate).unwrap();
    let execution = uuid::Uuid::new_v4();
    let events = |steps: Vec<Transition>| {
        steps
            .into_iter()
            .enumerate()
            .map(|(i, transition)| ObservedEvent {
                schema_version: 1,
                execution,
                graph_digest: graph.digest().into(),
                sequence: i as u64 + 1,
                observed_at: chrono::Utc::now(),
                transition,
            })
            .collect::<Vec<_>>()
    };
    let mut steps = vec![
        Transition::Activated,
        Transition::Started {
            node: "discover".into(),
        },
        Transition::Succeeded {
            node: "discover".into(),
        },
        Transition::Traversed {
            edge: "discover.complete".into(),
        },
    ];
    for premature in [
        Transition::Started {
            node: "complete".into(),
        },
        Transition::Traversed {
            edge: "approve.complete".into(),
        },
    ] {
        let mut prefix = steps.clone();
        prefix.push(premature);
        assert!(ExecutionView::replay(&graph, execution, &events(prefix)).is_err());
    }
    let subject = "1".repeat(64);
    steps.extend([
        Transition::Traversed {
            edge: "discover.approve".into(),
        },
        Transition::Started {
            node: "approve".into(),
        },
        Transition::ApprovalRequested {
            node: "approve".into(),
            subject: subject.clone(),
        },
        Transition::ApprovalRecorded {
            node: "approve".into(),
            subject,
            receipt: uuid::Uuid::new_v4(),
        },
        Transition::Traversed {
            edge: "approve.complete".into(),
        },
        Transition::Started {
            node: "complete".into(),
        },
        Transition::Succeeded {
            node: "complete".into(),
        },
        Transition::Completed,
    ]);
    assert!(
        ExecutionView::replay(&graph, execution, &events(steps))
            .unwrap()
            .completed
    );
}
