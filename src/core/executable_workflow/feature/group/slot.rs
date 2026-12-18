use super::*;
use crate::execution::{
    errors::{ExecutionError, ExecutionErrorKind},
    session::AuthorizationGenerationVerifier,
};
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct ChildSlot {
    pub(super) task: Uuid,
    pub(super) planning_uid: String,
    pub(super) prerequisites: std::collections::BTreeMap<Uuid, String>,
    pub(super) _lock: fs::File,
    pub(super) store: PlanningStore,
    pub(super) key: DefinitionKey,
    pub(super) execution: Uuid,
    pub(super) node: String,
    pub(super) plan: String,
}

#[derive(Debug)]
struct Verifier {
    slot: Arc<ChildSlot>,
    local_generation: String,
    prior: Option<Arc<dyn AuthorizationGenerationVerifier>>,
}

impl ChildSlot {
    pub(crate) fn attempt(self: &Arc<Self>) -> super::attempt::ChildAttempt {
        super::attempt::ChildAttempt {
            task: self.task,
            id: Uuid::new_v4(),
            slot: self.clone(),
        }
    }
    pub(crate) fn fence(
        self: Arc<Self>,
        prior: Option<Arc<dyn AuthorizationGenerationVerifier>>,
    ) -> Arc<dyn AuthorizationGenerationVerifier> {
        Arc::new(Verifier {
            slot: self,
            local_generation: Uuid::new_v4().to_string(),
            prior,
        })
    }
    pub(super) fn verify(&self) -> anyhow::Result<()> {
        super::ensure_parent_current(&self.store, self.key.task_intent)?;
        let cancelled = crate::persistence::cancelled_work::load(&self.store)?;
        anyhow::ensure!(
            !crate::persistence::cancelled_work::workflow_child_is_cancelled(
                &cancelled,
                &self.planning_uid,
                &self.task.to_string(),
            ),
            "workflow child was cancelled"
        );
        let input = implementation_input(&self.store, self.key, self.execution)?;
        anyhow::ensure!(
            input.snapshot.content_hash == self.plan,
            "child plan authorization changed"
        );
        let definition = StoredDefinition::load_for_execution(&self.store, self.key)?;
        let events = WorkflowJournal::open(&self.store, self.key, self.execution)?.read()?;
        let view = ExecutionView::replay(&definition.graph, self.execution, &events)
            .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            view.control.allows_dispatch(),
            "workflow child dispatch is suspended"
        );
        anyhow::ensure!(
            view.nodes.get(&self.node) == Some(&NodeStatus::Running),
            "task group is no longer running"
        );
        for (uid, head) in &self.prerequisites {
            anyhow::ensure!(
                verified_head(&view, &self.node, *uid) == Some(head.as_str()),
                "verified prerequisite changed during child execution"
            );
        }
        Ok(())
    }
}

pub(super) fn verified_head<'a>(view: &'a ExecutionView, node: &str, uid: Uuid) -> Option<&'a str> {
    let attempt = view.child_attempts.get(&(node.to_owned(), uid))?;
    match &attempt.state {
        crate::core::executable_workflow::ChildState::Verified(head) => Some(head.as_str()),
        _ => None,
    }
}

fn denied(reason: impl ToString) -> ExecutionError {
    ExecutionError::new(ExecutionErrorKind::PolicyDenied, reason.to_string(), false)
}

impl AuthorizationGenerationVerifier for Verifier {
    fn generation(&self) -> String {
        self.prior
            .as_ref()
            .map_or_else(|| self.local_generation.clone(), |prior| prior.generation())
    }
    fn verify(&self, generation: &str) -> Result<(), ExecutionError> {
        if let Some(prior) = &self.prior {
            prior.verify(generation)?;
        } else if generation != self.local_generation {
            return Err(denied("child authorization generation changed"));
        }
        self.slot.verify().map_err(denied)
    }
    fn begin_remote_attempt(
        &self,
        id: &str,
        worker: &str,
        worker_host_key_fingerprint: &str,
    ) -> Result<String, ExecutionError> {
        self.verify(&self.generation())?;
        self.prior
            .as_ref()
            .ok_or_else(|| denied("remote child execution requires a native worker claim"))?
            .begin_remote_attempt(id, worker, worker_host_key_fingerprint)
    }
    fn mark_remote_attempt_started(
        &self,
        dispatch: &crate::execution::backend::ExecutionHandleV1,
        request: &crate::execution::contract::ExecutionRequestV1,
        workspace: &crate::execution::contract::WorkspaceRef,
        authorization_generation: &str,
    ) -> Result<(), ExecutionError> {
        self.verify(&self.generation())?;
        self.prior
            .as_ref()
            .ok_or_else(|| denied("missing native worker claim"))?
            .mark_remote_attempt_started(dispatch, request, workspace, authorization_generation)
    }
    fn finish_remote_attempt(&self) -> Result<(), ExecutionError> {
        self.prior
            .as_ref()
            .ok_or_else(|| denied("missing native worker claim"))?
            .finish_remote_attempt()
    }
    fn confirm_remote_attempt_lost(&self) -> Result<(), ExecutionError> {
        self.prior
            .as_ref()
            .ok_or_else(|| denied("missing native worker claim"))?
            .confirm_remote_attempt_lost()
    }
}
