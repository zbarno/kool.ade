use super::{Implementation, Runner};
use crate::harness::{ComputerUseMcpAccessV1, ExecutionMode, PlanningRequest};

mod payload;
use payload::build_role_input;
#[cfg(test)]
use payload::{
    MACHINE_REPAIR_ASSIGNMENT, REPAIR_ASSIGNMENT, evidence_manifest, manager_repair_assignment,
    repair_assignment, repair_worker_role,
};

#[derive(Clone, Copy)]
pub(super) struct DispatchContext<'a> {
    pub attempt: usize,
    pub verification_corrections: usize,
    pub machine_repair_assignment: bool,
    pub force_author_correction: bool,
    pub trusted_continuation_strategy: bool,
    pub latest_decision_uid: Option<&'a str>,
    pub latest_direction: Option<&'a crate::core::planning_work::TaskDecisionRecordV1>,
    pub confirmed_app_owned_gates: &'a [crate::harness::AppOwnedFullSuiteGate],
}

pub(super) fn machine_repair_report(report: &crate::core::implementation::report::Report) -> bool {
    report.status == crate::core::implementation::report::ReportStatus::Blocked
        && report.blocker_disposition
            == crate::core::implementation::report::BlockerDisposition::MachineRepair
}

pub(super) fn build(
    state: &Implementation,
    runner: &Runner,
    prompt: String,
    approved_reference: Option<&str>,
    dispatch: DispatchContext<'_>,
    computer_use: Option<&crate::core::implementation::ComputerUseRunContext>,
) -> anyhow::Result<PlanningRequest> {
    validate_implementation_prompt_size(&prompt)?;
    let prompt_input = build_role_input(state, prompt, approved_reference, dispatch)?;
    let role = prompt_input.role;
    let mut rendered =
        crate::harness::prompt_catalog::render(&prompt_input).map_err(anyhow::Error::msg)?;
    rendered.manifest.confirmed_full_suite_gates = dispatch.confirmed_app_owned_gates.to_vec();
    let computer_use =
        computer_use.and_then(|context| access_for_role(context, state.task_uid.as_deref(), role));
    Ok(PlanningRequest {
        investigation_authorization: None,
        prompt_manifest: Some(rendered.manifest),
        mode: ExecutionMode::Implementation,
        task_id: state
            .task_uid
            .clone()
            .or_else(|| Some(state.ticket.clone())),
        execution_workspace: state
            .workspace_uid
            .as_ref()
            .zip(state.task_uid.as_ref())
            .map(
                |(project_id, task_id)| crate::execution::contract::WorkspaceRef {
                    project_id: project_id.clone(),
                    task_id: task_id.clone(),
                    source_sha: state.base_commit.clone(),
                },
            ),
        destination_sha: runner.destination_sha_for(state)?,
        reasoning_level: "medium".into(),
        telemetry_phase: Some(
            if state.manager_repair_context.is_some() || dispatch.verification_corrections > 0 {
                "repair"
            } else if dispatch.attempt == 1 {
                "implementation"
            } else {
                "repair"
            }
            .into(),
        ),
        repo_root: state.task_repository.clone(),
        runtime_config_source: runner.runtime_config_source.clone(),
        prompt_body: rendered.user,
        system_instructions: rendered.system,
        timeout: runner.remaining()?,
        progress_tx: runner.progress.clone(),
        cancel: runner.cancel.clone(),
        authorization_verifier: runner.authorization_verifier.clone(),
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use,
    })
}

#[cfg(test)]
pub(in crate::core::implementation::verification) fn render_role_request_for_test(
    state: &Implementation,
    prompt: String,
    approved_reference: Option<&str>,
    dispatch: DispatchContext<'_>,
) -> anyhow::Result<String> {
    validate_implementation_prompt_size(&prompt)?;
    let input = build_role_input(state, prompt, approved_reference, dispatch)?;
    Ok(crate::harness::prompt_catalog::render(&input)
        .map_err(anyhow::Error::msg)?
        .user)
}

fn validate_implementation_prompt_size(prompt: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        prompt.len() <= crate::harness::prompt_catalog::MAX_EVIDENCE_BYTES,
        "implementation request exceeds the mandatory prompt evidence limit"
    );
    Ok(())
}

fn access_for_role(
    context: &crate::core::implementation::ComputerUseRunContext,
    task_id: Option<&str>,
    role: crate::harness::prompt_catalog::PromptRole,
) -> Option<std::sync::Arc<ComputerUseMcpAccessV1>> {
    let role_id = match role {
        crate::harness::prompt_catalog::PromptRole::Implementer => "implementer/v1",
        crate::harness::prompt_catalog::PromptRole::RepairWorker => "repair/v1",
        _ => return None,
    };
    let caller = crate::computer_use::mcp::ComputerUseCallerV1 {
        identity: crate::computer_use::ComputerIdentityV1 {
            project_id: context.project_id.clone(),
            task_id: task_id?.to_owned(),
            user_id: context.user_id.clone(),
            session_id: context.session_id.clone(),
        },
        actor: crate::computer_use::ComputerActionActorV1::Agent,
        role_id: role_id.into(),
    };
    ComputerUseMcpAccessV1::new(caller, context.host.clone())
        .ok()
        .map(std::sync::Arc::new)
}

#[cfg(test)]
#[path = "request/tests.rs"]
mod tests;
