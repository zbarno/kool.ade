use crate::{
    app::session::Project,
    artifacts::planning_store::PlanningStore,
    core::{git_intent::GitIntentV1, lifecycle::plan_snapshot},
    execution::contract::WorkspaceRef,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
use uuid::Uuid;

pub(super) struct AssignedSource {
    owner: Uuid,
    pub intent: GitIntentV1,
}

impl AssignedSource {
    pub fn for_feature(project: &Project, feature_uid: &str) -> Result<Option<Self>, String> {
        let Some(owner) =
            plan_snapshot::workflow_task_intent(&project.state.planning_store, feature_uid)?
        else {
            return Ok(None);
        };
        let work = project
            .planning_work
            .iter()
            .find(|work| work.uid == owner.to_string())
            .ok_or("cannot find the task that owns the planning feature")?;
        let binding = work
            .planning_workflow
            .as_ref()
            .ok_or("missing assigned workflow")?;
        let intent = crate::core::executable_workflow::feature::planning_git_intent(
            &project.state.planning_store,
            work,
            binding,
        )
        .map_err(|error| error.to_string())?
        .filter(|intent| intent.repository_id == "root" && binding.git_intent_revision.is_some())
        .ok_or("feature planning requires assigned root Git intent")?;
        Ok(Some(Self { owner, intent }))
    }

    pub fn checkout(
        &self,
        store: &PlanningStore,
        root: &Path,
        cancel: Arc<AtomicBool>,
    ) -> Result<(PathBuf, WorkspaceRef), String> {
        let allocation = Uuid::new_v5(
            &self.owner,
            format!("readiness/{}", self.intent.approval_revision).as_bytes(),
        );
        let (path, _) = crate::core::implementation::prepare_workflow_clone(
            store,
            root,
            allocation,
            &self.intent,
            cancel,
        )
        .map_err(|error| error.to_string())?;
        Ok((
            path,
            WorkspaceRef {
                project_id: store.project_id.to_string(),
                task_id: self.owner.to_string(),
                source_sha: self.intent.source_sha.clone(),
            },
        ))
    }
}

#[cfg(test)]
mod tests;
