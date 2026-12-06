use super::*;
use crate::core::{
    executable_workflow::{
        ObservedEvent, PlannedGraph, PlanningBinding, Transition, WorkflowJournal, WorkflowSource,
    },
    planning_work::Work,
};
use serde_json::json;

/// Reopen a persisted workflow from a different capability/schema version through
/// the native scheduler. Checking the parser alone cannot prove that scheduling
/// parks the task before selecting a provider or preserves its earlier journal.
/// Uses synthetic planning records and temporary app state. No Docker or provider.
#[test]
fn recovery_parks_incompatible_workflows_and_preserves_decodable_history() {
    for (newer_ir, paused) in [(false, false), (true, false), (false, true)] {
        let mut app = board_tests::fixture();
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        let mut work = Work::new(
            "upgrade".into(),
            "Discovery".into(),
            "Inspect".into(),
            String::new(),
        );
        let key = DefinitionKey {
            task_intent: Uuid::parse_str(&work.uid).unwrap(),
            phase: SourceFile::Planning,
            version: std::num::NonZeroU32::MIN,
        };
        let store = project.state.planning_store.clone();
        let capability = if newer_ir {
            "fixture.discover"
        } else {
            "fixture.previous"
        };
        let source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/planning.py"
        ))
        .replace("fixture.discover", capability);
        let original = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/compiled.json"
        ));
        let bound = WorkflowSource::new(key.phase, &source);
        let mut candidate: serde_json::Value = serde_json::from_str(original).unwrap();
        candidate["source_digest"] = bound.digest().into();
        for node in candidate["nodes"].as_array_mut().unwrap() {
            node["span"]["source_digest"] = bound.digest().into();
            if node["node_id"] == "discover" {
                node["arguments"]["capability"] = capability.into();
            }
        }
        let graph =
            PlannedGraph::from_compiler(&serde_json::to_vec(&candidate).unwrap(), &bound).unwrap();
        if newer_ir {
            candidate["schema_version"] = 2.into();
        }
        for (field, id) in [("nodes", "node_id"), ("edges", "edge_id")] {
            candidate[field]
                .as_array_mut()
                .unwrap()
                .sort_by(|a, b| a[id].as_str().cmp(&b[id].as_str()));
        }
        candidate.sort_all_objects();
        use sha2::{Digest, Sha256};
        let stored_digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&candidate).unwrap())
        );
        let record = serde_json::to_vec(&json!({
            "schema_version":1,"project":store.project_id,"key":key,"graph_digest":stored_digest,"source":source,"graph":candidate,
        })).unwrap();
        let path = format!("{}/definition.json", key.directory());
        store.atomic_create(&path, &record).unwrap();
        let execution = Uuid::new_v4();
        if !newer_ir {
            WorkflowJournal::open(&store, key, execution)
                .unwrap()
                .append(ObservedEvent {
                    schema_version: 1,
                    execution,
                    graph_digest: graph.digest().into(),
                    sequence: 1,
                    observed_at: chrono::Utc::now(),
                    transition: Transition::Activated,
                })
                .unwrap();
        }
        work.planning_workflow = Some(PlanningBinding {
            approved_planning_run: None,
            pending_planning_run: None,
            prior_feature_uids: Default::default(),
            implementation_migration: None,
            pending_implementation_migration: None,
            execution,
            stage: PlanningStage::Generating,
            template: PlanningTemplate::Discovery,
            git_intent_revision: None,
        });
        project.planning_work.push(work);
        project.save_planning_work().unwrap();
        let mut app = board_tests::restart_fixture(app);
        let calls = Arc::new(AtomicUsize::new(0));
        app.task_harness = Some(Box::new(Author(calls.clone())));
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        project.planning_work =
            crate::core::planning_work::load(&project.state.planning_store).unwrap();
        if paused {
            control::set_paused(project, key, execution, 1, true).unwrap();
            let work = crate::core::planning_work::load_one(&store, key.task_intent).unwrap();
            assert!(!control::dispatch_allowed(&store, &work).unwrap());
            let error = control::set_paused(project, key, execution, 2, false).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("cannot run under the current policy")
            );
            let events = WorkflowJournal::open(&store, key, execution)
                .unwrap()
                .read()
                .unwrap();
            assert_eq!(events.len(), 2);
            assert!(matches!(events[1].transition, Transition::Paused));
            continue;
        }
        advance(project, &mut app.task_harness);
        let saved = crate::core::planning_work::load_one(&store, key.task_intent).unwrap();
        assert_eq!(saved.status, WorkStatus::NeedsAttention);
        assert_eq!(
            saved.planning_workflow.unwrap().stage,
            PlanningStage::NeedsAttention
        );
        let reason = if newer_ir {
            "Unsupported workflow IR version 2"
        } else {
            "cannot run under the current policy"
        };
        assert!(saved.detail.contains(reason), "{}", saved.detail);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(project.activity.planning_workflow.worker.is_none());
        assert_eq!(store.read(path).unwrap(), record);
        if !newer_ir {
            assert_eq!(
                StoredDefinition::load(&store, key).unwrap().graph.digest(),
                graph.digest()
            );
            assert_eq!(
                WorkflowJournal::open(&store, key, execution)
                    .unwrap()
                    .read()
                    .unwrap()
                    .len(),
                1
            );
        }
    }
}
