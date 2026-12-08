//! Prepare an independent, locally scoped checkout for an approved workflow.
use super::*;
use crate::{artifacts::planning_store::PlanningStore, core::git_intent::GitIntentV1};
use std::{
    fs,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// Allocate a private, remote-free task clone for pre-task planning of an
/// unowned feature. The assessment UUID, feature, selected branch, and commit
/// are recorded in the clone's protected Git metadata; this grants no Git
/// publication authority.
pub(crate) fn prepare_planning_assessment_clone(
    store: &PlanningStore,
    code_root: &Path,
    assessment_id: Uuid,
    feature_uid: &str,
    source_ref: &str,
    source_sha: &str,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<PathBuf> {
    let feature = Uuid::parse_str(feature_uid)?;
    anyhow::ensure!(
        feature.hyphenated().to_string() == feature_uid,
        "Feature identity is invalid"
    );
    anyhow::ensure!(
        matches!(source_sha.len(), 40 | 64)
            && source_sha.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Assessment source commit is invalid"
    );
    let source = crate::core::project_repos::ProjectManifest::load(store)?
        .target(store, code_root, "root")?;
    let metadata = fs::symlink_metadata(&source)?;
    anyhow::ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "Selected primary checkout is not a real directory"
    );
    let source = source.canonicalize()?;
    anyhow::ensure!(
        crate::core::gitops::worktree_root(&source).as_deref() == Some(source.as_path()),
        "Selected primary checkout is not a Git worktree root"
    );

    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(120),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    anyhow::ensure!(
        runner.git(&source, &["symbolic-ref", "--short", "HEAD"])? == source_ref
            && runner.git(&source, &["rev-parse", "--verify", "HEAD^{commit}"])? == source_sha,
        "Selected primary checkout moved before assessment clone allocation"
    );
    runner.git(&source, &["check-ref-format", "--branch", source_ref])?;

    let allocation = crate::core::implementation::state_paths::key(&format!(
        "planning-assessment-{assessment_id}"
    ));
    let destination = crate::core::implementation::task_repository::allocated_path(
        &store.project_id.to_string(),
        "root",
        &allocation,
    )?;
    let branch = format!("koolade/{allocation}");
    let project_root = crate::persistence::project_dir(&store.project_id.to_string());
    for path in destination
        .ancestors()
        .take_while(|path| path.starts_with(&project_root))
    {
        match fs::symlink_metadata(path) {
            Ok(metadata) => anyhow::ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "Assessment clone allocation contains a symlink or non-directory"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    let _allocation_lock = acquire(&destination, &runner)?;
    let owner = serde_json::to_vec(&serde_json::json!({
        "schema_version": 1,
        "project": store.project_id,
        "purpose": "planning_assessment",
        "assessment": assessment_id,
        "feature_uid": feature_uid,
        "repository_id": "root",
        "source_ref": source_ref,
        "source_sha": source_sha,
    }))?;
    if !destination.try_exists()? {
        let cache = RepositoryCache::open(&source, store, "root", &runner)?;
        let pinned = format!("koolade-cache/{source_sha}");
        cache.import_local_branch(&source, &pinned, source_sha, &runner)?;
        let identity = GitCommitIdentity {
            name: "Kool.ad/e planning assessment".into(),
            email: "planning-assessment@koolade.invalid".into(),
        };
        let _cache_lock = acquire(&cache.path, &runner)?;
        create_independent_clone(
            &cache.path,
            CloneRequest {
                workflow_owner: Some(&owner),
                source_branch: &pinned,
                source_commit: source_sha,
                task_branch: &branch,
                destination: &destination,
                commit_identity: &identity,
                remotes: CloneRemotes {
                    origin: None,
                    push: None,
                },
            },
            &runner,
        )?;
    }
    RepositoryCache::verify_task_repository(&destination, &runner)?;
    let marker = destination.join(".git/koolade-workflow-owner.json");
    let metadata = fs::symlink_metadata(&marker)?;
    anyhow::ensure!(
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() == owner.len() as u64
            && fs::read(marker)? == owner,
        "Assessment clone ownership does not match the selected feature and source"
    );
    anyhow::ensure!(
        runner.git(&destination, &["symbolic-ref", "--short", "HEAD"])? == branch
            && runner.git(&destination, &["rev-parse", "HEAD"])? == source_sha
            && runner.git(&destination, &["remote"])?.is_empty()
            && runner
                .git(
                    &destination,
                    &["status", "--porcelain", "--untracked-files=all"]
                )?
                .is_empty(),
        "Assessment clone differs from its pinned source or clean initial state"
    );
    Ok(destination)
}

pub(crate) fn prepare_workflow_clone(
    store: &PlanningStore,
    code_root: &Path,
    execution: Uuid,
    intent: &GitIntentV1,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<(PathBuf, String)> {
    intent.validate()?;
    let source = crate::core::project_repos::ProjectManifest::load(store)?.target(
        store,
        code_root,
        &intent.repository_id,
    )?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(120),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    let allocation =
        crate::core::implementation::state_paths::key(&format!("workflow-{execution}"));
    let destination = crate::core::implementation::task_repository::allocated_path(
        &store.project_id.to_string(),
        &intent.repository_id,
        &allocation,
    )?;
    let branch = format!("koolade/{allocation}");
    let project_root = crate::persistence::project_dir(&store.project_id.to_string());
    for path in destination
        .ancestors()
        .take_while(|path| path.starts_with(&project_root))
    {
        match fs::symlink_metadata(path) {
            Ok(m) => anyhow::ensure!(
                m.is_dir() && !m.is_symlink(),
                "workflow allocation is not a real directory"
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    let _allocation_lock = acquire(&destination, &runner)?;
    let owner = serde_json::to_vec(
        &serde_json::json!({"schema_version":1,"project":store.project_id,"execution":execution,"intent":intent.approval_revision}),
    )?;
    if !destination.try_exists()? {
        let cache = RepositoryCache::open(&source, store, &intent.repository_id, &runner)?;
        let pinned = format!("koolade-cache/{}", intent.source_sha);
        cache.import_local_branch(&source, &pinned, &intent.source_sha, &runner)?;
        let identity = GitCommitIdentity::from_repository(&source, &runner)?;
        let _cache_lock = acquire(&cache.path, &runner)?;
        create_independent_clone(
            &cache.path,
            CloneRequest {
                workflow_owner: Some(&owner),
                source_branch: &pinned,
                source_commit: &intent.source_sha,
                task_branch: &branch,
                destination: &destination,
                commit_identity: &identity,
                remotes: CloneRemotes {
                    origin: None,
                    push: None,
                },
            },
            &runner,
        )?;
    }
    RepositoryCache::verify_task_repository(&destination, &runner)?;
    let marker = destination.join(".git/koolade-workflow-owner.json");
    let metadata = fs::symlink_metadata(&marker)?;
    anyhow::ensure!(
        metadata.is_file()
            && !metadata.is_symlink()
            && metadata.len() == owner.len() as u64
            && fs::read(marker)? == owner,
        "workspace ownership does not match this workflow"
    );
    anyhow::ensure!(
        runner.git(&destination, &["symbolic-ref", "--short", "HEAD"])? == branch
            && runner.git(&destination, &["rev-parse", "HEAD"])? == intent.source_sha
            && runner.git(&destination, &["remote"])?.is_empty()
            && runner
                .git(
                    &destination,
                    &["status", "--porcelain", "--untracked-files=all"]
                )?
                .is_empty(),
        "workflow checkout differs from its assigned branch, pinned source, or initial clean state"
    );
    Ok((destination, branch))
}

#[cfg(target_os = "linux")]
impl RepositoryCache {
    pub(in crate::core::implementation) fn verify_workflow_target(
        &self,
        store: &PlanningStore,
        code_root: &Path,
        intent: &GitIntentV1,
        expected_base: &str,
        runner: &Runner,
    ) -> anyhow::Result<()> {
        let manifest = crate::core::project_repos::ProjectManifest::load(store)?;
        let repo = manifest
            .repositories
            .iter()
            .find(|r| r.id == intent.repository_id)
            .ok_or_else(|| anyhow::anyhow!("assigned publication repository was removed"))?;
        let checkout = manifest.target(store, code_root, &repo.id)?;
        let fetch = effective_remote_url(&checkout, false, runner)?;
        let push = effective_remote_url(&checkout, true, runner)?;
        let configured_push = configured_value(&checkout, "remote.origin.pushurl", runner)?
            .or_else(|| self.origin_url.clone());
        anyhow::ensure!(
            identity_for_repository(&repo.remote, fetch.as_deref(), push.as_deref(), &checkout)?
                == self.identity
                && configured_push == self.push_identity_url,
            "assigned repository or endpoints changed after approval"
        );
        let remote = fetch
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("publication has no hosted fetch endpoint"))?;
        let reference = format!("refs/heads/{}", intent.destination_ref);
        let observed = runner.git(&self.path, &["ls-remote", "--heads", remote, &reference])?;
        anyhow::ensure!(
            observed.split_once('\t') == Some((expected_base, reference.as_str())),
            "destination branch moved after publication approval"
        );
        Ok(())
    }
}
