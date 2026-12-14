//! Recheck the current approval, reviewed source and runtime evidence before a live QA action.
use super::*;
use crate::core::executable_workflow::{
    DefinitionKey, PlanningStage, SourceFile, Transition, WorkflowJournal, feature,
};
use crate::project_runtime::RuntimeOperation;
use std::sync::{Arc, atomic::AtomicBool};

pub(in crate::app::root::tick::activity::runtime_qa) fn recorded(
    project: &Project,
    task: uuid::Uuid,
) -> anyhow::Result<(DefinitionKey, uuid::Uuid, QaRunRequestV1)> {
    let store = &project.state.planning_store;
    let root = crate::core::planning_work::load_one(store, task)?;
    let binding = root
        .planning_workflow
        .ok_or_else(|| anyhow::anyhow!("task has no current workflow"))?;
    anyhow::ensure!(
        root.task_intent_archived_at_ms.is_none()
            && binding.stage == PlanningStage::RuntimeQaArtifactsReady
            && !project
                .cancelled_work
                .contains(&crate::persistence::cancelled_work::planning_id(&root.uid))
            && !crate::persistence::cancelled_work::load(store)?
                .contains(&crate::persistence::cancelled_work::planning_id(&root.uid)),
        "workflow is not awaiting scenario evidence"
    );
    let (key, _) = binding.phase_run(task, SourceFile::Implementation);
    let events = WorkflowJournal::open(store, key, binding.execution)?.read()?;
    let (node, digest) = events
        .iter()
        .rev()
        .find_map(|e| match &e.transition {
            Transition::RuntimeArtifactsVerified { node, request, .. }
            | Transition::RuntimeQaRetryPrepared { node, request, .. } => Some((node, request)),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("missing observed Runtime QA request"))?;
    let request = feature::qa::recipes::read_request(store, key, binding.execution, node, digest)?;
    Ok((key, binding.execution, request))
}

pub(in crate::app::root::tick::activity::runtime_qa) fn prepare(
    project: &Project,
    expected: &QaRunRequestV1,
) -> anyhow::Result<(PreparedRequest, u64)> {
    let task = uuid::Uuid::parse_str(&expected.parent_task_uid)?;
    let (key, execution, request) = recorded(project, task)?;
    anyhow::ensure!(
        &request == expected,
        "Runtime QA request has been superseded"
    );
    let store = &project.state.planning_store;
    let code = &project.state.repo_root;
    let cancel = Arc::new(AtomicBool::new(false));
    let assignment = feature::qa::prepare(store, code, key, execution, cancel.clone())?;
    let scoped = assignment.runtime_store(store, key)?;
    let subject = request
        .workflow_subject
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing aggregate QA subject"))?;
    let runtime = ProjectRuntimeStore::new(&scoped);
    let manifest = runtime
        .load_manifest()?
        .ok_or_else(|| anyhow::anyhow!("missing approved runtime manifest"))?;
    let target = manifest
        .candidate_targets
        .iter()
        .find(|target| {
            request.target_id.as_ref() == Some(&target.target_id)
                && manifest.is_active_target(&request.parent_task_uid, &target.target_id)
        })
        .ok_or_else(|| anyhow::anyhow!("Runtime QA target selection changed"))?;
    verify_provenance_for_request(&runtime, &manifest, target).map_err(anyhow::Error::msg)?;
    let receipts = runtime.receipts_for_task(&request.parent_task_uid)?;
    let latest = |op, id: &str| {
        super::super::super::recipe_queue::latest_receipt(
            &receipts,
            op,
            &target.target_id,
            &request.code_head_sha,
            id,
        )
        .filter(|receipt| receipt.state == RuntimeReceiptState::Passed)
        .ok_or_else(|| {
            anyhow::anyhow!("current runtime recipe receipt is missing or has not passed")
        })
    };
    let build = latest(
        RuntimeOperation::Build,
        target
            .build_recipe_ref
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing build recipe"))?,
    )?;
    let start = latest(RuntimeOperation::Start, &request.startup_recipe_ref)?;
    let tests = target
        .test_recipe_refs
        .iter()
        .map(|id| latest(RuntimeOperation::Test, id))
        .collect::<anyhow::Result<_>>()?;
    let paths = approved_artifact_paths(&manifest, target).map_err(anyhow::Error::msg)?;
    let input = feature::implementation_input(store, key, execution)?;
    let task_clone = crate::core::implementation::workflow_qa_workspace(
        store,
        code,
        &assignment,
        &input.git_intent,
        cancel,
    )?;
    crate::project_runtime::verify_source_checkout(&task_clone, &assignment.head, &paths)
        .map_err(anyhow::Error::msg)?;
    let (_, snapshot_sha256) = crate::execution::docker::qa_container::snapshot_selected_files(
        &task_clone,
        &paths,
        &build.artifact_hashes,
        request.bounded_limits.max_evidence_bytes as usize,
    )
    .map_err(|e| anyhow::anyhow!("{}", e.message))?;
    let evidence = RecipeEvidence {
        assignment: &subject.assignment_sha256,
        head: &assignment.head,
        target: &target.target_id,
        manifest_revision: manifest.revision,
        build,
        tests,
        start,
        snapshot_sha256,
    };
    let caches = request
        .dependency_cache_refs
        .iter()
        .map(|r| (r.dependency_request_id.clone(), r.cache_ref.clone()))
        .collect::<Vec<_>>();
    let mut verified = super::prepare(&assignment, &evidence, &manifest, target, &paths, &caches)?;
    if verified.qa_run_id != request.qa_run_id {
        verified = feature::qa::retry::replacement_request(&verified)?;
    }
    anyhow::ensure!(verified == request, "Runtime QA artifact evidence changed");
    let startup_recipe = super::startup_recipe(&manifest, target)?;
    let readiness_probe = target
        .readiness_probe_ref
        .as_ref()
        .and_then(|id| manifest.readiness_probes.get(id))
        .cloned();
    let workspace = crate::execution::contract::WorkspaceRef {
        project_id: store.project_id.to_string(),
        task_id: request.parent_task_uid.clone(),
        source_sha: assignment.head,
    };
    let functional_test_evidence = super::super::functional_test_evidence::collect(
        &runtime, &manifest, target, &workspace, &request,
    )
    .map_err(anyhow::Error::msg)?;
    let prepared = PreparedRequest {
        request,
        functional_test_evidence,
        task_clone,
        planning_store: scoped,
        workspace,
        target: target.clone(),
        startup_recipe,
        build_receipt: build.clone(),
        artifact_paths: paths,
        readiness_probe,
        task_routes: crate::core::planning_work::load_one(store, task)?.routing_overrides,
    };
    Ok((prepared, manifest.revision))
}
