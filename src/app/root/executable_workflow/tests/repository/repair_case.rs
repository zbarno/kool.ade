use super::*;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Case {
    Hold,
    Publish,
    LostResponse,
    Revise,
    PublishBug,
    Repair,
    LiveRepair,
    LiveRepairPaused,
    CancelSettlement,
}

impl Case {
    pub(super) fn publishes(self) -> bool {
        matches!(self, Self::Publish | Self::LostResponse | Self::PublishBug)
    }

    pub(super) fn repairs(self) -> bool {
        self == Self::Repair || self.live_repair()
    }
    pub(super) fn live_repair(self) -> bool {
        matches!(self, Self::LiveRepair | Self::LiveRepairPaused)
    }
    pub(super) fn plan(self) -> String {
        if self.repairs() {
            NATIVE_PLAN.replace(
                "- Identify each project phase.",
                "- Identify each project phase.\n- Index the combined chapter files.",
            )
        } else if self == Self::Hold {
            NATIVE_PLAN.replace("- Identify each project phase.", "- Identify each project phase.\n- List the milestones of each phase.\n- Link each phase to its owner.\n- Build an ordered index of phases and milestones.\n- Link the ordered index to the ownership directory.")
        } else {
            NATIVE_PLAN.into()
        }
    }

    pub(super) fn install_checks(self, repo: &std::path::Path) {
        let command = if self.repairs() {
            std::fs::write(
                repo.join("qa-fixture/check-parts.sh"),
                concat!(
                    "set -eu\nset -- parts/part-*\n",
                    "if [ \"$#\" -gt 1 ] && [ ! -f parts/index ]; then\n",
                    "  echo 'Combined chapters need an index' >&2\n  exit 19\nfi\n",
                ),
            )
            .unwrap();
            "sh qa-fixture/check-parts.sh"
        } else {
            "cat implemented.txt"
        };
        std::fs::write(
            repo.join("AGENTS.md"),
            format!("## Quality gates\n\n- Run `{command}`.\n"),
        )
        .unwrap();
    }
}

/// The generated tasks pass separately and their integrated revision fails a real
/// project gate. Only a native workflow can prove the pinned recipe, journal,
/// retained command log and durable repair request agree across restart. Runs
/// with disposable Git, scripted authors and Linux rootless Docker (~1 minute).
#[test]
#[ignore = "requires Linux rootless Docker and KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1"]
fn aggregate_failure_records_one_repair_request_on_the_reviewed_revision() {
    feature_from_planning_to_publication(Case::Repair);
}

pub(super) fn assert_chapters(workflow: &std::path::Path, commit: &str) {
    let parts = std::process::Command::new("git")
        .args(["ls-tree", "--name-only", &format!("{commit}:parts")])
        .current_dir(workflow)
        .output()
        .unwrap();
    assert!(parts.status.success(), "integrated chapters are missing");
    let names = std::str::from_utf8(&parts.stdout).unwrap();
    assert!(
        names
            .lines()
            .filter(|name| name.starts_with("part-"))
            .count()
            >= 2,
        "fixture must integrate two independently reviewed chapters: {names}"
    );
}

pub(super) fn verify_request(
    store: &crate::artifacts::planning_store::PlanningStore,
    code: &std::path::Path,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    digest: &str,
    output: &str,
) {
    assert!(
        output.contains("Failed · sh qa-fixture/check-parts.sh"),
        "{output}"
    );
    assert!(
        output.contains("Combined chapters need an index"),
        "{output}"
    );
    let attempt = format!("{}/results/{execution}/{node}/attempt-1", key.directory());
    let path = format!("{attempt}/repair-request.json");
    let bytes = store.read(&path).unwrap();
    let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(request["failed_validation_ref"], digest);
    assert_eq!(request["exit_code"], 19);
    assert_eq!(request["next_validation_attempt"], 2);
    let instructions: serde_json::Value = serde_json::from_slice(
        &store
            .read(format!("{attempt}/repair-instructions.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(instructions["validation_ref"], digest);
    assert_eq!(instructions["failed_head"], request["failed_head"]);
    let manifest = serde_json::from_value(instructions["manifest"].clone()).unwrap();
    assert_eq!(
        crate::harness::prompt_catalog::validate_prompt_manifest(&manifest).unwrap(),
        crate::harness::prompt_catalog::PromptRole::RepairWorker,
    );
    assert!(
        instructions["user"]
            .as_str()
            .unwrap()
            .contains("Combined chapters need an index")
    );
    assert!(
        !instructions["system"]
            .as_str()
            .unwrap()
            .contains("Combined chapters need an index")
    );
    let log = store.read(format!("{attempt}/check-1.log")).unwrap();
    assert_eq!(request["log_sha256"], format!("{:x}", Sha256::digest(&log)));

    let history = WorkflowJournal::open(store, key, execution)
        .unwrap()
        .read()
        .unwrap();
    assert!(
        !feature::validation::run(
            store,
            code,
            key,
            execution,
            Arc::new(AtomicBool::new(false))
        )
        .unwrap()
    );
    assert_eq!(store.read(&path).unwrap(), bytes);
    assert_eq!(
        WorkflowJournal::open(store, key, execution)
            .unwrap()
            .read()
            .unwrap()
            .len(),
        history.len()
    );
}

/// Runs the production repair route after a real rootless aggregate check
/// fails. Only an actual provider can establish that the authorized worker
/// edits the assigned Git revision and that a second, independent execution
/// of the same project command observes the fix. Requires signed-in Codex,
/// provider and executor images, disposable Git and Linux rootless Docker.
#[test]
#[ignore = "requires a signed-in Codex implementation route and live repair opt-in"]
fn configured_worker_repairs_the_integrated_code_and_second_check_passes() {
    assert_eq!(
        std::env::var("KOOLADE_TEST_LIVE_WORKFLOW_REPAIR").as_deref(),
        Ok("1")
    );
    feature_from_planning_to_publication(Case::LiveRepair);
}

pub(super) fn verify_live_repair(
    app: &mut KooladeApp,
    store: &crate::artifacts::planning_store::PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    workflow: &std::path::Path,
    case: Case,
) {
    let result_path = format!(
        "{}/results/{execution}/{node}/attempt-1/result.json",
        key.directory()
    );
    let first: serde_json::Value =
        serde_json::from_slice(&store.read(result_path).unwrap()).unwrap();
    let _signed_in = crate::test_support::live_codex::LiveCodexAssignment::acquire(
        crate::execution::contract::WorkspaceRef {
            project_id: store.project_id.to_string(),
            task_id: key.task_intent.to_string(),
            source_sha: first["head"].as_str().unwrap().to_owned(),
        },
    );
    let app_binary = std::env::current_exe()
        .unwrap()
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap()
        .join("koolade");
    assert!(
        app_binary.is_file(),
        "build the native app for the MCP subprocess"
    );
    let _helper = crate::harness::execution_security::override_test_app_binary(app_binary);
    app.task_harness = None;
    until_with_timeout(app, Duration::from_secs(15), |stage| {
        matches!(stage, PlanningStage::AwaitingRepairRoute { .. })
    });
    let claim = format!(
        "{}/results/{execution}/{node}/attempt-1/repair-dispatch.json",
        key.directory()
    );
    assert!(
        !store
            .resolve(std::path::Path::new(&claim))
            .unwrap()
            .try_exists()
            .unwrap()
    );
    crate::app::dialogs::request_cli_auto_refresh();
    crate::app::dialogs::with_cli_background_sweeps_permitted_for_test(|| {
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        loop {
            crate::app::dialogs::poll_cli_auto_refresh_for_test();
            if let Some(entry) = crate::persistence::harness_settings::load()
                .0
                .discovered
                .get("codex")
            {
                assert!(
                    entry.ready,
                    "Codex discovery finished without a ready provider"
                );
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Codex discovery timed out"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    app.task_harness = None;
    if case == Case::LiveRepairPaused {
        super::pause::during_repair(app, store, key, execution, node, &claim);
    }
    until_with_timeout(
        app,
        crate::core::turn::configured_turn_timeout() + Duration::from_secs(90),
        |stage| {
            matches!(
                stage,
                PlanningStage::WorkValidated | PlanningStage::ValidationFailed
            )
        },
    );
    let dir = format!("{}/results/{execution}/{node}", key.directory());
    let record = |file: &str| -> serde_json::Value {
        serde_json::from_slice(&store.read(format!("{dir}/{file}")).unwrap()).unwrap()
    };
    let first = record("attempt-1/result.json");
    let candidate = record("attempt-1/repair-candidate.json");
    let second = record("attempt-2/result.json");
    use crate::core::executable_workflow::usage::{self, ProviderOperation, UsageEvidence};
    let usage = usage::load(store, key, execution).unwrap();
    let mut repairs = usage.iter().filter(|u| matches!(&u.attempt.operation, ProviderOperation::ValidationRepair {node: n, failed_attempt: 1} if n == node));
    let UsageEvidence::Recorded(meter) = &repairs.next().expect("repair provider attempt").evidence
    else {
        panic!("missing repair usage evidence")
    };
    assert!(repairs.next().is_none());
    assert!(meter.duration_ms > 0);
    assert!(
        meter
            .calls
            .iter()
            .any(|c| c.total_tokens.is_some_and(|tokens| tokens > 0))
    );
    let time = |result: &serde_json::Value| result["checks"][0]["duration_ms"].as_u64().unwrap();
    let total = time(&first) + time(&second);
    let digest = format!(
        "{:x}",
        Sha256::digest(store.read(format!("{dir}/attempt-2/result.json")).unwrap())
    );
    let shown = feature::read_presentation(store, key, execution, node, &digest).unwrap();
    assert!(shown.contains("Validation attempt 1") && shown.contains("Validation attempt 2"));
    assert!(shown.contains(&format!("Total measured command runtime: {total} ms")));
    assert_eq!(first["checks"][0]["exit_code"], 19);
    assert_eq!(
        second["checks"][0]["command"],
        first["checks"][0]["command"]
    );
    assert_eq!(second["checks"][0]["exit_code"], 0);
    assert_eq!(second["checks"][0]["passed"], true);
    assert_eq!(candidate["failed_head"], first["head"]);
    assert_eq!(candidate["head"], second["head"]);
    assert_ne!(second["head"], first["head"]);
    let object = |head: &serde_json::Value, path: &str| {
        std::process::Command::new("git")
            .args(["show", &format!("{}:{path}", head.as_str().unwrap())])
            .current_dir(workflow)
            .output()
            .unwrap()
    };
    let before = object(&first["head"], "qa-fixture/check-parts.sh");
    let after = object(&second["head"], "qa-fixture/check-parts.sh");
    assert!(before.status.success() && after.status.success());
    assert_eq!(before.stdout, after.stdout);
    assert!(!object(&first["head"], "parts/index").status.success());
    assert!(object(&second["head"], "parts/index").status.success());
    let journal = WorkflowJournal::open(store, key, execution)
        .unwrap()
        .read()
        .unwrap();
    assert_eq!(journal.iter().filter(|e| matches!(&e.transition,Transition::ValidationRepairApplied{node:id,next_attempt:2,..} if id==node)).count(),1);
    assert!(
        matches!(&journal.last().unwrap().transition,Transition::ValidationChecked{node:id,passed:true,..} if id==node)
    );
}
