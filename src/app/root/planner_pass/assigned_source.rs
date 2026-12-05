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
        let intent = work
            .git_intents
            .get("root")
            .ok_or("feature planning requires assigned root Git intent")?;
        intent.validate().map_err(|error| error.to_string())?;
        let revision = work
            .planning_workflow
            .as_ref()
            .and_then(|binding| binding.git_intent_revision.as_ref());
        if intent.repository_id != "root" || revision != Some(&intent.approval_revision) {
            return Err("the planning workflow's approved Git intent changed".into());
        }
        Ok(Some(Self {
            owner,
            intent: intent.clone(),
        }))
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
