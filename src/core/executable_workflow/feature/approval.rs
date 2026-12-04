//! The final plan gate is an operator action after independent review.
use super::native::evidence::{self, Evidence};
use super::*;
use crate::core::executable_workflow::ReviewedPlan;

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
    let Some(binding) = root.planning_workflow else {
        return Ok(false);
    };
    if binding.template != crate::core::executable_workflow::PlanningTemplate::Feature
        || !matches!(
            binding.stage,
            crate::core::executable_workflow::PlanningStage::PlanApproved
                | crate::core::executable_workflow::PlanningStage::ImplementationPlanned
                | crate::core::executable_workflow::PlanningStage::WorkspacePrepared
                | crate::core::executable_workflow::PlanningStage::Decomposing
                | crate::core::executable_workflow::PlanningStage::TasksGenerated
                | crate::core::executable_workflow::PlanningStage::ImplementingTasks
                | crate::core::executable_workflow::PlanningStage::WorkIntegrated
                | crate::core::executable_workflow::PlanningStage::WorkValidated
                | crate::core::executable_workflow::PlanningStage::WorkReviewed
                | crate::core::executable_workflow::PlanningStage::RuntimeQaRecipeAttention { .. }
                | crate::core::executable_workflow::PlanningStage::AwaitingPublication { .. }
                | crate::core::executable_workflow::PlanningStage::PublicationPending { .. }
                | crate::core::executable_workflow::PlanningStage::PullRequestOpened { .. }
                | crate::core::executable_workflow::PlanningStage::SpecificationReconciled
                | crate::core::executable_workflow::PlanningStage::AwaitingChildCompletion { .. }
                | crate::core::executable_workflow::PlanningStage::SpecificationFindings { .. }
                | crate::core::executable_workflow::PlanningStage::RuntimeQaReported { .. }
                | crate::core::executable_workflow::PlanningStage::RuntimeQaArtifactsReady
                | crate::core::executable_workflow::PlanningStage::AwaitingRuntimeQa
                | crate::core::executable_workflow::PlanningStage::ReviewFindings
                | crate::core::executable_workflow::PlanningStage::AwaitingRepairRoute { .. }
                | crate::core::executable_workflow::PlanningStage::ValidationRepairPending
                | crate::core::executable_workflow::PlanningStage::ValidationFailed
        )
        || root.feature_uid.as_ref() != Some(&snapshot.feature_uid)
        || root.task_intent_archived_at_ms.is_some()
        || crate::persistence::cancelled_work::load(store)?
            .contains(&crate::persistence::cancelled_work::planning_id(&root.uid))
        || !root.git_intents.get("root").is_some_and(|i| {
            i.validate().is_ok()
                && Some(&i.approval_revision) == binding.git_intent_revision.as_ref()
        })
    {
        return Ok(false);
    }
    let execution = binding.execution;
    let key = DefinitionKey {
        task_intent: task,
        phase: SourceFile::Planning,
        version: std::num::NonZeroU32::MIN,
    };
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let Some(user) =
        crate::core::lifecycle::plan_snapshot::user_confirmation_receipt(store, snapshot)?
    else {
        return Ok(false);
    };
    let Some(reviewer) =
        crate::core::lifecycle::plan_snapshot::plan_review_receipt(store, snapshot)?
    else {
        return Ok(false);
    };
    let verified_review = events.iter().any(|e| matches!(&e.transition,
        Transition::PlanReviewed {evidence, ..} if evidence.sha256 == snapshot.content_hash && evidence.snapshot.to_string() == snapshot.uid
        && evidence.user_confirmation.to_string() == user.receipt_uid && evidence.independent_review.to_string() == reviewer.receipt_uid));
    Ok(verified_review && matches!(events.last().map(|e| &e.transition), Some(Transition::Completed))
        && events.iter().any(|e| matches!(&e.transition, Transition::PlanApprovalRecorded { subject, receipt, .. } if subject == &snapshot.content_hash && receipt.subject_uid == snapshot.uid && receipt.evidence_refs.contains(&format!("task_intent:{task}")) && receipt.evidence_refs.contains(&format!("independent_review:{}", reviewer.receipt_uid)))))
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
    anyhow::ensure!(
        key.phase == SourceFile::Planning && key.version == std::num::NonZeroU32::MIN,
        "unknown plan version"
    );
    let uid = key.task_intent.to_string();
    let root = crate::core::planning_work::load_one(store, key.task_intent)?;
    let intent = root
        .git_intents
        .get("root")
        .ok_or_else(|| anyhow::anyhow!("missing assigned Git intent"))?;
    intent.validate()?;
    anyhow::ensure!(root.task_intent_archived_at_ms.is_none() &&
        !crate::persistence::cancelled_work::load(store)?.contains(&crate::persistence::cancelled_work::planning_id(&uid)) &&
        root.planning_workflow.as_ref().is_some_and(|b| b.template == crate::core::executable_workflow::PlanningTemplate::Feature
            && b.execution == execution && b.git_intent_revision.as_ref() == Some(&intent.approval_revision)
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
