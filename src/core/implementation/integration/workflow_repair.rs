//! A repair gets a dedicated app-owned branch at the failed integration revision.
use super::super::*;
use crate::{
    artifacts::planning_store::PlanningStore, core::git_intent::GitIntentV1,
    execution::session::AuthorizationGenerationVerifier,
};
use uuid::Uuid;

pub(crate) struct RepairWorkspace {
    pub path: PathBuf,
    pub source: PathBuf,
    pub destination: String,
}

pub(crate) struct RepairAllocation<'a> {
    pub store: &'a PlanningStore,
    pub code: &'a Path,
    pub execution: Uuid,
    pub operation: Uuid,
    pub intent: &'a GitIntentV1,
    pub failed_head: &'a str,
    pub cancel: Arc<AtomicBool>,
    pub fence: Arc<dyn AuthorizationGenerationVerifier>,
}

impl RepairAllocation<'_> {
    pub fn open(&self) -> anyhow::Result<RepairWorkspace> {
        let generation = self.fence.generation();
        self.fence.verify(&generation)?;
        anyhow::ensure!(
            crate::execution::contract::is_valid_sha(self.failed_head),
            "invalid failed integration revision"
        );
        let (workflow, _) = repository_cache::prepare_workflow_clone(
            self.store,
            self.code,
            self.execution,
            self.intent,
            self.cancel.clone(),
        )?;
        let source = crate::core::project_repos::ProjectManifest::load(self.store)?.target(
            self.store,
            self.code,
            &self.intent.repository_id,
        )?;
        let runner = Runner {
            gh: "gh".into(),
            runtime_config_source: Some(source.clone()),
            deadline: Instant::now() + crate::core::turn::configured_turn_timeout(),
            cancel: self.cancel.clone(),
            progress: std::sync::mpsc::channel().0,
            authorization_verifier: Some(self.fence.clone()),
        };
        let cache = repository_cache::RepositoryCache::open(
            &source,
            self.store,
            &self.intent.repository_id,
            &runner,
        )?;
        let destination = cache
            .destination_head(&self.intent.destination_ref, &runner)?
            .ok_or_else(|| anyhow::anyhow!("approved repair destination is unavailable"))?;
        let branch = format!("koolade/repair-{}", self.operation);
        let path = workflow
            .parent()
            .ok_or_else(|| anyhow::anyhow!("missing workflow allocation"))?
            .join(format!("repair-{}", self.operation));
        let owner = serde_json::to_vec(&(
            1_u16,
            self.store.project_id,
            self.execution,
            self.operation,
            &self.intent.approval_revision,
            self.failed_head,
            &destination,
        ))?;
        let marker = ".git/koolade-workflow-repair.json";
        if !path.try_exists()? {
            let scratch = super::integrated_checkout(
                &workflow,
                self.failed_head,
                &self.intent.source_sha,
                &runner,
            )?;
            runner.git(scratch.path(), &["switch", "-c", &branch])?;
            let identity =
                repository_cache::GitCommitIdentity::from_repository(&workflow, &runner)?;
            repository_cache::configure_clone(scratch.path(), &identity, false, &runner)?;
            fs::write(scratch.path().join(marker), &owner)?;
            fs::rename(scratch.path(), &path)?;
        }
        anyhow::ensure!(
            fs::symlink_metadata(&path)?.is_dir(),
            "changed repair allocation"
        );
        repository_cache::RepositoryCache::verify_task_repository(&path, &runner)?;
        let identity = path.join(marker);
        let meta = fs::symlink_metadata(&identity)?;
        anyhow::ensure!(
            meta.is_file()
                && meta.len() == owner.len() as u64
                && fs::read(identity)? == owner
                && runner.git(&path, &["symbolic-ref", "--short", "HEAD"])? == branch
                && runner.git(&path, &["rev-parse", "HEAD"])? == self.failed_head
                && runner.git(&path, &["remote"])?.is_empty(),
            "repair checkout no longer matches its assignment"
        );
        self.fence.verify(&generation)?;
        Ok(RepairWorkspace {
            path,
            source,
            destination,
        })
    }
}

impl RepairAllocation<'_> {
    /// Snapshot the worker's actual file changes without advancing either the
    /// operator's branch or the checkout the worker was assigned.
    pub fn retain_candidate(&self) -> anyhow::Result<String> {
        let allocation = self.open()?;
        let runner = Runner {
            gh: "gh".into(),
            runtime_config_source: Some(allocation.source),
            deadline: Instant::now() + crate::core::turn::configured_turn_timeout(),
            cancel: self.cancel.clone(),
            progress: std::sync::mpsc::channel().0,
            authorization_verifier: Some(self.fence.clone()),
        };
        let repo = &allocation.path;
        runner.git(repo, &["add", "-A", "--", "."])?;
        let tree = runner.git(repo, &["write-tree"])?;
        anyhow::ensure!(
            crate::execution::contract::is_valid_sha(&tree)
                && tree != runner.git(repo, &["rev-parse", "HEAD^{tree}"])?,
            "repair worker produced no code changes"
        );
        let (workflow, _) = repository_cache::prepare_workflow_clone(
            self.store,
            self.code,
            self.execution,
            self.intent,
            self.cancel.clone(),
        )?;
        let name = format!("refs/koolade/repairs/{}", self.operation);
        if runner
            .git(&workflow, &["show-ref", "--verify", "--quiet", &name])
            .is_err()
        {
            let sha = runner.git(
                repo,
                &[
                    "commit-tree",
                    &tree,
                    "-p",
                    self.failed_head,
                    "-m",
                    "Repair failed workflow validation",
                ],
            )?;
            anyhow::ensure!(
                crate::execution::contract::is_valid_sha(&sha),
                "invalid repair commit"
            );
            let path = repo
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("invalid repair checkout"))?;
            runner.git(
                &workflow,
                &["fetch", "--no-tags", "--no-write-fetch-head", path, &sha],
            )?;
            self.fence.verify(&self.fence.generation())?;
            if let Err(error) = runner.git(&workflow, &["update-ref", &name, &sha, ""])
                && runner
                    .git(&workflow, &["show-ref", "--verify", "--quiet", &name])
                    .is_err()
            {
                return Err(error);
            }
        }
        let commit = runner.git(&workflow, &["rev-parse", "--verify", &name])?;
        anyhow::ensure!(
            runner.git(&workflow, &["show", "-s", "--format=%T %P", &commit])?
                == format!("{tree} {}", self.failed_head),
            "saved repair candidate differs from its worker changes"
        );
        Ok(commit)
    }
}

impl RepairWorkspace {
    pub fn capture<'a>(
        &self,
        harness: &'a dyn AiHarness,
        project: &Path,
        feature_id: &str,
        task: Uuid,
    ) -> impl AiHarness + use<'a> {
        super::super::telemetry::CaptureHarness::new(
            harness,
            project,
            &self.source,
            &format!("Feature: {feature_id}"),
            None,
            Some(&task.to_string()),
        )
    }
}
