use super::*;
use crate::{artifacts::planning_store::PlanningStore, ui::Surface};

/// Pause through the native surface after the provider begins. Replaying a
/// synthetic event list alone cannot verify the worker's stale-slot recovery.
pub(super) fn during_first_draft(
    app: &mut KooladeApp,
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    calls: &Arc<AtomicUsize>,
    plan: &str,
) {
    let release = Arc::new(AtomicBool::new(false));
    app.task_harness = Some(Box::new(Drafter {
        calls: calls.clone(),
        plan: plan.to_owned(),
        release: Some(release.clone()),
    }));
    until(app, |_| calls.load(Ordering::Acquire) == 1);
    let journal = WorkflowJournal::open(store, key, execution).unwrap();
    let before = journal.read().unwrap().len() as u64;
    app.set_workflow_paused(key, execution, before, true)
        .unwrap();
    release.store(true, Ordering::Release);
    until(app, |_| {
        journal.read().unwrap().len() >= before as usize + 2
    });
    let events = journal.read().unwrap();
    assert_eq!(events.len(), before as usize + 2);
    assert!(matches!(
        events[before as usize].transition,
        Transition::Paused
    ));
    assert!(
        matches!(&events.last().unwrap().transition, Transition::ArtifactProduced { node, .. } if node == "generate_spec")
    );
    assert_eq!(calls.load(Ordering::Acquire), 1);
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let deadline = Instant::now() + Duration::from_secs(25);
    while project.activity.planning_workflow.worker.is_some() {
        project.activity.planning_workflow.next_tick = None;
        advance(project, &mut app.task_harness);
        assert!(Instant::now() < deadline, "paused worker did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Resume creates a new worker. Supply the fixture provider for that dispatch.
    app.task_harness = Some(Box::new(Drafter {
        calls: calls.clone(),
        plan: plan.to_owned(),
        release: None,
    }));
    app.set_workflow_paused(key, execution, before + 2, false)
        .unwrap();
}

/// The native scheduler must retain a returning worker's result while paused
/// and defer its second project check until resume. Replay alone cannot show
/// the provider was in flight. Uses disposable Git, signed-in Codex and
/// rootless Docker (roughly two minutes with the images cached).
#[test]
#[ignore = "requires a signed-in Codex implementation route and live repair opt-in"]
fn signed_in_repair_settles_during_pause_and_revalidates_after_resume() {
    assert_eq!(
        std::env::var("KOOLADE_TEST_LIVE_WORKFLOW_REPAIR").as_deref(),
        Ok("1")
    );
    feature_from_planning_to_publication(Case::LiveRepairPaused);
}

pub(super) fn during_repair(
    app: &mut KooladeApp,
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    claim: &str,
) {
    let journal = WorkflowJournal::open(store, key, execution).unwrap();
    let receipt = format!(
        "{}/results/{execution}/{node}/attempt-1/repair-provider-result.json",
        key.directory()
    );
    let second_check = format!(
        "{}/results/{execution}/{node}/attempt-2/result.json",
        key.directory()
    );
    let exists = |path: &str| store.resolve(std::path::Path::new(path)).unwrap().is_file();
    until_with_timeout(app, Duration::from_secs(120), |_| exists(claim));
    // Keep the worker running and give the signed-in request time to enter its provider.
    std::thread::sleep(Duration::from_secs(1));
    assert!(!exists(&receipt), "provider already returned before pause");
    let sequence = journal.read().unwrap().last().unwrap().sequence;
    app.set_workflow_paused(key, execution, sequence, true)
        .unwrap();
    let pause = journal.read().unwrap().last().unwrap().clone();
    assert!(matches!(pause.transition, Transition::Paused));
    let timeout = crate::core::turn::configured_turn_timeout() + Duration::from_secs(90);
    let deadline = Instant::now() + timeout;
    {
        let Screen::Connected(project) = &mut app.screen else {
            panic!("fixture disconnected")
        };
        loop {
            project.activity.planning_workflow.next_tick = None;
            advance(project, &mut app.task_harness);
            assert!(!exists(&second_check), "second check ran during pause");
            if exists(&receipt) && project.activity.planning_workflow.worker.is_none() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "in-flight repair did not settle while paused"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    let saved: serde_json::Value = serde_json::from_slice(&store.read(&receipt).unwrap()).unwrap();
    let time = |field: &str| {
        chrono::DateTime::parse_from_rfc3339(saved[field].as_str().unwrap())
            .unwrap()
            .to_utc()
    };
    assert!(time("started_at") <= pause.observed_at && pause.observed_at <= time("ended_at"));
    assert!(
        saved["provider_report"].is_string(),
        "in-flight provider did not return a repair report"
    );
    let observed = journal.read().unwrap().last().unwrap().sequence;
    app.set_workflow_paused(key, execution, observed, false)
        .unwrap();
}
