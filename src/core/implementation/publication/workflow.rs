//! Publish only a controller-approved Feature proposal from an app-owned checkout.
use super::super::{Runner, repository_cache::RepositoryCache};
use super::pull_request::HostedPullRequest;
use super::{WorkflowCheckObservation, WorkflowCheckState};
use crate::{
    artifacts::planning_store::PlanningStore,
    core::{
        executable_workflow::DefinitionKey,
        git_intent::GitIntentV1,
        lifecycle::LifecycleStore,
        task_claim::{ClaimLeaseHandle, ClaimRequest},
    },
};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

#[derive(serde::Deserialize)]
struct Proposal {
    git_intent: GitIntentV1,
    public_body: String,
    commits: Vec<String>,
    files: Vec<String>,
    publication_diff: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublishedWorkflowPr {
    pub repository: String,
    pub url: String,
    pub number: u64,
    pub base: String,
    pub head: String,
    pub preview: String,
    pub receipt: String,
}

pub(crate) fn publish_workflow_pr(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    preview: &str,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<PublishedWorkflowPr> {
    let lifecycle = LifecycleStore::new(store);
    let (candidate, receipt) = lifecycle.approved_workflow_pr(key, execution, preview)?;
    let scope = &candidate.scope;
    let lease = ClaimLeaseHandle::new(
        ClaimRequest::new(store.project_id, candidate.work_item.to_string()).acquire()?,
    );
    let directory = format!("{}/results/{execution}/{}", key.directory(), candidate.node);
    let bytes = store.read(format!("{directory}/publication-input.json"))?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == preview,
        "publication proposal changed after approval"
    );
    let proposal: Proposal = serde_json::from_slice(&bytes)?;
    let intent = &proposal.git_intent;
    let copy = super::super::workflow_qa_checkout(
        store,
        code,
        execution,
        intent,
        &scope.source_sha,
        cancel.clone(),
    )?;
    let (destination, changes) = super::git_scope::workflow_publication_changes(
        copy.path(),
        store,
        code,
        intent,
        &scope.source_sha,
        cancel.clone(),
    )?;
    anyhow::ensure!(
        destination.repository_identity == candidate.repository_identity
            && destination.hosted_repository.as_ref() == Some(&candidate.hosted_repository)
            && destination.sha == scope.expected_base_sha
            && changes.commits == proposal.commits
            && changes.files == proposal.files
            && format!("{:x}", Sha256::digest(changes.diff.as_bytes()))
                == proposal.publication_diff,
        "current repository, destination or changed files differ from the approved proposal"
    );
    let source = crate::core::project_repos::ProjectManifest::load(store)?.target(
        store,
        code,
        &intent.repository_id,
    )?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: Some(source.clone()),
        deadline: std::time::Instant::now() + crate::core::turn::configured_turn_timeout(),
        cancel: cancel.clone(),
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: Some(Arc::new(lease.clone())),
    };
    let cache = RepositoryCache::open(&source, store, &intent.repository_id, &runner)?;
    let verify = || -> anyhow::Result<()> {
        anyhow::ensure!(
            !cancel.load(Ordering::Acquire) && cache.identity == candidate.repository_identity,
            "publication cancelled or repository changed"
        );
        let (current, consent) = lifecycle.approved_workflow_pr(key, execution, preview)?;
        anyhow::ensure!(
            current == candidate && consent == receipt,
            "publication approval changed"
        );
        cache.verify_workflow_target(store, code, intent, &scope.expected_base_sha, &runner)?;
        lease.verify()?;
        Ok(())
    };
    verify()?;
    let target = HostedPullRequest {
        checkout: copy.path(),
        repository: &candidate.hosted_repository,
        head_branch: &scope.implementation_branch,
        base_branch: &scope.destination_branch,
        head_sha: &scope.source_sha,
        base_sha: &scope.expected_base_sha,
    };
    let attempt_path = format!("{directory}/github-create-attempt.json");
    let expected_attempt =
        serde_json::to_vec(&(1u16, &candidate.work_item, preview, &receipt.receipt_uid))?;
    let ensure_branch = || -> anyhow::Result<()> {
        let reference = format!("refs/heads/{}", scope.implementation_branch);
        let remote = cache
            .push_url
            .as_deref()
            .or(cache.origin_url.as_deref())
            .ok_or_else(|| anyhow::anyhow!("missing publication remote"))?;
        let advertised = runner.git(&cache.path, &["ls-remote", "--heads", remote, &reference])?;
        if advertised.is_empty() {
            cache.push_checked(
                copy.path(),
                &scope.source_sha,
                &reference,
                &runner,
                true,
                verify,
            )?;
        } else {
            anyhow::ensure!(
                advertised.split_once('\t') == Some((&*scope.source_sha, &*reference)),
                "assigned remote branch contains different work"
            );
        }
        Ok(())
    };
    let (url, number) = transport::publish(
        transport::Request {
            store,
            target: &target,
            runner: &runner,
            title: &candidate.public_title,
            body: &proposal.public_body,
            attempt_path: &attempt_path,
            expected_attempt: &expected_attempt,
        },
        ensure_branch,
        verify,
    )?;
    // Approval was checked before both remote writes. The inspection has now
    // observed their result, even if the destination moves immediately afterward.
    Ok(PublishedWorkflowPr {
        repository: candidate.hosted_repository,
        url,
        number,
        head: scope.source_sha.clone(),
        base: scope.expected_base_sha.clone(),
        preview: preview.into(),
        receipt: receipt.receipt_uid,
    })
}

mod observe;
mod transport;
pub(crate) use observe::observe_workflow_checks;
