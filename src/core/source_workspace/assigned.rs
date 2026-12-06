use crate::{
    artifacts::planning_store::PlanningStore,
    core::{git_intent::GitIntentV1, lifecycle::plan_snapshot, planning_work::Work},
    execution::contract::WorkspaceRef,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
use uuid::Uuid;

pub(crate) struct AssignedSource {
    owner: Uuid,
    pub intent: GitIntentV1,
}

impl AssignedSource {
    pub fn for_feature(
        store: &PlanningStore,
        work: &[Work],
        feature_uid: &str,
    ) -> Result<Option<Self>, String> {
        // The app-managed workspace bridge is Linux-only. Native clients on
        // other platforms retain their evidence-only planning and review.
        if !cfg!(target_os = "linux") {
            return Ok(None);
        }
        if let Some(owner) = plan_snapshot::workflow_task_intent(store, feature_uid)? {
            let task = work
                .iter()
                .find(|work| work.uid == owner.to_string())
                .ok_or("cannot find the task that owns the planning feature")?;
            if task.task_intent_archived_at_ms.is_some() {
                return Err("the task that owns the planning feature is archived".into());
            }
            let binding = task
                .planning_workflow
                .as_ref()
                .ok_or("missing assigned workflow")?;
            let intent = crate::core::executable_workflow::feature::planning_git_intent(
                store, task, binding,
            )
            .map_err(|error| error.to_string())?
            .filter(|intent| {
                intent.repository_id == "root" && binding.git_intent_revision.is_some()
            })
            .ok_or("feature planning requires assigned root Git intent")?;
            return Ok(Some(Self { owner, intent }));
        }

        let Some(root_uid) = Work::task_intent_uid_for_feature(work, feature_uid) else {
            return Ok(None);
        };
        let Some(task) = work.iter().find(|task| task.uid == root_uid) else {
            return Ok(None);
        };
        // A generated plan must use its immutable feature-to-workflow binding.
        if task.planning_workflow.is_some() || task.task_intent_archived_at_ms.is_some() {
            return Ok(None);
        }
        let Some(intent) = task.git_intents.get("root") else {
            return Ok(None);
        };
        intent.validate().map_err(|error| error.to_string())?;
        if intent.repository_id != "root" {
            return Err("feature planning requires assigned root Git intent".into());
        }
        let owner = Uuid::parse_str(&task.uid).map_err(|error| error.to_string())?;
        Ok(Some(Self {
            owner,
            intent: intent.clone(),
        }))
    }

    pub fn owner_uid(&self) -> Uuid {
        self.owner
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

#[cfg(all(test, target_os = "linux"))]
mod tests;
