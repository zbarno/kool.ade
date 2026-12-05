//! Resolve a native task or aggregate QA assignment before reading or configuring its runtime.
use crate::{
    app::session::Project, artifacts::planning_store::PlanningStore,
    project_runtime::ProjectCapabilityManifestV1,
};
use std::path::{Path, PathBuf};

pub(super) struct Binding {
    pub store: PlanningStore,
    pub task: String,
    pub repository: String,
    pub workspace: Option<String>,
    pub head: Option<String>,
    source: Source,
}

enum Source {
    Native(PathBuf),
    #[cfg(target_os = "linux")]
    Workflow {
        execution: uuid::Uuid,
        intent: crate::core::git_intent::GitIntentV1,
    },
}

pub(super) enum Checkout {
    Native(PathBuf),
    #[cfg(target_os = "linux")]
    Workflow(tempfile::TempDir),
}
impl AsRef<Path> for Checkout {
    fn as_ref(&self) -> &Path {
        match self {
            Self::Native(path) => path,
            #[cfg(target_os = "linux")]
            Self::Workflow(dir) => dir.path(),
        }
    }
}

impl Binding {
    pub(super) fn resolve(project: &Project, ticket: &str) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        if let Some(reference) = ticket.strip_prefix("workflow-qa/") {
            use crate::core::executable_workflow::{SourceFile, feature};
            let mut fields = reference.split('/');
            let mut uid = || {
                fields
                    .next()
                    .and_then(|s| uuid::Uuid::parse_str(s).ok())
                    .ok_or("Invalid workflow QA identity.")
            };
            let task = uid()?;
            let execution = uid()?;
            let sha = fields.next().ok_or("Missing workflow QA assignment.")?;
            if fields.next().is_some() {
                return Err("Invalid workflow QA reference.".into());
            }
            let store = &project.state.planning_store;
            let work =
                crate::core::planning_work::load_one(store, task).map_err(|e| e.to_string())?;
            let binding = work
                .planning_workflow
                .ok_or("Missing workflow QA assignment.")?;
            let (key, active_execution) = binding.phase_run(task, SourceFile::Implementation);
            if execution != active_execution {
                return Err("Workflow QA assignment has been superseded.".into());
            }
            let assignment =
                feature::qa::load_current(store, key, execution, sha).map_err(|e| e.to_string())?;
            let intent = feature::implementation_input(store, key, execution)
                .map_err(|e| e.to_string())?
                .git_intent;
            return Ok(Self {
                store: assignment
                    .runtime_store(store, key)
                    .map_err(|e| e.to_string())?,
                task: task.to_string(),
                workspace: Some(store.project_id.to_string()),
                repository: assignment.repository,
                head: Some(assignment.head),
                source: Source::Workflow { execution, intent },
            });
        }
        let metadata = project
            .task_documents
            .iter()
            .find(|d| d.path == ticket)
            .and_then(|d| d.metadata.as_ref())
            .ok_or("Task identity is unavailable.")?;
        let implementation = project
            .implementation_states
            .get(ticket)
            .ok_or("Task implementation is unavailable.")?;
        if implementation
            .task_uid
            .as_ref()
            .is_some_and(|uid| uid != &metadata.uid)
        {
            return Err("Task identity changed; reopen the task before configuration.".into());
        }
        Ok(Self {
            store: project.state.planning_store.clone(),
            task: metadata.uid.clone(),
            repository: metadata.repository_id.clone(),
            workspace: implementation.workspace_uid.clone(),
            head: implementation.verified_head.clone(),
            source: Source::Native(implementation.task_repository.clone()),
        })
    }

    pub(super) fn validate(&self, manifest: &ProjectCapabilityManifestV1) -> Result<(), String> {
        if self.workspace.as_deref() != Some(&manifest.workspace_id)
            || self.repository != manifest.repository_id
            || self.head.as_deref() != Some(&manifest.source_sha)
        {
            return Err("Runtime state is stale or belongs to a different task, workspace, repository, or source revision. Discover again.".into());
        }
        Ok(())
    }

    pub(super) fn checkout(&self, _project: &Project) -> Result<Checkout, String> {
        match &self.source {
            Source::Native(path) => Ok(Checkout::Native(path.clone())),
            #[cfg(target_os = "linux")]
            Source::Workflow { execution, intent } => {
                crate::core::implementation::workflow_qa_checkout(
                    &_project.state.planning_store,
                    &_project.state.repo_root,
                    *execution,
                    intent,
                    self.head.as_deref().ok_or("Missing reviewed revision.")?,
                    std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                )
                .map(Checkout::Workflow)
                .map_err(|e| e.to_string())
            }
        }
    }
}
