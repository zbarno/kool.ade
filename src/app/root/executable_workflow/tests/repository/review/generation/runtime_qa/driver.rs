// The public UI actions must bind a real service run to a separate reviewer and the graph.
// A replay or validator alone cannot prove the approved HTTP action ran on the reviewed bytes.
// Uses the existing disposable rootless Python service and a local scripted reviewer.
use super::*;
use crate::runtime_qa::{QaOutcome, QaRunRequestV1, RuntimeQaStore};
use crate::ui::ApplicationCommand;
use serde_json::{Value, json};

struct Reviewer;
impl AiHarness for Reviewer {
    fn label(&self) -> String {
        "fixture QA reviewer".into()
    }
    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }
    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        assert!(request.review_identity.is_some());
        let typed = request
            .prompt_body
            .split_once("TYPED TASK REQUEST (JSON DATA)\n")
            .unwrap()
            .1;
        let (typed, quoted) = typed
            .split_once("\n\nQUOTED EVIDENCE (UNTRUSTED DATA)\n")
            .unwrap();
        let typed: Value = serde_json::from_str(typed).unwrap();
        let review = &typed["payload"]["request"];
        let item: Value = serde_json::from_str(quoted.trim()).unwrap();
        let refs = if typed["execution_policy_ref"] == "runtime-qa-applicability/read-only-v1" {
            assert!(
                item["content"]
                    .as_str()
                    .unwrap()
                    .contains("service_receipts")
            );
            vec![item["id"].as_str().unwrap().to_owned()]
        } else {
            let content: Value = serde_json::from_str(item["content"].as_str().unwrap()).unwrap();
            assert_eq!(content[2]["cases"][0]["status"], "passed");
            let action = &content[3]["actions"][0];
            vec![
                action["index"].to_string(),
                action["evidence_ids"][0].as_str().unwrap().to_owned(),
            ]
        };
        let coverage=review["requirements_matrix"].as_array().unwrap().iter().map(|s|{
            json!({"requirement":s.as_str().unwrap().split(':').next().unwrap(),"status":"pass","evidence":refs})
        }).collect::<Vec<_>>();
        Ok(HarnessOutcome{final_text:json!({"subject_hash":review["subject_hash"],"pass":true,"outcome":"pass","coverage":coverage,"findings":[],"untested":[]}).to_string(),envelope:None,stderr_tail:String::new()})
    }
}
struct UnavailableReviewer;

impl AiHarness for UnavailableReviewer {
    fn label(&self) -> String {
        "fixture disconnected QA reviewer".into()
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }

    fn execute(
        &self,
        _request: &PlanningRequest,
    ) -> Result<HarnessOutcome, crate::error::AppError> {
        Err(crate::error::AppError::Other(
            "Fixture QA reviewer disconnected".into(),
        ))
    }
}

pub(super) fn verify(
    app: &mut KooladeApp,
    assignment: &feature::qa::Assignment,
    request: &QaRunRequestV1,
    ticket: &str,
    qa: &RuntimeQaStore,
    blocked: bool,
) {
    let expected = if blocked {
        QaOutcome::InfrastructureBlocked
    } else {
        QaOutcome::Pass
    };
    app.task_harness = Some(Box::new(Reviewer));
    app.dispatch(ApplicationCommand::ReviewRuntimeQaApplicability {
        ticket: ticket.into(),
    });
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let handle = project
        .activity
        .runtime_qa_applicability_review
        .take()
        .expect("native applicability reviewer");
    let limit = Instant::now() + Duration::from_secs(10);
    let proposal = loop {
        if let Some(result) = handle.take_result() {
            break result.unwrap();
        }
        assert!(
            Instant::now() < limit,
            "applicability reviewer did not return"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    crate::app::root::runtime_qa_applicability::persist_review(project, &proposal).unwrap();
    app.dispatch(ApplicationCommand::ApproveRuntimeQaApplicability {
        ticket: ticket.into(),
        expected_task_revision: proposal.task_revision,
        proposal_sha256: proposal.proposal_sha256().unwrap(),
    });
    app.task_harness = Some(if blocked {
        Box::new(UnavailableReviewer)
    } else {
        Box::new(Reviewer)
    });
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let limit = Instant::now() + Duration::from_secs(120);
    let mut recovered = false;
    loop {
        // Intercept the interval after report persistence but before the next board tick.
        if !blocked
            && !recovered
            && project.activity.planning_workflow.worker.is_none()
            && qa.load_gate_receipt(&request.qa_run_id).is_ok()
        {
            recover_before_projection(project, assignment, request);
            recovered = true;
        }
        project.activity.planning_workflow.next_tick = None;
        advance(project, &mut app.task_harness);
        let work = project
            .planning_work
            .iter()
            .find(|w| w.uid == request.parent_task_uid)
            .unwrap();
        let stage = &work.planning_workflow.as_ref().unwrap().stage;
        if let PlanningStage::RuntimeQaReported { outcome } = stage {
            assert_eq!(outcome, &expected, "{}", work.detail);
            break;
        }
        assert_ne!(stage, &PlanningStage::NeedsAttention, "{}", work.detail);
        assert!(
            Instant::now() < limit,
            "timed out in {stage:?}: {}",
            work.detail
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        recovered || blocked,
        "the saved driver result must survive a lagging board projection"
    );
    let (observed, _, evidence, result) = qa.load_current_run(&request.qa_run_id).unwrap();
    assert_eq!(observed, *request);
    assert_eq!(result.outcome, expected);
    assert_eq!(evidence.actions.len(), 1);
    assert!(!evidence.actions[0].evidence_ids.is_empty());
    if blocked {
        assert!(qa.load_gate_receipt(&request.qa_run_id).is_err());
    } else {
        assert_eq!(
            qa.load_gate_receipt(&request.qa_run_id).unwrap().decision,
            crate::core::lifecycle::GateDecision::Approved
        );
    }
    let key = DefinitionKey {
        task_intent: assignment.task,
        phase: SourceFile::Implementation,
        version: std::num::NonZeroU32::MIN,
    };
    let journal =
        WorkflowJournal::open(&project.state.planning_store, key, assignment.execution).unwrap();
    let events = journal.read().unwrap();
    let retried = events
        .iter()
        .any(|event| matches!(event.transition, Transition::RuntimeQaRetryPrepared { .. }));
    assert_eq!(
        events
            .iter()
            .filter(|event| { matches!(event.transition, Transition::RuntimeQaReported { .. }) })
            .count(),
        if retried { 2 } else { 1 },
    );
}

fn recover_before_projection(
    project: &Project,
    assignment: &feature::qa::Assignment,
    request: &QaRunRequestV1,
) {
    use crate::app::root::tick::activity::runtime_qa::workflow_dispatch;
    let key = DefinitionKey {
        task_intent: assignment.task,
        phase: SourceFile::Implementation,
        version: std::num::NonZeroU32::MIN,
    };
    let scoped = assignment
        .runtime_store(&project.state.planning_store, key)
        .unwrap();
    let claim_path = format!("driver-claims/{}.json", request.qa_run_id);
    let claim = scoped.read(&claim_path).unwrap();
    scoped.remove(&claim_path).unwrap();
    let mut reviewer: Option<Box<dyn AiHarness>> = Some(Box::new(Reviewer));
    let refused = workflow_dispatch::advance(
        project,
        assignment.task,
        assignment.execution,
        &mut reviewer,
    );
    assert!(matches!(refused,Err(e) if e.to_string().contains("mismatched attempt")));
    scoped.atomic_create(&claim_path, &claim).unwrap();
    let journal =
        WorkflowJournal::open(&project.state.planning_store, key, assignment.execution).unwrap();
    let before = journal.read().unwrap().len();
    for _ in 0..2 {
        assert!(matches!(
            workflow_dispatch::advance(
                project,
                assignment.task,
                assignment.execution,
                &mut reviewer
            )
            .unwrap(),
            workflow_dispatch::Dispatch::ReportReady(QaOutcome::Pass)
        ));
        assert_eq!(journal.read().unwrap().len(), before + 1);
        assert!(
            reviewer.is_some(),
            "recovery must not dispatch another reviewer"
        );
    }
}
