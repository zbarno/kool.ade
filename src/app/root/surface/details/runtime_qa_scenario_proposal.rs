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
    let execution = task.qa_execution.as_ref()?;
    let request = execution.request.as_ref()?;
    let no_fixture_target =
        crate::project_runtime::ProjectRuntimeStore::new(&project.state.planning_store)
            .load_manifest()
            .ok()
            .flatten()
            .is_some_and(|manifest| {
                request.target_id.as_ref().is_some_and(|target_id| {
                    manifest.is_active_target(
                        request.planning_item_uid.as_deref().unwrap_or_default(),
                        target_id,
                    ) && manifest.candidate_targets.iter().any(|target| {
                        target.target_id == *target_id
                            && Some(target.owning_task_id.as_str())
                                == request.planning_item_uid.as_deref()
                            && target.fixture_ref.is_none()
                            && target.app_surface
                                == crate::project_runtime::AppSurface::LinuxDesktop
                    })
                })
            });
    let mut proposal = for_request(
        project,
        request,
        task.revision,
        execution.has_blocked_infrastructure_report()
            || execution.has_dispatched_block_without_report(),
    )?;
    proposal.prepare_empty_desktop_fixture = execution.status
        == crate::core::lifecycle::QaExecutionStatusV1::Pending
        && execution.dispatch_task_revision.is_none()
        && request.workflow_subject.is_none()
        && request.relevant_platforms == [crate::runtime_qa::QaPlatform::LinuxDesktop]
        && request.test_data_fixture_ref.is_none()
        && no_fixture_target
        && task.code_review.as_ref().is_some_and(|review| {
            review.decision == crate::core::lifecycle::GateDecision::Approved
        })
        && proposal.proposal_sha256.is_none()
        && !proposal.approved;
    Some(proposal)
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
    let operator_observations = if request.workflow_subject.is_none() {
        crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
            .load_task(&request.parent_task_uid)
            .ok()
            .and_then(|task| task.qa_execution)
            .and_then(|qa| qa.scenario_observations)
            .filter(|note| {
                note.request_id == request.qa_run_id
                    && note.task_revision.checked_add(1) == Some(revision)
            })
            .map(|note| note.text)
    } else {
        None
    };
    Some(RuntimeQaScenarioProposal {
        prepare_empty_desktop_fixture: false,
        qa_run_id: request.qa_run_id.clone(),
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
        scenarios: proposal
            .as_ref()
            .map_or_else(Vec::new, |proposal| proposal.scenarios.clone()),
        supplemental_evidence: proposal
            .as_ref()
            .and_then(|proposal| proposal.source_evidence.as_ref())
            .and_then(|evidence| evidence.approved_requirement_context.as_ref())
            .map(|context| vec![context.content.clone()])
            .unwrap_or_default(),
        operator_observations,
        infrastructure_retry,
        synthesis_status:
            crate::app::root::tick::activity::runtime_qa::scenario_status::for_request(
                project, request,
            ),
        approved: approved.is_some(),
        approved_execution_target: approved.map(|approved| approved.execution_target),
        computer_qa_available: request.relevant_platforms
            == [crate::runtime_qa::QaPlatform::LinuxDesktop],
        stale,
    })
}
