use super::*;
use crate::core::implementation::repository_cache::RepositoryCache;
use std::collections::BTreeSet;

pub(in crate::core::implementation) mod approved_reference;
mod catalog;
pub(super) mod checkpoint;
mod commit;
pub(super) mod correction_context;
mod interrupted_context;
pub(super) mod prompt;
mod request;
mod requirements;
mod retry;
mod scratch;
mod workspace;
pub(in crate::core::implementation) use scratch::ReportCheckClone;
pub(super) use workspace::{prepare_prerequisite_workspace, prepare_task_workspace};

pub(super) struct VerificationPlan {
    pub(super) commands: Vec<String>,
    pub(super) application_owned: BTreeSet<String>,
}

pub(super) fn plan_commands(
    dir: &Path,
    reported: &[String],
    task_gates: &[String],
    integration_gates: &[String],
) -> anyhow::Result<VerificationPlan> {
    let plan = requirements::commands_to_run(dir, reported, task_gates, integration_gates)?;
    Ok(VerificationPlan {
        commands: plan.commands,
        application_owned: plan.application_owned,
    })
}

pub(super) fn confirmed_app_owned_commands(
    dir: &Path,
    task_gates: &[String],
    integration_gates: &[String],
) -> anyhow::Result<Vec<String>> {
    requirements::confirmed_app_owned_commands(dir, task_gates, integration_gates)
}

mod prepare;
pub(in crate::core::implementation) use prepare::is_direct_test_forwarder;
pub(super) use prepare::prepare_verified;
pub(super) use prepare::validate_direction_checklist_evidence;
pub(in crate::core::implementation) use prepare::{
    arm_explicit_deadline_resume, arm_explicit_local_verification_resume,
};

pub(super) fn clear_known_test_failure(dir: &Path) {
    prepare::clear_known_test_failure(dir);
}
