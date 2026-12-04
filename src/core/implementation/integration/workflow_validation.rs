//! Run the project's pinned quality gates on an isolated copy of an integrated commit.
use super::super::*;
use crate::{
    artifacts::planning_store::PlanningStore,
    core::git_intent::GitIntentV1,
    execution::{contract::WorkspaceRef, session::AuthorizationGenerationVerifier},
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct GateResult {
    pub command: String,
    /// None when the backend lost contact after dispatch.
    pub passed: Option<bool>,
    pub output_sha256: String,
    #[serde(default)]
    pub output_bytes: Option<u64>,
    pub detail: String,
}

impl GateResult {
    fn from_verification(command: String, outcome: anyhow::Result<String>) -> (Self, String) {
        let passed = match &outcome {
            Ok(_) => Some(true),
            Err(error) if error.is::<super::super::runner::VerificationOutcomeUnknown>() => None,
            Err(_) => Some(false),
        };
        let text = outcome.unwrap_or_else(|error| format!("{error:#}"));
        let result = Self {
            output_bytes: Some(text.len() as u64),
            command,
            passed,
            output_sha256: format!("{:x}", Sha256::digest(text.as_bytes())),
            detail: if passed == Some(true) {
                String::new()
            } else {
                text.chars().take(2048).collect()
            },
        };
        (result, text)
    }
}

pub(crate) struct ValidationContext<'a> {
    pub store: &'a PlanningStore,
    pub code: &'a Path,
    pub task: Uuid,
    pub execution: Uuid,
    pub intent: &'a GitIntentV1,
    pub head: &'a str,
    pub attempt_dir: &'a str,
    pub cancel: Arc<AtomicBool>,
    pub fence: Arc<dyn AuthorizationGenerationVerifier>,
}

pub(crate) fn validate_integration(ctx: ValidationContext<'_>) -> anyhow::Result<Vec<GateResult>> {
    let ValidationContext {
        store,
        code,
        task,
        execution,
        intent,
        head,
        attempt_dir,
        cancel,
        fence,
    } = ctx;
    anyhow::ensure!(
        crate::execution::contract::is_valid_sha(head),
        "invalid integration revision"
    );
    let (workspace, _) =
        repository_cache::prepare_workflow_clone(store, code, execution, intent, cancel.clone())?;
    let source = crate::core::project_repos::ProjectManifest::load(store)?.target(
        store,
        code,
        &intent.repository_id,
    )?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: Some(source.clone()),
        deadline: Instant::now() + crate::core::turn::configured_turn_timeout(),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: Some(fence.clone()),
    };
    let cache =
        repository_cache::RepositoryCache::open(&source, store, &intent.repository_id, &runner)?;
    let destination = cache
        .destination_head(&intent.destination_ref, &runner)?
        .ok_or_else(|| anyhow::anyhow!("authorized destination ref is unavailable"))?;
    let scratch = integrated_checkout(&workspace, head, &intent.source_sha, &runner)?;
    let copy = scratch.path();
    let checks = initial_reconciliation::support::required_task_checks_at_commit(
        copy,
        &runner,
        &intent.source_sha,
    )?;
    anyhow::ensure!(
        !checks.is_empty(),
        "no project quality gates are defined for the approved changes"
    );
    anyhow::ensure!(checks.len() <= 128, "project quality gate budget exceeded");
    let workspace_ref = WorkspaceRef {
        project_id: store.project_id.to_string(),
        task_id: task.to_string(),
        source_sha: head.to_owned(),
    };
    let generation = fence.generation();
    let mut results = Vec::new();
    for command in checks {
        fence.verify(&generation)?;
        let outcome = runner.verify(copy, &command, &workspace_ref, Some(destination.clone()));
        let (result, text) = GateResult::from_verification(command, outcome);
        store.atomic_create(
            format!("{attempt_dir}/check-{}.log", results.len() + 1),
            text.as_bytes(),
        )?;
        let proceed = result.passed == Some(true);
        results.push(result);
        fence.verify(&generation)?;
        if !proceed {
            break;
        }
    }
    Ok(results)
}

pub(in crate::core::implementation) fn integrated_checkout(
    workspace: &Path,
    head: &str,
    base: &str,
    runner: &Runner,
) -> anyhow::Result<tempfile::TempDir> {
    let scratch = tempfile::Builder::new()
        .prefix("workflow-inspection-")
        .tempdir_in(
            workspace
                .parent()
                .ok_or_else(|| anyhow::anyhow!("missing workflow allocation"))?,
        )?;
    let copy = scratch.path();
    let source_path = workspace
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("invalid workflow path"))?;
    runner.git(copy, &["init", "-q"])?;
    runner.git(
        copy,
        &[
            "fetch",
            "--no-tags",
            "--no-write-fetch-head",
            source_path,
            head,
        ],
    )?;
    runner.git(copy, &["checkout", "--detach", head])?;
    repository_cache::RepositoryCache::verify_task_repository(copy, runner)?;
    runner.git(copy, &["merge-base", "--is-ancestor", base, head])?;
    Ok(scratch)
}

/// Materialize only the aggregate revision selected by the workflow for runtime inspection.
pub(crate) fn workflow_qa_checkout(
    store: &PlanningStore,
    code: &Path,
    execution: Uuid,
    intent: &GitIntentV1,
    head: &str,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<tempfile::TempDir> {
    anyhow::ensure!(
        crate::execution::contract::is_valid_sha(head),
        "invalid integrated QA revision"
    );
    let (workspace, _) =
        repository_cache::prepare_workflow_clone(store, code, execution, intent, cancel.clone())?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: Some(code.to_owned()),
        deadline: Instant::now() + crate::core::turn::configured_turn_timeout(),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    integrated_checkout(&workspace, head, &intent.source_sha, &runner)
}

/// Retain the reviewed checkout and approved build outputs across recipe operations.
pub(crate) fn workflow_qa_workspace(
    store: &PlanningStore,
    code: &Path,
    assignment: &crate::core::executable_workflow::feature::qa::Assignment,
    intent: &GitIntentV1,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<PathBuf> {
    let (workflow, _) = repository_cache::prepare_workflow_clone(
        store,
        code,
        assignment.execution,
        intent,
        cancel.clone(),
    )?;
    let parent = workflow
        .parent()
        .ok_or_else(|| anyhow::anyhow!("workflow allocation has no parent"))?;
    let path = parent.join(format!("qa-{}", assignment.operation));
    let owner = serde_json::to_vec(&(
        1_u16,
        store.project_id,
        assignment.execution,
        assignment.operation,
        &intent.approval_revision,
        &assignment.head,
    ))?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(120),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    if !path.try_exists()? {
        let scratch =
            integrated_checkout(&workflow, &assignment.head, &intent.source_sha, &runner)?;
        fs::write(
            scratch.path().join(".git/koolade-runtime-qa-owner.json"),
            &owner,
        )?;
        fs::rename(scratch.path(), &path)?;
    }
    let meta = fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        meta.is_dir() && !meta.is_symlink(),
        "changed Runtime QA allocation"
    );
    repository_cache::RepositoryCache::verify_task_repository(&path, &runner)?;
    let file = path.join(".git/koolade-runtime-qa-owner.json");
    let meta = fs::symlink_metadata(&file)?;
    anyhow::ensure!(
        meta.is_file()
            && meta.len() == owner.len() as u64
            && fs::read(file)? == owner
            && runner.git(&path, &["rev-parse", "HEAD"])? == assignment.head
            && runner.git(&path, &["rev-parse", "--abbrev-ref", "HEAD"])? == "HEAD"
            && runner.git(&path, &["remote"])?.is_empty(),
        "Runtime QA checkout lost its reviewed revision or assignment"
    );
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_gate_preserves_a_disconnected_workers_unknown_outcome() {
        let error = anyhow::Error::new(super::super::super::runner::VerificationOutcomeUnknown)
            .context("checking aggregate");
        let (gate, raw) = GateResult::from_verification("cargo test".into(), Err(error));
        assert_eq!(gate.passed, None);
        assert_eq!(gate.output_bytes, Some(raw.len() as u64));
        assert_eq!(
            gate.output_sha256,
            format!("{:x}", Sha256::digest(raw.as_bytes()))
        );
        assert!(gate.detail.contains("outcome is unknown"));
        let stored = serde_json::to_vec(&gate).unwrap();
        assert_eq!(
            serde_json::from_slice::<GateResult>(&stored)
                .unwrap()
                .passed,
            None
        );
        let (failed, _) = GateResult::from_verification(
            "cargo test".into(),
            Err(anyhow::anyhow!("assertion failed")),
        );
        assert_eq!(failed.passed, Some(false));
    }
}
