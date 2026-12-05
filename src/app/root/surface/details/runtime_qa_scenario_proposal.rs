use crate::{app::session::Project, ui::task_detail::RuntimeQaScenarioProposal};

pub(super) fn for_ticket(project: &Project, ticket: &str) -> Option<RuntimeQaScenarioProposal> {
    let item_uid = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)?
        .identity
        .as_ref()?
        .uid
        .as_str();
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle.task_for_planning_item(item_uid).ok()??;
    if task.phase != crate::core::lifecycle::TaskPhase::AwaitingRuntimeQa {
        return None;
    }
    let request = task.qa_execution.as_ref()?.request.as_ref()?;
    for_request(
        project,
        request,
        task.revision,
        task.qa_execution
            .as_ref()?
            .has_blocked_infrastructure_report(),
    )
}
pub(in crate::app::root::surface) fn for_request(
    project: &Project,
    request: &crate::runtime_qa::QaRunRequestV1,
    revision: u64,
    infrastructure_retry: bool,
) -> Option<RuntimeQaScenarioProposal> {
    request.require_runnable().ok()?;
    let store = crate::runtime_qa::RuntimeQaStore::new(
        crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
            project.state.planning_store.project_id,
        )
        .ok()?,
    );
    let proposal = store.load_scenario_proposal(request).ok();
    let stale = proposal
        .as_ref()
        .is_some_and(|proposal| proposal.task_revision != revision);
    let approved = store
        .load_approved_scenario_proposal(request, revision)
        .ok();
    let headless_workflow = request.workflow_subject.is_some()
        && request.relevant_platforms == [crate::runtime_qa::QaPlatform::HeadlessService];
    let visual_review = if headless_workflow {
        store
            .latest_applicability_proposal(
                &request.parent_task_uid,
                &request.code_head_sha,
                &request.approved_spec_hash,
            )
            .ok()
            .flatten()
            .filter(|p| {
                p.task_revision == revision
                    && request.target_id.as_ref() == Some(&p.assessment.target_id)
                    && p.assessment
                        .evidence_refs
                        .contains(&format!("workflow-qa-request:{}", request.qa_run_id))
            })
            .and_then(|p| Some((p.proposal_sha256().ok()?, p.assessment.reason)))
    } else {
        None
    };
    Some(RuntimeQaScenarioProposal {
        headless_workflow,
        #[cfg(target_os = "linux")]
        visual_decision_recorded: headless_workflow
            && crate::app::root::tick::activity::runtime_qa::workflow_applicability::decision(
                &store, request,
            )
            .is_ok_and(|d| d.is_some()),
        #[cfg(not(target_os = "linux"))]
        visual_decision_recorded: false,
        visual_review,
        task_revision: revision,
        proposal_sha256: proposal
            .as_ref()
            .and_then(|proposal| proposal.proposal_sha256().ok()),
        scenarios: proposal.map_or_else(Vec::new, |proposal| proposal.scenarios),
        infrastructure_retry,
        approved: approved.is_some(),
        approved_execution_target: approved.map(|approved| approved.execution_target),
        computer_qa_available: request.relevant_platforms
            == [crate::runtime_qa::QaPlatform::LinuxDesktop],
        stale,
    })
}
