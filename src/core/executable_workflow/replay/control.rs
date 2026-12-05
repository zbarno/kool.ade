use super::Transition;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunControl {
    Running,
    Paused,
    Cancelled { generation: u64 },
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
            (Self::Running, Paused) => *self = Self::Paused,
            (Self::Paused, Resumed) => *self = Self::Running,
            // Each execution starts at generation zero. Cancellation is final
            // for that execution, so its only valid increment is zero to one.
            (Self::Running | Self::Paused, Cancelled { generation: 1 }) => {
                *self = Self::Cancelled { generation: 1 };
            }
            (_, Paused | Resumed | Cancelled { .. }) => {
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
                | PlanReviewed { .. },
            ) => return Ok(false),
            _ => return Err("workflow dispatch is suspended".into()),
        }
        Ok(true)
    }
}
