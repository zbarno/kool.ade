use super::super::super::super::*;
use crate::core::implementation::repository_cache::RepositoryCache;
use std::time::{Duration, Instant};

#[path = "fixture/lifecycle.rs"]
mod lifecycle;
#[path = "fixture/state.rs"]
mod state;
use lifecycle::{done_dependency_record, ready_record};
use state::{StateSpec, save_state, state_json, write_task};

pub(super) struct Fixture {
    pub(super) sandbox: Sandbox,
    pub(super) current_repo: std::path::PathBuf,
    pub(super) sibling_repo: std::path::PathBuf,
    pub(super) sibling_branch: String,
    state: Implementation,
    runner: Runner,
    pub(super) reviewed_head: String,
    dir: std::path::PathBuf,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let sandbox = Sandbox::new_with_initial_files(&[("src/base.rs", "base\n")]);
        let (progress, _) = std::sync::mpsc::channel();
        let runner = Runner {
            gh: sandbox.gh.to_string_lossy().into_owned(),
            runtime_config_source: None,
            deadline: Instant::now() + Duration::from_secs(60),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            progress,
            authorization_verifier: None,
        };
        let current_raw =
            String::from_utf8(sandbox.planning_store.read(&sandbox.ticket).unwrap()).unwrap();
        let current_uid = crate::domain::ArtifactIdentity::from_markdown(&current_raw)
            .unwrap()
            .unwrap()
            .uid;
        let current_identity = crate::domain::ArtifactIdentity::from_markdown(&current_raw)
            .unwrap()
            .unwrap();
        let batch_uid = current_identity
            .parent_uid
            .clone()
            .expect("sandbox ticket belongs to its original task batch");
        let current_text = crate::artifacts::task_docs::visible_content(&current_raw).to_owned();
        let parent_uid = uuid::Uuid::new_v4().to_string();
        let parent_plan_uid = uuid::Uuid::new_v4().to_string();
        let mut workflow =
            crate::artifacts::task_docs::load_workflow(&sandbox.planning_store).unwrap();
        let batch_identity = workflow
            .task_batches
            .iter()
            .find_map(|batch| batch.identity.as_ref().filter(|id| id.uid == batch_uid))
            .cloned()
            .unwrap_or_else(|| crate::domain::ArtifactIdentity {
                uid: batch_uid.clone(),
                display_id: "BATCH-1".into(),
                title: "Fixture".into(),
                parent_uid: None,
            });
        let dep_ticket = "planning/tasks/feature/000-dependency.md";
        let dep_text = "# Reviewed sibling\n\nRepository: root\n";
        let dep_md = crate::domain::ArtifactIdentity::preserve_markdown_with_parent(
            dep_text,
            None,
            "TASK-000",
            "Reviewed sibling",
            Some(&batch_uid),
        )
        .unwrap();
        let dependency_uid = crate::domain::ArtifactIdentity::from_markdown(&dep_md)
            .unwrap()
            .unwrap()
            .uid;
        for (path, text, original, title, dependencies) in [
            (
                sandbox.ticket.as_str(),
                current_text.as_str(),
                current_raw,
                "Current task",
                vec![dependency_uid.clone()],
            ),
            (dep_ticket, dep_text, dep_md, "Reviewed sibling", Vec::new()),
        ] {
            let identity = crate::domain::ArtifactIdentity::from_markdown(&original)
                .unwrap()
                .unwrap();
            let markdown = crate::domain::ArtifactIdentity::preserve_markdown_with_parent(
                text,
                Some(&original),
                &identity.display_id,
                title,
                Some(&batch_uid),
            )
            .unwrap();
            let identity = crate::domain::ArtifactIdentity::from_markdown(&markdown)
                .unwrap()
                .unwrap();
            let metadata =
                crate::artifacts::task_docs::TaskMetadata::new(&identity, "root", dependencies)
                    .unwrap()
                    .with_parent_task_uid(Some(&parent_plan_uid))
                    .unwrap();
            sandbox
                .planning_store
                .atomic_write(
                    path,
                    crate::artifacts::task_docs::embed(&markdown, &metadata)
                        .unwrap()
                        .as_bytes(),
                )
                .unwrap();
        }
        let mut current = crate::core::lifecycle::LifecycleStore::new(&sandbox.planning_store)
            .task_for_planning_item(&current_uid)
            .unwrap()
            .expect("sandbox seeds the current task lifecycle record");
        let feature_uid = current.feature_uid.clone();
        current.parent_task_uid = Some(parent_uid.clone());
        current.dependency_task_uids = vec![dependency_uid.clone()];
        let mut parent = ready_record(&parent_uid, &feature_uid, &parent_plan_uid, None);
        parent.subtask_uids = vec![current.task_uid.clone(), dependency_uid.clone()];
        let parent = write_task(&sandbox.planning_store, &parent, parent.revision);
        let current = write_task(&sandbox.planning_store, &current, current.revision);
        workflow.task_batches = vec![crate::core::workflow::TaskBatchRef {
            identity: Some(batch_identity),
            feature: "Fixture".into(),
            directory: "planning/tasks/feature".into(),
            count: 2,
            created_at_ms: 0,
        }];
        crate::artifacts::task_docs::save_workflow(&sandbox.planning_store, &workflow).unwrap();

        let source = sandbox.git(&sandbox.repo, &["rev-parse", "refs/heads/main"]);
        let workspace_uid = sandbox.planning_store.project_id.hyphenated().to_string();
        let cache =
            RepositoryCache::open(&sandbox.repo, &sandbox.planning_store, "root", &runner).unwrap();
        let sibling_repo = crate::core::implementation::task_repository::task_path(
            &sandbox.planning_store.root,
            "root",
            dep_ticket,
        )
        .unwrap();
        let current_repo = crate::core::implementation::task_repository::task_path(
            &sandbox.planning_store.root,
            "root",
            &sandbox.ticket,
        )
        .unwrap();
        let sibling_key = crate::core::implementation::key_for_ticket(dep_ticket);
        let sibling_branch = format!("koolade/{sibling_key}");
        let current_key = crate::core::implementation::key_for_ticket(&sandbox.ticket);
        let identity = crate::core::implementation::repository_cache::load_task_git_identity(
            &crate::core::implementation::state_dir(&sandbox.planning_store.root, dep_ticket)
                .unwrap(),
            &sandbox.repo,
            &runner,
        )
        .unwrap();
        for (clone, key) in [(&sibling_repo, &sibling_key), (&current_repo, &current_key)] {
            std::fs::create_dir_all(clone.parent().unwrap()).unwrap();
            cache
                .create_clone(
                    "main",
                    &source,
                    &format!("koolade/{key}"),
                    clone,
                    &identity,
                    &runner,
                )
                .unwrap();
        }
        assert_eq!(sandbox.git(&sibling_repo, &["rev-parse", "HEAD"]), source);
        assert_eq!(sandbox.git(&current_repo, &["rev-parse", "HEAD"]), source);
        assert_eq!(
            sandbox.git(&sibling_repo, &["symbolic-ref", "--short", "HEAD"]),
            sibling_branch
        );
        std::fs::write(sibling_repo.join("src/sibling.rs"), "reviewed sibling\n").unwrap();
        sandbox.git(&sibling_repo, &["add", "."]);
        sandbox.git(&sibling_repo, &["commit", "-qm", "reviewed sibling"]);
        let reviewed_head = sandbox.git(&sibling_repo, &["rev-parse", "HEAD"]);
        let mut saved = state_json(StateSpec {
            ticket: dep_ticket,
            ticket_text: dep_text,
            uid: &dependency_uid,
            repo: &sibling_repo,
            allocation: &sibling_key,
            source: &source,
            cache: &cache,
            planning_root: &sandbox.planning_store.root,
            workspace_uid: &workspace_uid,
        });
        assert_eq!(saved["task_uid"], dependency_uid);
        assert_eq!(saved["ticket_text"], dep_text);
        assert_eq!(saved["workspace_uid"], workspace_uid);
        saved["verified_head"] = serde_json::json!(reviewed_head);
        save_state(&sandbox.planning_store.root, dep_ticket, saved);
        let dependency =
            done_dependency_record(&dependency_uid, &feature_uid, &parent_uid, &reviewed_head);
        let dependency = write_task(&sandbox.planning_store, &dependency, dependency.revision);
        let lifecycle = crate::core::lifecycle::LifecycleStore::new(&sandbox.planning_store);
        assert_eq!(
            lifecycle
                .task_for_planning_item(&parent_plan_uid)
                .unwrap()
                .as_ref(),
            Some(&parent)
        );
        assert_eq!(
            lifecycle
                .task_for_planning_item(&current_uid)
                .unwrap()
                .as_ref(),
            Some(&current)
        );
        assert_eq!(
            lifecycle
                .task_for_planning_item(&dependency_uid)
                .unwrap()
                .as_ref(),
            Some(&dependency)
        );
        let current_dir =
            crate::core::implementation::state_dir(&sandbox.planning_store.root, &sandbox.ticket)
                .unwrap();
        crate::core::implementation::repository_cache::save_task_git_identity(
            &current_dir,
            &identity,
        )
        .unwrap();
        let current_state = state_json(StateSpec {
            ticket: &sandbox.ticket,
            ticket_text: &current_text,
            uid: &current_uid,
            repo: &current_repo,
            allocation: &current_key,
            source: &source,
            cache: &cache,
            planning_root: &sandbox.planning_store.root,
            workspace_uid: &workspace_uid,
        });
        let state: crate::core::implementation::Implementation =
            serde_json::from_value(current_state).unwrap();
        assert_eq!(state.workspace_uid.as_deref(), Some(workspace_uid.as_str()));
        assert_eq!(state.ticket_text, current_text);
        let saved_cache = RepositoryCache::from_saved_state(&state, &runner).unwrap();
        assert_eq!(saved_cache.origin_url, cache.origin_url);
        assert_eq!(saved_cache.push_url, cache.push_url);
        assert_eq!(saved_cache.fetch_url, cache.fetch_url);
        for clone in [&sibling_repo, &current_repo] {
            assert_eq!(
                sandbox.git(clone, &["config", "--get", "remote.origin.url"]),
                cache.origin_url.as_deref().unwrap()
            );
        }
        Self {
            sandbox,
            current_repo,
            sibling_repo,
            sibling_branch,
            state,
            runner,
            reviewed_head,
            dir: current_dir,
        }
    }

    pub(super) fn integrate(&mut self) -> anyhow::Result<()> {
        let cache_path = self
            .state
            .repository_cache
            .clone()
            .expect("fixture task has a saved repository cache");
        crate::core::implementation::integration::integrate_reviewed_dependencies(
            &self.sandbox.planning_store,
            &self.sandbox.planning_store.root,
            &cache_path,
            &self.dir,
            &mut self.state,
            &self.runner,
        )
    }

    pub(super) fn git(&self, repo: &std::path::Path, args: &[&str]) -> String {
        self.sandbox.git(repo, args)
    }
}
