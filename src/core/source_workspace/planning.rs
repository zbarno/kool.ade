//! App-selected source binding for pre-task feature planning.
//!
//! A feature without a TaskIntent may inspect the project's selected primary
//! checkout through a private, pinned assessment clone. Existing task owners
//! still require their own current approved root Git intent.
//! End-to-end source planning is admitted on Linux only; other hosts return no source.
use super::AssignedSource;
use crate::{
    artifacts::planning_store::PlanningStore,
    core::{lifecycle::plan_snapshot, planning_work::Work},
    execution::contract::WorkspaceRef,
};
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};
use uuid::Uuid;

pub(crate) struct PlanningSource {
    pub repository_id: String,
    pub source_ref: String,
    pub source_sha: String,
    source: PlanningSourceKind,
}

enum PlanningSourceKind {
    AssignedTask(AssignedSource),
    FeatureAssessment {
        assessment_id: Uuid,
        feature_uid: String,
    },
}

impl PlanningSource {
    pub(crate) fn workspace_ref(&self, project_id: Uuid) -> WorkspaceRef {
        let task_id = match &self.source {
            PlanningSourceKind::AssignedTask(source) => source.owner_uid().to_string(),
            PlanningSourceKind::FeatureAssessment { assessment_id, .. } => {
                assessment_id.to_string()
            }
        };
        WorkspaceRef {
            project_id: project_id.to_string(),
            task_id,
            source_sha: self.source_sha.clone(),
        }
    }

    pub(crate) fn for_feature(
        store: &PlanningStore,
        work: &[Work],
        feature_uid: &str,
        plan_revision: u64,
        code_root: &Path,
    ) -> Result<Option<Self>, String> {
        if !cfg!(target_os = "linux") {
            return Ok(None);
        }
        if let Some(source) = AssignedSource::for_feature(store, work, feature_uid)? {
            return Ok(Some(Self {
                repository_id: source.intent.repository_id.clone(),
                source_ref: source.intent.source_ref.clone(),
                source_sha: source.intent.source_sha.clone(),
                source: PlanningSourceKind::AssignedTask(source),
            }));
        }

        let workflow_owner = plan_snapshot::workflow_task_intent(store, feature_uid)?;
        let linked_work = work
            .iter()
            .any(|item| item.feature_uid.as_deref() == Some(feature_uid));
        if workflow_owner.is_some() || linked_work {
            return Err(
                "This feature is linked to task work but has no current approved root Git intent."
                    .into(),
            );
        }

        let repository = crate::core::project_repos::ProjectManifest::load(store)
            .map_err(|error| error.to_string())?
            .target(store, code_root, "root")
            .map_err(|error| error.to_string())?;
        let (source_ref, source_sha) = crate::core::gitops::current_branch_and_head(&repository)
            .map_err(|error| error.to_string())?;
        let assessment_id = Uuid::new_v5(
            &store.project_id,
            format!("planning-assessment/v1/{feature_uid}/{plan_revision}/{source_sha}").as_bytes(),
        );
        Ok(Some(Self {
            repository_id: "root".into(),
            source_ref,
            source_sha,
            source: PlanningSourceKind::FeatureAssessment {
                assessment_id,
                feature_uid: feature_uid.to_owned(),
            },
        }))
    }

    pub(crate) fn checkout(
        &self,
        store: &PlanningStore,
        root: &Path,
        cancel: Arc<AtomicBool>,
    ) -> Result<(std::path::PathBuf, WorkspaceRef), String> {
        match &self.source {
            PlanningSourceKind::AssignedTask(source) => source.checkout(store, root, cancel),
            PlanningSourceKind::FeatureAssessment {
                assessment_id,
                feature_uid,
            } => {
                let path = crate::core::implementation::prepare_planning_assessment_clone(
                    store,
                    root,
                    *assessment_id,
                    feature_uid,
                    &self.source_ref,
                    &self.source_sha,
                    cancel,
                )
                .map_err(|error| error.to_string())?;
                Ok((
                    path,
                    WorkspaceRef {
                        project_id: store.project_id.to_string(),
                        task_id: assessment_id.to_string(),
                        source_sha: self.source_sha.clone(),
                    },
                ))
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "planning/tests.rs"]
mod tests;
