use super::{ChildState, ExecutionView, NodeStatus, Transition, digest};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunControl {
    Running,
    Paused,
    Cancelled {
        generation: u64,
    },
    Superseded {
        replacement_version: std::num::NonZeroU32,
    },
}

impl RunControl {
    pub fn allows_dispatch(self) -> bool {
        self == Self::Running
    }

    /// Consume operator transitions. During suspension, only observations of
    /// previously dispatched operations may reach the normal evidence checks.
    pub(super) fn apply(&mut self, event: &Transition) -> Result<bool, String> {
        use Transition::*;
        match (*self, event) {
            (Self::Superseded { .. }, _) => {
                return Err("workflow has been superseded".into());
            }
            (
                Self::Paused,
                Superseded {
                    replacement_version,
                    ..
                },
            ) => {
                *self = Self::Superseded {
                    replacement_version: *replacement_version,
                };
            }
            (Self::Running, Paused) => *self = Self::Paused,
            (Self::Paused, Resumed) => *self = Self::Running,
            // Each execution starts at generation zero. Cancellation is final
            // for that execution, so its only valid increment is zero to one.
            (Self::Running | Self::Paused, Cancelled { generation: 1 }) => {
                *self = Self::Cancelled { generation: 1 };
            }
            (_, Paused | Resumed | Cancelled { .. } | Superseded { .. }) => {
                return Err("invalid workflow control transition".into());
            }
            (Self::Running, _) | (Self::Paused, ValidationRepairApplied { .. }) => {
                return Ok(false);
            }
            (
                _,
                ArtifactProduced { .. }
                | Succeeded { .. }
                | ChildFinished { .. }
                | ChildRemoteRecoveryObserved { .. }
                | ChildRemoteRecoveryResolved { .. }
                | WorkspacePrepared { .. }
                | TaskGraphProduced { .. }
                | GroupIntegrated { .. }
                | ValidationChecked { .. }
                | ValidationOutcomeUnknown { .. }
                | IntegrationReviewed { .. }
                | RuntimeArtifactsVerified { .. }
                | RuntimeQaReported { .. }
                | SpecificationReconciled { .. }
                | PullRequestOpened { .. }
                | HostedChecksObserved { .. }
                | PlanReviewed { .. },
            ) => return Ok(false),
            _ => return Err("workflow dispatch is suspended".into()),
        }
        Ok(true)
    }
}

impl ExecutionView {
    /// Replay can reject an unsettled checkpoint using the recorded state.
    /// The producer must still reconcile the external capability journals
    /// and verify approval before recording this observation.
    pub(super) fn check_supersession(
        &self,
        execution: Uuid,
        event: &Transition,
    ) -> Result<(), String> {
        let Transition::Superseded {
            replacement_execution,
            migration_digest,
            ..
        } = event
        else {
            return Ok(());
        };
        if *replacement_execution == execution
            || replacement_execution.is_nil()
            || !digest(migration_digest)
        {
            return Err("invalid workflow replacement identity".into());
        }
        self.check_revision_checkpoint()
    }

    pub(in crate::core::executable_workflow) fn check_revision_checkpoint(
        &self,
    ) -> Result<(), String> {
        if self.control != RunControl::Paused {
            return Err("Pause the workflow before requesting a revision.".into());
        }
        if self
            .nodes
            .values()
            .any(|status| *status == NodeStatus::Running)
            || self.child_attempts.values().any(|child| {
                matches!(
                    child.state,
                    ChildState::Running | ChildState::RemoteRecovery { .. }
                )
            })
            || self.artifacts.values().any(|outputs| {
                outputs.contains_key("unknown_validation_ref")
                    || (outputs.contains_key("publication_authorization")
                        && !outputs.contains_key("pull_request_ref"))
            })
        {
            return Err("workflow still has an unsettled operation".into());
        }
        if self
            .artifacts
            .values()
            .any(|outputs| outputs.contains_key("pull_request_ref"))
        {
            return Err("A revision cannot replace a workflow with an existing pull request until that publication can be carried forward.".into());
        }
        Ok(())
    }
}
