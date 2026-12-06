//! The final plan gate is an operator action after independent review.
use super::native::evidence::{self, Evidence};
use super::*;
use crate::core::{
    executable_workflow::{PlanningBinding, PlanningStage, PlanningTemplate, ReviewedPlan},
    lifecycle::PlanSnapshotV1,
    planning_work::Work,
};
mod journal;
pub(super) use journal::exact_operator_receipt;

fn reviewed<'a>(
    events: &'a [ObservedEvent],
    node: &str,
) -> anyhow::Result<(&'a str, &'a ReviewedPlan)> {
    events
        .iter()
        .find_map(|e| match &e.transition {
            Transition::PlanReviewed {
                node: id,
                subject,
                evidence,
            } if id == node => Some((subject.as_str(), evidence)),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("missing observed plan review"))
}

pub(crate) fn operator_approved(
    store: &PlanningStore,
    snapshot: &crate::core::lifecycle::PlanSnapshotV1,
) -> anyhow::Result<bool> {
    let Some(reference) = snapshot.original_goal_ref.strip_prefix("task_intent:") else {
        return Ok(true);
    };
    let task = Uuid::parse_str(
        reference
            .strip_suffix("#original_goal")
            .ok_or_else(|| anyhow::anyhow!("invalid task intent reference"))?,
    )?;
    let root = crate::core::planning_work::load_one(store, task)?;
    let Some(binding) = root.planning_workflow.as_ref() else {
        return Ok(false);
    };
    if !current_selection(store, &root, binding, snapshot)? {
        return Ok(false);
    }
    let run = binding.approved_plan_run();
    let key = DefinitionKey {
        task_intent: task,
        phase: SourceFile::Planning,
        version: run.version,
    };
    let events = WorkflowJournal::open(store, key, run.execution)?.read()?;
    Ok(exact_operator_receipt(store, key, snapshot, &events)?.is_some())
}

pub(super) fn current_selection(
    store: &PlanningStore,
    root: &Work,
    binding: &PlanningBinding,
    snapshot: &PlanSnapshotV1,
) -> anyhow::Result<bool> {
    Ok(binding.template == PlanningTemplate::Feature
        && matches!(
            binding.stage,
            PlanningStage::PlanApproved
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
        && root.feature_uid.as_ref() == Some(&snapshot.feature_uid)
        && root.task_intent_archived_at_ms.is_none()
        && !crate::persistence::cancelled_work::load(store)?
            .contains(&crate::persistence::cancelled_work::planning_id(&root.uid))
        && root.git_intents.get("root").is_some_and(|i| {
            i.validate().is_ok()
                && Some(&i.approval_revision) == binding.git_intent_revision.as_ref()
        }))
}

pub(super) fn current_contract(
    store: &PlanningStore,
    snapshot: &crate::core::lifecycle::PlanSnapshotV1,
) -> anyhow::Result<String> {
    use sha2::{Digest, Sha256};
    let document = crate::artifacts::product_docs::current_document(
        store,
        &format!("feature:{}", snapshot.feature_id),
    )?
    .ok_or_else(|| anyhow::anyhow!("approved Feature document is unavailable"))?;
    let contract = crate::core::workflow::feature_contract(&document);
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(contract.as_bytes())) == snapshot.approval_contract_sha256,
        "selected plan text has changed since review"
    );
    Ok(contract)
}

pub fn presentation(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    subject: &str,
) -> anyhow::Result<String> {
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let evidence = events
        .iter()
        .find_map(|e| match &e.transition {
            Transition::PlanReviewed { evidence, .. } if evidence.sha256 == subject => {
                Some(evidence)
            }
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("unknown reviewed plan"))?;
    let snapshot = crate::core::lifecycle::plan_snapshot::load_persisted(
        store,
        &evidence.snapshot.to_string(),
    )?
    .ok_or_else(|| anyhow::anyhow!("reviewed snapshot is unavailable"))?;
    anyhow::ensure!(
        snapshot.content_hash == subject,
        "reviewed snapshot changed"
    );
    let contract = current_contract(store, &snapshot)?;
    let selected = contract
        .lines()
        .skip_while(|line| *line != "## Selected Plan")
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .collect::<Vec<_>>()
        .join("\n");
    let mut text = snapshot.feature_id.clone();
    let requirements = snapshot
        .requirements
        .iter()
        .map(|r| format!("{} — {}", r.text, r.rationale))
        .collect::<Vec<_>>()
        .join("\n");
    for (heading, content) in [
        ("Original request", snapshot.original_goal),
        ("Selected implementation plan", selected),
        ("Intent", snapshot.intent),
        ("Current behavior", snapshot.current_state),
        ("Desired behavior", snapshot.target_behavior),
        ("Scope", snapshot.scope.join("\n")),
        ("Out of scope", snapshot.non_goals.join("\n")),
        ("Affected product areas", snapshot.architecture),
        ("Requirements", requirements),
        ("Decisions and assumptions", snapshot.decisions),
        (
            "Acceptance criteria",
            snapshot.acceptance_criteria.join("\n"),
        ),
        ("Dependencies", snapshot.dependencies.join("\n")),
        ("Risks", snapshot.risks.join("\n")),
        (
            "Security constraints",
            snapshot.security_constraints.join("\n"),
        ),
        ("Test strategy", snapshot.test_strategy),
        ("Deployment notes", snapshot.deployment_notes),
        ("Open questions", snapshot.open_questions.join("\n")),
        (
            "Deferred assumptions",
            snapshot.deferred_assumptions.join("\n"),
        ),
    ] {
        if !content.is_empty() {
            text.push_str(&format!("\n\n{heading}\n{content}"));
        }
    }
    Ok(text)
}

pub fn approve(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    subject: &str,
) -> anyhow::Result<()> {
    let revision = store.revision()?;
    anyhow::ensure!(key.phase == SourceFile::Planning, "expected planning phase");
    let uid = key.task_intent.to_string();
    let root = crate::core::planning_work::load_one(store, key.task_intent)?;
    let binding = root
        .planning_workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing current workflow"))?;
    anyhow::ensure!(
        binding.git_intent_revision.is_some()
            && super::planning_git_intent(store, &root, binding)?.is_some(),
        "missing assigned Git intent"
    );
    anyhow::ensure!(root.task_intent_archived_at_ms.is_none() &&
        !crate::persistence::cancelled_work::load(store)?.contains(&crate::persistence::cancelled_work::planning_id(&uid)) &&
        root.planning_workflow.as_ref().is_some_and(|b| b.template == crate::core::executable_workflow::PlanningTemplate::Feature
            && b.phase_run(key.task_intent, SourceFile::Planning) == (key, execution)
            && matches!(&b.stage, crate::core::executable_workflow::PlanningStage::AwaitingPlanApproval { node: n, subject: s } if n == node && s == subject)),
        "the assigned task is no longer waiting for this approval");
    let definition = StoredDefinition::load(store, key)?;
    let graph = &definition.graph;
    graph
        .validate_phase_contract(SourceFile::Planning)
        .map_err(anyhow::Error::msg)?;
    let approval = graph
        .nodes()
        .iter()
        .find(|n| n.node_id == node && n.node_type == NodeType::Approval)
        .ok_or_else(|| anyhow::anyhow!("missing plan approval gate"))?;
    let reviewer = approval.arguments["subject"]["node"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing review node"))?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let view = ExecutionView::replay(graph, execution, &events).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        view.control.allows_dispatch()
            && view.waiting_for.get(node).map(String::as_str) == Some(subject),
        "plan is no longer awaiting approval"
    );
    let (original, recorded) = reviewed(&events, reviewer)?;
    anyhow::ensure!(
        recorded.sha256 == subject
            && matches!(evidence::current(store, key, execution, reviewer, original)?, Evidence::Approved(current) if &current == recorded),
        "the reviewed plan or its authorization has changed"
    );
    let when = chrono::Utc::now();
    let receipt = crate::core::lifecycle::GateReceipt {
        receipt_uid: Uuid::new_v4().to_string(),
        subject_uid: recorded.snapshot.to_string(),
        subject_sha256: subject.into(),
        actor: crate::core::lifecycle::GateActor::User,
        decision: crate::core::lifecycle::GateDecision::Approved,
        recorded_at_unix_ms: when.timestamp_millis().try_into()?,
        evidence_refs: vec![
            "policy:feature-plan-approval/v1".into(),
            format!("task_intent:{}", key.task_intent),
            format!("workflow:{execution}"),
            format!("independent_review:{}", recorded.independent_review),
            format!("user_confirmation:{}", recorded.user_confirmation),
        ],
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: None,
        author_run_id: None,
        reviewer_session_id: None,
        author_session_id: None,
    };
    let event = ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: graph.digest().into(),
        sequence: events.len() as u64 + 1,
        observed_at: when,
        transition: Transition::PlanApprovalRecorded {
            node: node.into(),
            subject: subject.into(),
            receipt: Box::new(receipt),
        },
    };
    store.with_consistent_read(|| {
        anyhow::ensure!(
            store.revision()? == revision,
            "the project changed while approving the plan"
        );
        journal.append(event)?;
        Ok(())
    })
}
