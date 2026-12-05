//! Assemble reviewed child commits in the workflow clone without moving its checkout.
use super::super::*;
use crate::artifacts::planning_store::PlanningStore;
use crate::core::{git_intent::GitIntentV1, lifecycle::LifecycleStore};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(crate) fn integrate_workflow_heads(
    store: &PlanningStore,
    code_root: &Path,
    execution: uuid::Uuid,
    intent: &GitIntentV1,
    heads: &BTreeMap<String, String>,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<(std::path::PathBuf, String)> {
    anyhow::ensure!(
        !heads.is_empty(),
        "implementation group contains no reviewed children"
    );
    let (workspace, _) = repository_cache::prepare_workflow_clone(
        store,
        code_root,
        execution,
        intent,
        cancel.clone(),
    )?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(120),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    let records = LifecycleStore::new(store);
    let mut integrated = intent.source_sha.clone();
    for (uid, head) in heads {
        let task = records.load_task(uid)?;
        let planning = task
            .planning_item_uid
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("child has no planning identity"))?;
        let dir = state_paths::state_dir_by_task_uid(&store.root, planning)?
            .ok_or_else(|| anyhow::anyhow!("child implementation is unavailable"))?;
        let state = read_state_file(&dir.join("state.json"))?;
        anyhow::ensure!(
            state.task_uid.as_deref() == Some(planning)
                && state.verified_head.as_deref() == Some(head)
                && task.reviewed_code_head_sha.as_deref() == Some(head)
                && task
                    .code_review
                    .as_ref()
                    .is_some_and(|r| r.decision == crate::core::lifecycle::GateDecision::Approved)
                && state.repository_id.as_deref() == Some(&intent.repository_id)
                && state.source_ref.as_deref() == Some(&intent.source_ref)
                && state.destination_branch.as_deref() == Some(&intent.destination_ref)
                && state.source_commit.as_deref() == Some(&intent.source_sha)
                && state.task_repository_kind == TaskRepositoryKind::Clone,
            "child execution no longer identifies its reviewed revision and approved Git assignment"
        );
        task_repository::validate_task_path(&store.root, &state)?;
        repository_cache::RepositoryCache::verify_task_repository(&state.task_repository, &runner)?;
        anyhow::ensure!(
            runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == *head
                && runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])?
                    == state.branch
                && runner
                    .git(
                        &state.task_repository,
                        &["status", "--porcelain", "--untracked-files=all"]
                    )?
                    .is_empty(),
            "child checkout changed after review"
        );
        let checkout = state
            .task_repository
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("invalid child checkout path"))?;
        runner.git(
            &workspace,
            &[
                "fetch",
                "--no-tags",
                "--no-write-fetch-head",
                checkout,
                head,
            ],
        )?;
        runner.git(
            &workspace,
            &["merge-base", "--is-ancestor", &intent.source_sha, head],
        )?;
        let required_base = reviewed_child_base(
            &workspace,
            &intent.source_sha,
            head,
            &records,
            &task,
            &runner,
        )?;
        anyhow::ensure!(
            state.base_commit == required_base,
            "child checkout started from a different prerequisite revision"
        );
        runner.git(
            &workspace,
            &["merge-base", "--is-ancestor", &required_base, head],
        )?;
        integrated = merge_reviewed(&workspace, &integrated, head, &runner)?;
    }
    Ok((workspace, integrated))
}

pub(in crate::core::implementation) fn reviewed_child_base(
    workspace: &Path,
    source: &str,
    head: &str,
    records: &LifecycleStore<'_>,
    task: &crate::core::lifecycle::TaskRecord,
    runner: &Runner,
) -> anyhow::Result<String> {
    let mut required_base = source.to_owned();
    let mut dependencies = task.dependency_task_uids.clone();
    dependencies.sort();
    for dependency in dependencies {
        let prior = records.load_task(&dependency)?;
        let prior_head = prior
            .reviewed_code_head_sha
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("child prerequisite has no reviewed head"))?;
        anyhow::ensure!(
            prior.feature_uid == task.feature_uid
                && prior.approved_plan_sha256 == task.approved_plan_sha256
                && prior.code_review.as_ref().is_some_and(
                    |review| review.decision == crate::core::lifecycle::GateDecision::Approved
                ),
            "child prerequisite has no matching plan and review"
        );
        runner.git(
            workspace,
            &["merge-base", "--is-ancestor", prior_head, head],
        )?;
        required_base = merge_reviewed(workspace, &required_base, prior_head, runner)?;
    }
    Ok(required_base)
}

fn merge_reviewed(
    workspace: &Path,
    current: &str,
    child: &str,
    runner: &Runner,
) -> anyhow::Result<String> {
    if runner
        .git(workspace, &["merge-base", "--is-ancestor", child, current])
        .is_ok()
    {
        return Ok(current.to_owned());
    }
    let tree = runner.git(workspace, &["merge-tree", "--write-tree", current, child])?;
    anyhow::ensure!(
        crate::execution::contract::is_valid_sha(&tree),
        "reviewed heads have an unresolved integration conflict"
    );
    let ref_key = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(current, child, &tree))?)
    );
    let name = format!("refs/koolade/integrated/{ref_key}");
    if runner
        .git(workspace, &["show-ref", "--verify", "--quiet", &name])
        .is_err()
    {
        let candidate = runner.git(
            workspace,
            &[
                "commit-tree",
                &tree,
                "-p",
                current,
                "-p",
                child,
                "-m",
                "Integrate reviewed workflow task",
            ],
        )?;
        // A concurrent controller may install the same tree and parents first.
        if let Err(error) = runner.git(workspace, &["update-ref", &name, &candidate, ""])
            && runner
                .git(workspace, &["show-ref", "--verify", "--quiet", &name])
                .is_err()
        {
            return Err(error);
        }
    }
    let commit = runner.git(
        workspace,
        &["rev-parse", "--verify", &format!("{name}^{{commit}}")],
    )?;
    anyhow::ensure!(
        runner.git(workspace, &["show", "-s", "--format=%T %P", &commit])?
            == format!("{tree} {current} {child}"),
        "recorded workflow integration differs from the reviewed heads"
    );
    Ok(commit)
}

#[cfg(test)]
mod tests;
