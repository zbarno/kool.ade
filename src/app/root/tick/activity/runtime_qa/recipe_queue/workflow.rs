//! Drive approved runtime recipes for the reviewed aggregate, retaining native receipt and claim checks.
use super::*;
use crate::{
    artifacts::planning_store::PlanningStore,
    core::executable_workflow::{DefinitionKey, PlanningStage, feature},
    execution::contract::DependencyCacheRefV1,
    project_runtime::{RuntimeOperation, RuntimeReceiptState},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(crate) struct Work {
    pub key: DefinitionKey,
    pub execution: uuid::Uuid,
    pub assignment: String,
    pub progress: std::sync::mpsc::Sender<crate::harness::LiveProgress>,
    pub cache_refs: Vec<(String, DependencyCacheRefV1)>,
}

pub(crate) fn advance(
    store: &PlanningStore,
    code: &Path,
    work: Work,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<PlanningStage> {
    let assignment = feature::qa::load_current(store, work.key, work.execution, &work.assignment)?;
    let scoped = assignment.runtime_store(store, work.key)?;
    let lock_path = scoped.root.join("recipe-worker.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(PlanningStage::AwaitingRuntimeQa),
        Err(std::fs::TryLockError::Error(err)) => return Err(err.into()),
    }
    let runtime = ProjectRuntimeStore::new(&scoped);
    let manifest = runtime
        .load_manifest()?
        .ok_or_else(|| anyhow::anyhow!("QA manifest is unavailable"))?;
    let result = run(store, code, &work, &assignment, &manifest, &scoped, cancel);
    Ok(
        result.unwrap_or_else(|error| PlanningStage::RuntimeQaRecipeAttention {
            revision: manifest.revision,
            reason: format!("{error:#}").chars().take(2048).collect(),
        }),
    )
}

fn run(
    store: &PlanningStore,
    code: &Path,
    work: &Work,
    assignment: &feature::qa::Assignment,
    manifest: &crate::project_runtime::ProjectCapabilityManifestV1,
    scoped: &PlanningStore,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<PlanningStage> {
    let uid = assignment.task.to_string();
    anyhow::ensure!(
        manifest.workspace_id == assignment.project.to_string()
            && manifest.source_sha == assignment.head
            && manifest.repository_id == assignment.repository,
        "Runtime QA assignment changed"
    );
    let Some(target) = manifest.candidate_targets.iter().find(|t| {
        t.owning_task_id == uid
            && t.repository_id == manifest.repository_id
            && candidate::can_queue_prerequisite_recovery(&t.capability_state)
            && manifest.is_active_target(&uid, &t.target_id)
            && candidate::supports_recipe_surface(t.app_surface)
    }) else {
        return Ok(PlanningStage::AwaitingRuntimeQa);
    };
    let runtime = ProjectRuntimeStore::new(scoped);
    let receipts = runtime.receipts_for_task(&uid)?;
    let next = next_operation(target, &receipts, &assignment.head).map_err(anyhow::Error::msg)?;
    let reviewed_checkout = || -> anyhow::Result<std::path::PathBuf> {
        let current = feature::implementation_input(store, work.key, work.execution)?;
        let restored = feature::qa::prepare(store, code, work.key, work.execution, cancel.clone())?;
        anyhow::ensure!(
            &restored == assignment && !cancel.load(Ordering::Acquire),
            "QA authority changed before recipe dispatch"
        );
        crate::core::implementation::workflow_qa_workspace(
            store,
            code,
            assignment,
            &current.git_intent,
            cancel.clone(),
        )
    };
    let Some((operation, ids)) = next else {
        if let (Some(build), Some(start)) = (&target.build_recipe_ref, &target.start_recipe_ref) {
            let built = candidate::latest_receipt(
                &receipts,
                RuntimeOperation::Build,
                &target.target_id,
                &assignment.head,
                build,
            );
            let started = candidate::latest_receipt(
                &receipts,
                RuntimeOperation::Start,
                &target.target_id,
                &assignment.head,
                start,
            );
            if let (Some(b), Some(s)) = (built, started) {
                anyhow::ensure!(
                    b.state == RuntimeReceiptState::Passed
                        && s.state == RuntimeReceiptState::Passed
                        && b.exit_code == Some(0)
                        && s.exit_code == Some(0)
                        && !b.artifact_hashes.is_empty()
                        && b.artifact_hashes == s.artifact_hashes,
                    "startup does not match the built, reviewed artifacts"
                );
                for operation in [RuntimeOperation::Build, RuntimeOperation::Start] {
                    runtime
                        .verify_execution_provenance(manifest, target, operation)
                        .map_err(anyhow::Error::msg)?;
                }
                let paths = super::super::request::approved_artifact_paths(manifest, target)
                    .map_err(anyhow::Error::msg)?;
                let checkout = reviewed_checkout()?;
                crate::project_runtime::verify_source_checkout(&checkout, &assignment.head, &paths)
                    .map_err(anyhow::Error::msg)?;
                let (_, snapshot_sha256) =
                    crate::execution::docker::qa_container::snapshot_selected_files(
                        &checkout,
                        &paths,
                        &b.artifact_hashes,
                        64 * 1024 * 1024,
                    )
                    .map_err(|error| anyhow::anyhow!("{}", error.message))?;
                let tests = target
                    .test_recipe_refs
                    .iter()
                    .map(|id| {
                        candidate::latest_receipt(
                            &receipts,
                            RuntimeOperation::Test,
                            &target.target_id,
                            &assignment.head,
                            id,
                        )
                        .filter(|receipt| receipt.state == RuntimeReceiptState::Passed)
                        .ok_or_else(|| anyhow::anyhow!("missing passing test receipt"))
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                let evidence = feature::qa::recipes::RecipeEvidence {
                    assignment: &work.assignment,
                    head: &assignment.head,
                    target: &target.target_id,
                    manifest_revision: manifest.revision,
                    build: b,
                    tests,
                    start: s,
                    snapshot_sha256,
                };
                let request = super::super::request::workflow::prepare(
                    assignment,
                    &evidence,
                    manifest,
                    target,
                    &paths,
                    &work.cache_refs,
                )?;
                feature::qa::recipes::record(store, work.key, assignment, &evidence, &request)?;
                return Ok(PlanningStage::RuntimeQaArtifactsReady);
            }
        }
        return Ok(PlanningStage::AwaitingRuntimeQa);
    };
    for id in &ids {
        let recipe = manifest
            .recipes
            .iter()
            .chain(&manifest.user_overrides)
            .find(|r| &r.recipe_id == id)
            .ok_or_else(|| anyhow::anyhow!("missing selected runtime recipe"))?;
        anyhow::ensure!(
            runtime.recipe_is_locally_approved(manifest, target, recipe),
            "runtime recipe does not have current local approval"
        );
    }
    runtime
        .verify_execution_provenance(manifest, target, operation)
        .map_err(anyhow::Error::msg)?;
    let checkout = reviewed_checkout()?;
    let workspace = WorkspaceRef {
        project_id: manifest.workspace_id.clone(),
        task_id: uid.clone(),
        source_sha: assignment.head.clone(),
    };
    let candidate = approved_candidate(
        manifest,
        target,
        &checkout,
        workspace,
        operation,
        ids.iter().map(String::as_str).collect(),
    )
    .map_err(anyhow::Error::msg)?
    .ok_or_else(|| anyhow::anyhow!("selected recipe lacks execution authority"))?;
    crate::project_runtime::verify_source_checkout(
        &checkout,
        &assignment.head,
        &candidate.allowed_untracked_outputs,
    )
    .map_err(anyhow::Error::msg)?;
    let selected = work
        .cache_refs
        .iter()
        .map(|(id, _)| id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    anyhow::ensure!(
        target
            .required_dependencies
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            == selected,
        "prepared dependencies changed before dispatch"
    );
    let handle = start::start_bound(
        scoped.clone(),
        uid,
        format!(
            "workflow-qa/{}/{}/{}",
            work.key.task_intent, work.execution, work.assignment
        ),
        candidate,
        work.cache_refs.clone(),
    )
    .map_err(anyhow::Error::msg)?;
    loop {
        if cancel.load(Ordering::Acquire) {
            handle.cancel();
            anyhow::bail!("Runtime QA recipe cancelled");
        }
        while let Some(update) = handle.take_progress() {
            let _ = work.progress.send(update);
        }
        if let Some(result) = handle.take_result().map_err(|_| {
            anyhow::anyhow!("runtime recipe worker disconnected; reconcile the saved claim")
        })? {
            result.map_err(anyhow::Error::msg)?;
            return Ok(PlanningStage::AwaitingRuntimeQa);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
