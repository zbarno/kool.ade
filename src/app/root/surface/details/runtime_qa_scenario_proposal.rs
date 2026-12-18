use crate::{app::session::Project, ui::task_detail::RuntimeQaScenarioProposal};
mod correction_eligibility;

#[derive(Default)]
pub(in crate::app::root::surface) struct RetryEligibility {
    infrastructure: bool,
    incomplete_report: bool,
}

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
    let incomplete_report_revision =
        incomplete_report_revision_available(project, &task, request, execution);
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
        Some(execution),
        RetryEligibility {
            infrastructure: execution.has_blocked_infrastructure_report()
                || execution.has_dispatched_block_without_report(),
            incomplete_report: incomplete_report_revision,
        },
        false,
    )?;
    proposal.qa_correction_available = correction_eligibility::implementation_correction_available(
        project, ticket, &task, request, execution, &proposal,
    );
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
    execution: Option<&crate::core::lifecycle::QaExecutionStateV1>,
    retry: RetryEligibility,
    active_workflow_worker: bool,
) -> Option<RuntimeQaScenarioProposal> {
    request.require_runnable().ok()?;
    let store = crate::runtime_qa::RuntimeQaStore::new(
        crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
            project.state.planning_store.project_id,
        )
        .ok()?,
    );
    let proposal = store.load_scenario_proposal(request).ok();
    let running = proposal.as_ref().is_some_and(|proposal| {
        let approval_matches = store
            .load_approved_scenario_proposal(request, proposal.task_revision)
            .is_ok_and(|approved| {
                approved.proposal_sha256.as_deref() == proposal.proposal_sha256().ok().as_deref()
                    && approved.task_revision == Some(proposal.task_revision)
            });
        is_approved_active_workflow_worker(active_workflow_worker, approval_matches)
            || execution.is_some_and(|execution| {
                is_same_running_dispatch(
                    execution.status == crate::core::lifecycle::QaExecutionStatusV1::Running,
                    execution.dispatch_task_revision,
                    proposal.task_revision,
                    revision,
                    approval_matches,
                )
            })
    });
    let stale = !running
        && proposal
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
            .map(|evidence| evidence.disclosure_items())
            .unwrap_or_default(),
        operator_observations,
        infrastructure_retry: retry.infrastructure,
        incomplete_report_revision: retry.incomplete_report,
        qa_correction_available: false,
        synthesis_status:
            crate::app::root::tick::activity::runtime_qa::scenario_status::for_request(
                project, request,
            ),
        running,
        approved: approved.is_some(),
        approved_execution_target: approved.map(|approved| approved.execution_target),
        computer_qa_available: request.relevant_platforms
            == [crate::runtime_qa::QaPlatform::LinuxDesktop],
        stale,
    })
}

fn incomplete_report_revision_available(
    project: &crate::app::session::Project,
    task: &crate::core::lifecycle::TaskRecord,
    request: &crate::runtime_qa::QaRunRequestV1,
    execution: &crate::core::lifecycle::QaExecutionStateV1,
) -> bool {
    if !execution.has_blocked_incomplete_report()
        || request.mode != crate::runtime_qa::QaRunMode::Production
        || request.relevant_platforms != [crate::runtime_qa::QaPlatform::LinuxDesktop]
        || request.workflow_subject.is_some()
    {
        return false;
    }
    let Ok(root) = crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
        project.state.planning_store.project_id,
    ) else {
        return false;
    };
    let store = crate::runtime_qa::RuntimeQaStore::new(root);
    let Ok(proposal) = store.load_scenario_proposal(request) else {
        return false;
    };
    let Ok(approved) = store.load_approved_scenario_proposal(request, proposal.task_revision)
    else {
        return false;
    };
    crate::app::root::tick::activity::runtime_qa::revision_window_is_current(
        execution.dispatch_task_revision,
        proposal.task_revision,
        task.revision,
    ) && proposal
        .proposal_sha256()
        .is_ok_and(|digest| approved.proposal_sha256.as_deref() == Some(digest.as_str()))
        && approved.task_revision == Some(proposal.task_revision)
}

fn is_same_running_dispatch(
    running: bool,
    dispatch_revision: Option<u64>,
    proposal_revision: u64,
    current_revision: u64,
    approval_matches: bool,
) -> bool {
    running
        && dispatch_revision == Some(proposal_revision)
        && proposal_revision.checked_add(1) == Some(current_revision)
        && approval_matches
}

fn is_approved_active_workflow_worker(active_worker: bool, approval_matches: bool) -> bool {
    active_worker && approval_matches
}

#[cfg(test)]
mod tests {
    use super::{is_approved_active_workflow_worker, is_same_running_dispatch};

    #[test]
    fn recognizes_only_exact_running_dispatch_after_its_revision_advance() {
        assert!(is_same_running_dispatch(true, Some(8), 8, 9, true));
        assert!(!is_same_running_dispatch(false, Some(8), 8, 9, true));
        assert!(!is_same_running_dispatch(true, Some(7), 8, 9, true));
        assert!(!is_same_running_dispatch(true, Some(8), 8, 10, true));
        assert!(!is_same_running_dispatch(true, Some(8), 8, 9, false));
    }

    #[test]
    fn recognizes_active_workflow_worker_only_for_its_approved_proposal() {
        assert!(is_approved_active_workflow_worker(true, true));
        assert!(!is_approved_active_workflow_worker(false, true));
        assert!(!is_approved_active_workflow_worker(true, false));
    }
}
