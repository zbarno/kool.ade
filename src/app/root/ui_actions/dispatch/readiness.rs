use super::super::{KooladeApp, Screen};

impl KooladeApp {
    pub(super) fn reassess_feature_readiness(&mut self, feature_uid: &str, snapshot_hash: &str) {
        let target = match &self.screen {
            Screen::Connected(project) => crate::app::root::clarification::readiness_target(
                project,
                feature_uid,
                snapshot_hash,
            ),
            Screen::Welcome => Err("Connect a project before reassessing readiness.".into()),
        };
        match target {
            Ok((feature_uid, plan_revision)) => {
                self.start_clarification_planner(
                    &feature_uid,
                    plan_revision,
                    crate::app::root::planner_pass::PassMode::ReadinessAssessment,
                    None,
                    None,
                );
            }
            Err(error) => self.toasts.warning(error),
        }
    }
}
