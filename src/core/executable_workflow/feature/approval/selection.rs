use crate::core::executable_workflow::{PlanningStage, SourceFile};

pub(super) fn matches_current_stage(
    stage: &PlanningStage,
    selected_feature_uid: Option<&str>,
    snapshot_feature_uid: &str,
) -> bool {
    selected_feature_uid == Some(snapshot_feature_uid)
        && matches!(
            stage,
            PlanningStage::PlanApproved
                | PlanningStage::AwaitingAuthorRoute {
                    phase: SourceFile::Implementation,
                    ..
                }
                | PlanningStage::ImplementationPlanned
                | PlanningStage::WorkspacePrepared
                | PlanningStage::Decomposing
                | PlanningStage::TasksGenerated
                | PlanningStage::ImplementingTasks
                | PlanningStage::WorkIntegrated
                | PlanningStage::WorkValidated
                | PlanningStage::WorkReviewed
                | PlanningStage::RuntimeQaRecipeAttention { .. }
                | PlanningStage::AwaitingPublication { .. }
                | PlanningStage::PublicationPending { .. }
                | PlanningStage::PullRequestOpened { .. }
                | PlanningStage::SpecificationReconciled
                | PlanningStage::AwaitingChildCompletion { .. }
                | PlanningStage::SpecificationFindings { .. }
                | PlanningStage::RuntimeQaReported { .. }
                | PlanningStage::RuntimeQaArtifactsReady
                | PlanningStage::AwaitingRuntimeQa
                | PlanningStage::ReviewFindings
                | PlanningStage::AwaitingRepairRoute { .. }
                | PlanningStage::ValidationRepairPending
                | PlanningStage::ValidationFailed
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn implementation_route_wait_requires_the_selected_snapshot() {
        let selected = "feature-selected";
        let mismatch = "feature-other";
        let implementation_wait = PlanningStage::AwaitingAuthorRoute {
            phase: SourceFile::Implementation,
            reason: "route unavailable".into(),
        };
        let planning_wait = PlanningStage::AwaitingAuthorRoute {
            phase: SourceFile::Planning,
            reason: "route unavailable".into(),
        };

        assert!(matches_current_stage(
            &implementation_wait,
            Some(selected),
            selected
        ));
        assert!(!matches_current_stage(
            &planning_wait,
            Some(selected),
            selected
        ));
        assert!(!matches_current_stage(
            &implementation_wait,
            Some(mismatch),
            selected
        ));
    }
}
