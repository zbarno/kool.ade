use crate::artifacts::planning_store::{PlanningStore, StoreError};

use super::{FeatureEvent, FeatureGoal, TaskEvent, TaskRecord};
mod consolidated_repair;
mod corrective_plan_adoption;
pub(super) use corrective_plan_adoption::validate_consumed_retry_context;
mod current_implementation;
mod deployment;
mod feature_delta_authorization;
mod feature_event;
mod pr_state;
#[cfg(test)]
pub(super) use pr_state::authorize_before_commit as authorize_pr_before_commit_for_test;
mod reconcile_plan;
mod records;
mod replay;
mod runtime_qa;
mod spec_history;
mod spec_reconciliation;
mod spec_sync;
mod spec_sync_queue;
mod task_batch;
mod task_creation;
mod types;
pub(crate) use types::Snapshot;
pub use types::{LifecycleActor, LifecycleEventKind, LifecycleEventRecord};
pub(super) mod task_transition;
pub use current_implementation::CurrentImplementationEvidenceV1;
pub use deployment::DeploymentEvidenceV1;
pub(crate) use deployment::DeploymentObservation;
use records::{
    EventProjection, create_pair, event_path, event_record, feature_path, now_unix_ms, task_path,
};
pub use task_transition::PullRequestPublicationState;
pub use task_transition::{PrPublicationRecoveryV1, PrPublicationScopeV1, PullRequestPreparation};

/// Stores mutable lifecycle snapshots and append-only transition records in private local state.
pub struct LifecycleStore<'a> {
    pub(super) store: &'a PlanningStore,
}

impl<'a> LifecycleStore<'a> {
    pub fn new(store: &'a PlanningStore) -> Self {
        Self { store }
    }

    pub fn create_feature(&self, goal: &FeatureGoal, event_uid: &str) -> Result<(), StoreError> {
        goal.validate().map_err(StoreError::MalformedState)?;
        if goal.revision != 0
            || goal.phase != super::FeaturePhase::Exploring
            || !goal.task_uids.is_empty()
        {
            return Err(StoreError::MalformedState(
                "new feature must start at revision zero in exploring phase".into(),
            ));
        }
        let now = now_unix_ms();
        let snapshot_path = feature_path(&goal.feature_uid);
        let event_path = event_path(event_uid)?;
        let mut initial = goal.clone();
        initial.revision = 1;
        let snapshot = Snapshot {
            uid: goal.feature_uid.clone(),
            schema_version: 1,
            created_at_ms: now,
            updated_at_ms: now,
            revision: initial.revision,
            record: initial,
        };
        let event = event_record(
            event_uid,
            &goal.feature_uid,
            None,
            0,
            LifecycleActor::Manager,
            LifecycleEventKind::FeatureCreated,
            EventProjection {
                feature_revision_after: Some(1),
                initial_feature: Some(goal.clone()),
                ..EventProjection::default()
            },
        )?;
        create_pair(self.store, snapshot_path, &snapshot, event_path, event)
    }

    pub fn load_feature(&self, feature_uid: &str) -> Result<FeatureGoal, StoreError> {
        let path = feature_path(feature_uid);
        let (snapshot, _) = self.store.read_record::<Snapshot<FeatureGoal>>(&path)?;
        if snapshot.uid != feature_uid || snapshot.uid != snapshot.record.feature_uid {
            return Err(StoreError::MalformedState(
                "feature identity does not match its planning record".into(),
            ));
        }
        if snapshot.revision != snapshot.record.revision {
            return Err(StoreError::MalformedState(
                "feature record revision does not match its snapshot".into(),
            ));
        }
        snapshot
            .record
            .validate()
            .map_err(StoreError::MalformedState)?;
        Ok(snapshot.record)
    }

    pub fn load_task(&self, task_uid: &str) -> Result<TaskRecord, StoreError> {
        let path = task_path(task_uid);
        let (snapshot, _) = self.store.read_record::<Snapshot<TaskRecord>>(&path)?;
        if snapshot.uid != task_uid || snapshot.uid != snapshot.record.task_uid {
            return Err(StoreError::MalformedState(
                "task identity does not match its planning record".into(),
            ));
        }
        if snapshot.revision != snapshot.record.revision {
            return Err(StoreError::MalformedState(
                "task record revision does not match its snapshot".into(),
            ));
        }
        snapshot
            .record
            .validate()
            .map_err(StoreError::MalformedState)?;
        Ok(snapshot.record)
    }

    /// Loads the validated lifecycle task snapshots in one planning-store pass.
    pub fn list_tasks(&self) -> Result<Vec<TaskRecord>, StoreError> {
        records::load_tasks(self.store)
    }

    /// Loads the validated lifecycle feature snapshots in one planning-store pass.
    pub fn list_features(&self) -> Result<Vec<FeatureGoal>, StoreError> {
        records::load_features(self.store)
    }

    /// Resolve the lifecycle identity for a persisted planning task without
    /// assuming that its path or display key equals the lifecycle UUID.
    pub fn task_for_planning_item(
        &self,
        planning_item_uid: &str,
    ) -> Result<Option<TaskRecord>, StoreError> {
        let mut matches = self
            .list_tasks()?
            .into_iter()
            .filter(|task| task.planning_item_uid.as_deref() == Some(planning_item_uid))
            .collect::<Vec<_>>();
        if matches.len() > 1 {
            return Err(StoreError::MalformedState(
                "planning item maps to multiple lifecycle tasks".into(),
            ));
        }
        Ok(matches.pop())
    }

    pub fn load_pr_preparation(
        &self,
        work_item_uid: &str,
    ) -> Result<PullRequestPreparation, StoreError> {
        task_transition::load(self.store, work_item_uid)
    }

    pub fn authorize_pr_publication(
        &self,
        work_item_uid: &str,
        expected_revision: u64,
        event_uid: &str,
        receipt: &crate::core::lifecycle::GateReceipt,
    ) -> Result<PullRequestPreparation, StoreError> {
        pr_state::authorize(
            self.store,
            work_item_uid,
            expected_revision,
            event_uid,
            receipt,
            None,
        )
    }

    pub fn authorize_pr_publication_with_scope(
        &self,
        work_item_uid: &str,
        expected_revision: u64,
        event_uid: &str,
        receipt: &crate::core::lifecycle::GateReceipt,
        scope: &PrPublicationScopeV1,
    ) -> Result<PullRequestPreparation, StoreError> {
        pr_state::authorize(
            self.store,
            work_item_uid,
            expected_revision,
            event_uid,
            receipt,
            Some(scope),
        )
    }

    pub fn record_pr_publication_state(
        &self,
        work_item_uid: &str,
        expected_revision: u64,
        event_uid: &str,
        update: PullRequestPublicationState,
    ) -> Result<PullRequestPreparation, StoreError> {
        pr_state::record_state(
            self.store,
            work_item_uid,
            expected_revision,
            event_uid,
            update,
        )
    }

    pub fn events_for_feature(
        &self,
        feature_uid: &str,
    ) -> Result<Vec<LifecycleEventRecord>, StoreError> {
        let mut events = self
            .store
            .list_record_paths("state/lifecycle_events")?
            .into_iter()
            .map(|path| {
                self.store
                    .read_record::<LifecycleEventRecord>(&path)
                    .map(|(event, _)| event)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if events.iter().any(|event| {
            !matches!(event.schema_version, 1..=3)
                || event.revision != 1
                || !super::types::is_uuid(&event.feature_uid)
                || event
                    .task_uid
                    .as_deref()
                    .is_some_and(|uid| !super::types::is_uuid(uid))
                || matches!(
                    &event.event,
                    LifecycleEventKind::SubtaskCreated { parent_task_uid }
                        if !super::types::is_uuid(parent_task_uid)
                )
                || matches!(
                    &event.event,
                    LifecycleEventKind::PullRequestState { work_item_uid, .. }
                        if !super::types::is_uuid(work_item_uid)
                )
                || event.created_at_ms == 0
                || event.updated_at_ms < event.created_at_ms
                || event.feature_revision_after == Some(0)
        }) {
            return Err(StoreError::MalformedState(
                "lifecycle event record is malformed".into(),
            ));
        }
        events.retain(|event| event.feature_uid == feature_uid);
        events.sort_by(|left, right| {
            (left.created_at_ms, &left.uid).cmp(&(right.created_at_ms, &right.uid))
        });
        Ok(events)
    }

    pub fn apply_feature_event(
        &self,
        feature_uid: &str,
        expected_revision: u64,
        event_uid: &str,
        proposal: FeatureEvent,
    ) -> Result<FeatureGoal, StoreError> {
        if matches!(proposal, FeatureEvent::WorkflowQaObserved { .. }) {
            return Err(StoreError::MalformedState(
                "workflow QA observations require verified native evidence".into(),
            ));
        }
        feature_event::apply(
            self.store,
            feature_uid,
            expected_revision,
            event_uid,
            proposal,
        )
    }

    pub fn apply_task_event(
        &self,
        task_uid: &str,
        expected_revision: u64,
        event_uid: &str,
        proposal: TaskEvent,
    ) -> Result<TaskRecord, StoreError> {
        if matches!(
            &proposal,
            TaskEvent::CorrectivePlanAdopted { .. }
                | TaskEvent::FailedChecklistRemediationProposed { .. }
        ) {
            return Err(StoreError::MalformedState(
                "corrective plan proposals require a dedicated atomic transaction".into(),
            ));
        }
        if matches!(
            &proposal,
            TaskEvent::RuntimeQaRequested(request) if request.target_id.is_none()
        ) {
            return Err(StoreError::MalformedState(
                "new runtime QA requests require an exact target binding".into(),
            ));
        }
        if matches!(
            &proposal,
            TaskEvent::RuntimeQaCompleted { .. } | TaskEvent::RuntimeQaNotApplicable { .. }
        ) {
            return Err(StoreError::MalformedState(
                "runtime QA completion and applicability decisions must be recorded through validated evidence paths".into(),
            ));
        }
        let authorization_to_validate = match &proposal {
            TaskEvent::ConsolidatedRepairAuthorized { authorization } => {
                Some(authorization.clone())
            }
            TaskEvent::CorrectivePlanAdopted { authorization, .. } => {
                Some((**authorization).clone())
            }
            TaskEvent::ConsolidatedRepairDispatchClaimed { .. } => {
                self.load_task(task_uid)?.consolidated_repair.clone()
            }
            TaskEvent::BeginConsolidatedRepair => self
                .load_task(task_uid)?
                .consolidated_repair
                .filter(|authorization| authorization.corrective_plan.is_some()),
            _ => None,
        };
        if let Some(authorization) = authorization_to_validate.as_ref() {
            let task = self.load_task(task_uid)?;
            if let TaskEvent::CorrectivePlanAdopted { plan, .. } = &proposal {
                consolidated_repair::validate_corrective_plan(
                    self.store,
                    &task,
                    authorization,
                    plan,
                )?;
            } else if authorization.corrective_plan.is_some() {
                let plan = task.corrective_plan.as_ref().ok_or_else(|| {
                    StoreError::MalformedState("corrective dispatch has no adopted plan".into())
                })?;
                consolidated_repair::validate_corrective_plan(
                    self.store,
                    &task,
                    authorization,
                    plan,
                )?;
            } else {
                consolidated_repair::validate_direction(self.store, &task, authorization)?;
            }
        }
        task_transition::apply_task_event(
            self.store,
            task_uid,
            expected_revision,
            event_uid,
            proposal,
        )
    }
}
