use super::*;
use crate::core::executable_workflow::*;
use sha2::{Digest, Sha256};

/// The production Task Details surface must resolve group members from the
/// selected journal prefix and render their dependency edges. A reducer unit
/// test cannot verify clipping and selection in the egui viewport. Uses an
/// isolated synthetic planning store and a local wgpu adapter, with no provider.
#[test]
#[ignore = "GPU screenshot review; requires isolated KOOLADE_HOME and KOOLADE_UI_REVIEW_DIR"]
fn render_implementation_workflow_group() {
    assert!(std::env::var_os("KOOLADE_HOME").is_some());
    let dir = std::path::PathBuf::from(std::env::var_os("KOOLADE_UI_REVIEW_DIR").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let mut gallery = Gallery::new([1600, 1080], dir);
    fixtures::planning(&mut gallery.app);
    let Screen::Connected(project) = &mut gallery.app.screen else {
        unreachable!()
    };
    let work = &mut project.planning_work[0];
    let store = &project.state.planning_store;
    let key = DefinitionKey {
        task_intent: uuid::Uuid::parse_str(&work.uid).unwrap(),
        phase: SourceFile::Implementation,
        version: std::num::NonZeroU32::MIN,
    };
    StoredDefinition::create(
        store,
        key,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-implementation.py"
        )),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-implementation.json"
        )),
    )
    .unwrap();
    let second_version = DefinitionKey {
        version: std::num::NonZeroU32::new(2).unwrap(),
        ..key
    };
    let revised_source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/executable-workflow/feature-implementation.py"
    ))
    .replace("max_parallel=3", "max_parallel=2");
    let source_digest = format!("{:x}", Sha256::digest(revised_source.as_bytes()));
    let compiled = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/executable-workflow/feature-implementation.json"
    ));
    let mut graph: serde_json::Value = serde_json::from_str(compiled).unwrap();
    graph["source_digest"] = source_digest.clone().into();
    for node in graph["nodes"].as_array_mut().unwrap() {
        node["span"]["source_digest"] = source_digest.clone().into();
        if node["node_id"] == "implement_children" {
            node["arguments"]["max_parallel"] = 2.into();
        }
    }
    StoredDefinition::create(store, second_version, &revised_source, &graph.to_string()).unwrap();
    let definition = StoredDefinition::load(store, key).unwrap();
    let revised = StoredDefinition::load(store, second_version).unwrap();
    let affected = revisions::diff::compare(&definition, &revised).affected_prior_nodes;
    assert!(affected.contains("implement_children"));
    assert!(affected.contains("prepare_and_publish_pr"));
    assert!(!affected.contains("prepare_workspace"));
    assert!(!affected.contains("decompose"));
    let execution = uuid::Uuid::new_v4();
    let first = uuid::Uuid::new_v4().to_string();
    let second = uuid::Uuid::new_v4().to_string();
    let joined = uuid::Uuid::new_v4().to_string();
    let bytes = serde_json::to_vec(&serde_json::json!({"tasks":{
        (first.clone()):{"planning_uid":first.clone(),"title":"Add invitation storage","parent":null,"dependencies":[]},
        (second.clone()):{"planning_uid":second.clone(),"title":"Build invitation form","parent":null,"dependencies":[]},
        (joined.clone()):{"planning_uid":joined.clone(),"title":"Connect invitation flow","parent":null,"dependencies":[first,second]}
    }}))
    .unwrap();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    store.atomic_create(format!("workflows/definitions/{}/implementation/1/results/{execution}/decompose/task_graph_ref.json",key.task_intent),&bytes).unwrap();
    let journal = WorkflowJournal::open(store, key, execution).unwrap();
    use Transition::*;
    let storage = uuid::Uuid::parse_str(&first).unwrap();
    let form = uuid::Uuid::parse_str(&second).unwrap();
    let stored = uuid::Uuid::new_v4();
    let start = chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    for (index, transition) in [
        Activated,
        Started {
            node: "prepare_workspace".into(),
        },
        WorkspacePrepared {
            node: "prepare_workspace".into(),
            digest: "a".repeat(64),
        },
        Traversed {
            edge: "prepare_workspace.decompose".into(),
        },
        Started {
            node: "decompose".into(),
        },
        TaskGraphProduced {
            node: "decompose".into(),
            digest: digest.clone(),
        },
        Traversed {
            edge: "decompose.implement_children".into(),
        },
        Started {
            node: "implement_children".into(),
        },
        TaskGroupExpanded {
            node: "implement_children".into(),
            digest,
        },
        ChildStarted {
            node: "implement_children".into(),
            task: storage,
            attempt: stored,
        },
        ChildFinished {
            node: "implement_children".into(),
            task: storage,
            attempt: stored,
            verified_head: Some("a".repeat(40)),
        },
        ChildStarted {
            node: "implement_children".into(),
            task: form,
            attempt: uuid::Uuid::new_v4(),
        },
    ]
    .into_iter()
    .enumerate()
    {
        journal
            .append(ObservedEvent {
                schema_version: 1,
                sequence: index as u64 + 1,
                execution,
                graph_digest: definition.graph.digest().into(),
                observed_at: start + chrono::Duration::seconds(index as i64 * 60),
                transition,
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
        stage: PlanningStage::ImplementingTasks,
        template: PlanningTemplate::Feature,
        git_intent_revision: None,
    });
    work.detail = "Implementation tasks are ready.".into();
    work.status = crate::core::planning_work::WorkStatus::InProgress;
    gallery
        .ctx
        .data_mut(|d| d.insert_temp(egui::Id::new("koolade_selected_planning"), work.key.clone()));
    for _ in 0..5 {
        gallery.frame(vec![]);
    }
    gallery.click("Task group · Running\nimplement children");
    gallery.click("Implementation tasks");
    gallery.save("implementation-workflow-group");
    let frame = gallery.frame(vec![]);
    assert!(text_position(&frame, "Connect invitation flow").is_some());
    gallery.click("Replay");
    gallery.click("Previous event");
    let frame = gallery.frame(vec![]);
    assert!(
        text_position(
            &frame,
            "Recorded 2023-11-14T22:23:20+00:00 · 600 s from first event"
        )
        .is_some()
    );
    gallery.save("implementation-workflow-replay");
    gallery.click("Live");
    let Screen::Connected(project) = &mut gallery.app.screen else {
        unreachable!()
    };
    let parked = &mut project.planning_work[0];
    parked.status = crate::core::planning_work::WorkStatus::NeedsAttention;
    parked.planning_workflow.as_mut().unwrap().stage = PlanningStage::NeedsAttention;
    parked.detail = "Workflow scheduling is parked.".into();
    // Both phases expose history, but the synthetic task only has implementation versions.
    gallery.click("Planning workflow");
    gallery.click("Version history");
    let frame = gallery.frame(vec![]);
    assert!(text_position(&frame, "Changed · implement children (implement_children)").is_some());
    assert!(text_position(&frame, "No recorded execution for this version.").is_some());
    assert!(text_position(&frame, "Task workflow · Version 1").is_some());
    gallery.click("Prior evidence to recheck (version 1)");
    let frame = gallery.frame(vec![]);
    assert!(
        text_position(
            &frame,
            &format!(
                "implement_children · Reviewed child {storage} · {}",
                "a".repeat(40)
            )
        )
        .is_some()
    );
    assert!(!text_contains(&frame, "prepare_workspace · workspace_ref"));
    gallery.save("implementation-workflow-versions");

    // Exercise the cancelled Task Details route with the same saved graph and
    // journal. Only the rendered surface can prove history is still reachable.
    let Screen::Connected(project) = &mut gallery.app.screen else {
        unreachable!()
    };
    project.planning_work[0]
        .planning_workflow
        .as_mut()
        .unwrap()
        .stage = PlanningStage::ImplementingTasks;
    project
        .cancelled_work
        .insert(crate::persistence::cancelled_work::planning_id(
            &project.planning_work[0].uid,
        ));
    gallery.frame(vec![]);
    let frame = gallery.frame(vec![]);
    assert!(text_position(&frame, "Inspect version").is_some());
    assert!(text_contains(&frame, "Cancelled"));
    for action in [
        "Pause workflow",
        "Resume workflow",
        "Start a follow-up cycle",
    ] {
        assert!(!text_contains(&frame, action));
    }
    gallery.save("cancelled-implementation-workflow-versions");
}
