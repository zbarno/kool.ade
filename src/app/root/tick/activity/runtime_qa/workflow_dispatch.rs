//! Claim an approved workflow run in its private assignment store before starting its driver.
use super::{Project, reports, request, worker};
use crate::harness::AiHarness;
use crate::runtime_qa::{QaExecutionTargetV1, QaWorkerHandle, RuntimeQaStore};
use anyhow::{Result, ensure};
use uuid::Uuid;

pub(crate) enum Dispatch {
    Waiting,
    Started(QaWorkerHandle),
    ReportReady(crate::runtime_qa::QaOutcome),
}

pub(crate) fn advance(
    project: &Project,
    task: Uuid,
    execution: Uuid,
    harness: &mut Option<Box<dyn AiHarness>>,
) -> Result<Dispatch> {
    let (key, current, expected) = request::workflow::current::recorded(project, task)?;
    ensure!(current == execution, "workflow execution changed");
    let root = RuntimeQaStore::local_root_for_workspace(project.state.planning_store.project_id)
        .map_err(anyhow::Error::msg)?;
    let store = RuntimeQaStore::new(&root);
    if store.ensure_scenarios_unapproved(&expected).is_ok() {
        return Ok(Dispatch::Waiting);
    }
    let visual_decision =
        if expected.relevant_platforms == [crate::runtime_qa::QaPlatform::HeadlessService] {
            let Some(decision) = super::workflow_applicability::decision(&store, &expected)? else {
                return Ok(Dispatch::Waiting);
            };
            Some(decision)
        } else {
            None
        };
    let lock = match worker::acquire_run_lock(&root.join(&expected.qa_run_id).join("worker.lock")) {
        Ok(lock) => lock,
        Err(worker::RunLockError::ActiveWorker) => return Ok(Dispatch::Waiting),
        Err(worker::RunLockError::Failed(reason)) => anyhow::bail!(reason),
    };
    let (prepared, revision) = request::workflow::current::prepare(project, &expected)?;
    let proposal = store
        .load_scenario_proposal(&expected)
        .map_err(anyhow::Error::msg)?;
    let evidence = request::source_evidence(project, &prepared).map_err(anyhow::Error::msg)?;
    proposal
        .validate_source_evidence(&evidence)
        .map_err(anyhow::Error::msg)?;
    let approval = store
        .load_approved_scenario_proposal(&expected, revision)
        .map_err(anyhow::Error::msg)?;
    ensure!(
        approval.execution_target == QaExecutionTargetV1::IsolatedContainer,
        "Computer Use requires a consent session for this workflow"
    );
    let claim_path = format!("driver-claims/{}.json", expected.qa_run_id);
    let claim =
        serde_json::to_vec(&(1u16, task, execution, revision, &approval, &visual_decision))?;
    let claimed = match prepared.planning_store.read(&claim_path) {
        Ok(bytes) => {
            ensure!(
                bytes == claim,
                "workflow QA claim belongs to a different approval"
            );
            true
        }
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            false
        }
        Err(error) => return Err(error.into()),
    };
    use reports::PersistedReportState;
    match reports::persisted_report_state(&store, &expected, claimed) {
        PersistedReportState::Recordable if claimed => {
            let outcome = crate::core::executable_workflow::feature::qa::report::record(
                &project.state.planning_store,
                key,
                execution,
                &expected,
                &store,
                &claim,
            )?;
            return Ok(Dispatch::ReportReady(outcome));
        }
        PersistedReportState::Missing if !claimed => {}
        _ => anyhow::bail!(
            "Workflow QA has an incomplete or mismatched attempt. Inspect the saved run before retrying."
        ),
    }
    let reviewer = crate::app::root::configured_harness_for_project_task(
        harness,
        Some(crate::persistence::harness_settings::RUNTIME_QA),
        &project.state.harness_routes.routes,
        &prepared.task_routes,
    );
    prepared.planning_store.atomic_create(&claim_path, &claim)?;
    worker::start_claimed(worker::ClaimedDispatch {
        prepared,
        scenarios: approval.scenarios,
        execution_target: approval.execution_target,
        approval_task_revision: revision,
        claimed_task_revision: revision,
        harness: reviewer,
        store_root: root,
        lock,
        computer_use: None,
    })
    .map(Dispatch::Started)
    .map_err(|reason| anyhow::anyhow!("Workflow QA could not start: {reason:?}"))
}
