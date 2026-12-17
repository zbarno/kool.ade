mod incomplete_revision;
mod input;
mod prepare_fixture;
#[cfg(test)]
#[path = "runtime_qa_scenarios/recovery_tests.rs"]
mod recovery_tests;
use super::{KooladeApp, Screen};
use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, LifecycleStore};
use input::request_for_ticket;

impl KooladeApp {
    pub(super) fn revise_runtime_qa_scenarios(
        &mut self,
        ticket: &str,
        revision: u64,
        digest: &str,
        feedback: String,
    ) {
        let Screen::Connected(project) = &self.screen else {
            return;
        };
        let result = (|| {
            let (request, current_revision, _, _, _, root) = request_for_ticket(project, ticket)?;
            let store = crate::runtime_qa::RuntimeQaStore::new(root);
            let proposal = store.load_scenario_proposal(&request)?;
            let task = LifecycleStore::new(&project.state.planning_store)
                .load_task(&request.parent_task_uid)
                .map_err(|error| error.to_string())?;
            let state = task.qa_execution.as_ref().ok_or("Missing QA state")?;
            let mut _reportless_run_lock = None;
            let mut revision_feedback = feedback;
            if state.has_blocked_incomplete_report() {
                revision_feedback = incomplete_revision::feedback(
                    &store,
                    &task,
                    &request,
                    &proposal,
                    revision_feedback,
                )?;
            } else if state.has_blocked_infrastructure_report() {
                use sha2::Digest as _;
                let (saved, _, evidence, report) = store.load_current_run(&request.qa_run_id)?;
                let report_hash = format!(
                    "{:x}",
                    sha2::Sha256::digest(
                        serde_json::to_vec(&report).map_err(|error| error.to_string())?
                    )
                );
                if saved != request
                    || report.outcome != crate::runtime_qa::QaOutcome::InfrastructureBlocked
                    || state.dispatch_task_revision != Some(proposal.task_revision)
                    || state.result_sha256.as_ref() != Some(&report_hash)
                    || state.evidence_manifest_sha256.as_ref() != Some(&evidence.sha256()?)
                {
                    return Err(
                        "The recorded infrastructure failure no longer matches this attempt."
                            .into(),
                    );
                }
            } else if state.has_dispatched_block_without_report() {
                _reportless_run_lock = Some(
                    crate::app::root::tick::activity::runtime_qa::acquire_reportless_run_lock(
                        store.root(),
                        &request.qa_run_id,
                    )?,
                );
                let current_task = LifecycleStore::new(&project.state.planning_store)
                    .load_task(&request.parent_task_uid)
                    .map_err(|error| error.to_string())?;
                let current_state = current_task
                    .qa_execution
                    .as_ref()
                    .ok_or("Missing QA state")?;
                if current_task.revision != task.revision
                    || current_state.request.as_ref() != Some(&request)
                    || !current_state.has_dispatched_block_without_report()
                {
                    return Err("The dispatched Runtime QA request changed before recovery.".into());
                }
                let approved =
                    store.load_approved_scenario_proposal(&request, proposal.task_revision)?;
                if current_state.dispatch_task_revision != Some(proposal.task_revision)
                    || approved.proposal_sha256.as_deref() != Some(digest)
                    || approved.task_revision != Some(proposal.task_revision)
                {
                    return Err(
                        "The dispatched failure no longer matches its approved scenario proposal."
                            .into(),
                    );
                }
            } else {
                store.ensure_scenarios_unapproved(&request)?;
                if proposal.task_revision != revision {
                    return Err(
                        "The scenario proposal changed. Reopen the task before requesting changes."
                            .into(),
                    );
                }
            }
            if current_revision != revision || proposal.proposal_sha256()? != digest {
                return Err(
                    "The scenario proposal changed. Reopen the task before requesting changes."
                        .to_owned(),
                );
            }
            crate::app::root::tick::activity::runtime_qa::request_scenario_revision(
                project,
                &request,
                revision,
                digest,
                revision_feedback,
            )?;
            Ok(())
        })();
        match result {
            Ok(()) => self.generate_runtime_qa_scenarios(ticket, 0, "", String::new()),
            Err(error) => self.toasts.warning(error),
        }
    }

    pub(super) fn generate_runtime_qa_scenarios(
        &mut self,
        ticket: &str,
        expected_revision: u64,
        expected_run_id: &str,
        observations: String,
    ) {
        let prepared = match &self.screen {
            Screen::Connected(project) => request_for_ticket(project, ticket),
            Screen::Welcome => {
                Err("Connect a project before generating runtime QA scenarios.".into())
            }
        };
        let (request, task_revision, source_evidence, workspace_uid, repo_root, store_root) =
            match prepared {
                Ok(value) => value,
                Err(error) => {
                    self.toasts.warning(error);
                    return;
                }
            };
        if !observations.trim().is_empty() && expected_run_id.is_empty() {
            self.toasts
                .warning("Scenario observations require the displayed Runtime QA request.");
            return;
        }
        if !expected_run_id.is_empty()
            && (task_revision != expected_revision || request.qa_run_id != expected_run_id)
        {
            self.toasts.warning("The displayed Runtime QA request changed. Reload Task Details before generating scenarios.");
            return;
        }
        if let Err(error) = crate::app::root::tick::activity::runtime_qa::validate_request_fresh(
            match &self.screen {
                Screen::Connected(project) => project,
                Screen::Welcome => return,
            },
            &request.parent_task_uid,
            &request,
        ) {
            self.toasts.warning(error);
            return;
        }
        let Screen::Connected(project) = &mut self.screen else {
            return;
        };
        if project.activity.runtime_qa_scenario_synthesis.is_some() {
            self.toasts
                .warning("A runtime QA scenario proposal is already being generated.");
            return;
        }
        if crate::runtime_qa::RuntimeQaStore::new(&store_root)
            .load_scenario_proposal(&request)
            .is_ok()
        {
            self.toasts
                .warning("A scenario proposal already exists for this immutable QA request.");
            return;
        }
        let observation = observations.trim();
        let (task_revision, source_evidence) = if !observation.is_empty()
            && request.workflow_subject.is_none()
        {
            let lifecycle = LifecycleStore::new(&project.state.planning_store);
            let event = crate::core::lifecycle::TaskEvent::RuntimeQaScenarioObservationsProvided {
                request_id: request.qa_run_id.clone(),
                observations: observation.to_owned(),
            };
            if let Err(error) = lifecycle.apply_task_event(
                &request.parent_task_uid,
                task_revision,
                &crate::app::root::tick::activity::runtime_qa::event_uid(
                    &request.parent_task_uid,
                    task_revision,
                    "runtime-qa-scenario-observations",
                ),
                event,
            ) {
                self.toasts.warning(error.to_string());
                return;
            }
            let (updated_request, updated_revision, updated_evidence, _, _, _) =
                match request_for_ticket(project, ticket) {
                    Ok(value) => value,
                    Err(error) => {
                        self.toasts.warning(error);
                        return;
                    }
                };
            if updated_request != request || task_revision.checked_add(1) != Some(updated_revision)
            {
                self.toasts.warning(
                    "The persisted observations changed the task revision or immutable QA request unexpectedly.",
                );
                return;
            }
            (updated_revision, updated_evidence)
        } else {
            (task_revision, source_evidence)
        };
        let harness = crate::app::root::configured_harness_for_project_task(
            &mut self.task_harness,
            Some(crate::persistence::harness_settings::QA),
            &project.state.harness_routes.routes,
            &Default::default(),
        );
        let task_uid = request.parent_task_uid.clone();
        project.activity.runtime_qa_scenario_synthesis = Some(
            crate::runtime_qa::scenario_synthesis::ScenarioSynthesisHandle::start(
                request,
                task_revision,
                source_evidence,
                workspace_uid,
                repo_root,
                harness,
            ),
        );
        project
            .activity
            .runtime_qa_scenario_status
            .remove(&task_uid);
        self.toasts.success("Generating a runtime QA scenario proposal from the approved criteria and finished build evidence.");
    }

    pub(super) fn approve_runtime_qa_scenarios(
        &mut self,
        ticket: &str,
        expected_revision: u64,
        expected_proposal_sha256: &str,
    ) {
        let result = match &self.screen {
            Screen::Connected(project) => approve(
                project,
                ticket,
                expected_revision,
                expected_proposal_sha256,
                crate::runtime_qa::QaExecutionTargetV1::IsolatedContainer,
            ),
            Screen::Welcome => {
                Err("Connect a project before approving runtime QA scenarios.".into())
            }
        };
        match result {
            Ok(()) => self.toasts.success("Approved the exact runtime QA scenario proposal. The dispatcher will revalidate it before any QA run."),
            Err(error) => self.toasts.warning(error),
        }
    }

    pub(super) fn approve_runtime_qa_computer_scenarios(
        &mut self,
        ticket: &str,
        expected_revision: u64,
        expected_proposal_sha256: &str,
    ) {
        let result = match &self.screen {
            Screen::Connected(project) => approve(
                project,
                ticket,
                expected_revision,
                expected_proposal_sha256,
                crate::runtime_qa::QaExecutionTargetV1::ComputerUseGuest,
            ),
            Screen::Welcome => {
                Err("Connect a project before approving Computer QA scenarios.".into())
            }
        };
        match result {
            Ok(()) => self.toasts.success("Approved the exact scenarios and task build for Computer QA. The dispatcher will request separate Human consent before starting a disposable guest."),
            Err(error) => self.toasts.warning(error),
        }
    }
}

fn approve(
    project: &crate::app::session::Project,
    ticket: &str,
    expected_revision: u64,
    expected_proposal_sha256: &str,
    execution_target: crate::runtime_qa::QaExecutionTargetV1,
) -> Result<(), String> {
    let (request, task_revision, source_evidence, _, _, store_root) =
        request_for_ticket(project, ticket)?;
    crate::app::root::tick::activity::runtime_qa::validate_request_fresh(
        project,
        &request.parent_task_uid,
        &request,
    )?;
    if task_revision != expected_revision {
        return Err("The task changed since these scenarios were shown; reload the proposal before approving.".into());
    }
    let store = crate::runtime_qa::RuntimeQaStore::new(store_root);
    let proposal = store.load_scenario_proposal(&request)?;
    proposal.validate_source_evidence(&source_evidence)?;
    let proposal_sha256 = proposal.proposal_sha256()?;
    if proposal_sha256 != expected_proposal_sha256 || proposal.task_revision != expected_revision {
        return Err("This scenario proposal is stale or its exact hash does not match the displayed proposal.".into());
    }
    if let Ok(existing) = store.load_approved_scenario_proposal(&request, expected_revision) {
        return if existing.execution_target == execution_target {
            Ok(())
        } else {
            Err("Runtime QA target was already approved; create a fresh reviewed request to change it.".into())
        };
    }
    let receipt_uid = uuid::Uuid::new_v5(
        &uuid::Uuid::parse_str(&request.parent_task_uid).map_err(|error| error.to_string())?,
        format!("runtime-qa-scenario-approval:v2:{expected_revision}:{proposal_sha256}:{execution_target:?}").as_bytes(),
    )
    .hyphenated()
    .to_string();
    let mut evidence_refs = vec![
        format!("runtime-qa:{}/approved-scenarios", request.qa_run_id),
        format!(
            "runtime-qa:{}/proposal:{proposal_sha256}:task-revision:{expected_revision}",
            request.qa_run_id
        ),
    ];
    if execution_target == crate::runtime_qa::QaExecutionTargetV1::ComputerUseGuest {
        evidence_refs.push(format!(
            "runtime-qa:{}/execution-target:computer-use-guest",
            request.qa_run_id
        ));
    }
    let approval = GateReceipt {
        receipt_uid,
        subject_uid: request.parent_task_uid.clone(),
        subject_sha256: proposal.scenario_sha256.clone(),
        actor: GateActor::User,
        decision: GateDecision::Approved,
        recorded_at_unix_ms: now_ms(),
        evidence_refs,
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: None,
        author_run_id: None,
        reviewer_session_id: None,
        author_session_id: None,
    };
    approval.validate()?;
    store.approve_scenario_proposal_for_target(
        &request,
        &proposal,
        expected_revision,
        execution_target,
        &approval,
    )
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(1)
}
