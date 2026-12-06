//! Exact operator approval of a privately saved workflow replacement proposal.
use super::{
    super::{DefinitionKey, StoredDefinition},
    diff,
    migration::Proposal,
};
use crate::artifacts::planning_store::{PlanningStore, StoreError};
use uuid::Uuid;
#[cfg(target_os = "linux")]
use {
    super::{
        super::{
            ExecutionView, ObservedEvent, PendingImplementationMigration, SourceFile, Transition,
            WorkflowJournal, feature,
        },
        migration::{self, ApprovedMigration},
    },
    crate::core::{
        lifecycle::{GateActor, GateDecision, GateReceipt},
        planning_work::{Work, load_one, record_changes},
    },
    std::path::Path,
};

pub struct RevisionPreview {
    pub version: std::num::NonZeroU32,
    pub execution: Uuid,
    pub subject: String,
    pub revision_reason: Option<String>,
    pub plan_changed: bool,
    pub git_assignment_changed: bool,
    pub changes: diff::Changes,
    pub task_graph_reuse: Option<(String, String)>,
}

pub(crate) fn proposal_path(key: DefinitionKey, execution: Uuid) -> String {
    format!("{}/proposals/{execution}.json", key.directory())
}

pub(super) fn load_proposal(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<Option<Proposal>> {
    let bytes = match store.read(proposal_path(key, execution)) {
        Ok(bytes) => bytes,
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let proposal: Proposal = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        proposal.old_definition == key
            && proposal.old_execution == execution
            && proposal.replacement_definition.task_intent == key.task_intent
            && proposal.replacement_definition.phase == key.phase
            && proposal.replacement_definition.version > key.version,
        "Workflow revision proposal does not match this execution."
    );
    Ok(Some(proposal))
}

pub(crate) fn preview(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<Option<RevisionPreview>> {
    let Some(proposal) = load_proposal(store, key, execution)? else {
        return Ok(None);
    };
    let old = StoredDefinition::load(store, key)?;
    let replacement = StoredDefinition::load_for_execution(store, proposal.replacement_definition)?;
    anyhow::ensure!(
        old.graph.digest() == proposal.old_graph_sha256,
        "The revision source has changed."
    );
    proposal.verify_replacement(&replacement)?;
    let scope = proposal
        .inputs
        .as_ref()
        .and_then(|inputs| inputs.replacement_scope.as_ref());
    let plan_changed = scope.is_some_and(|scope| scope.plan_sha256 != proposal.plan_sha256);
    let git_assignment_changed =
        scope.is_some_and(|scope| scope.git_intent_revision != proposal.git_intent_revision);
    let inputs_changed = proposal
        .inputs
        .as_ref()
        .is_some_and(|inputs| inputs.predecessor_sha256 != inputs.replacement_sha256);
    let mut changes = diff::compare(&old, &replacement);
    if inputs_changed {
        changes
            .affected_prior_nodes
            .extend(old.graph.nodes().iter().map(|node| node.node_id.clone()));
    }
    Ok(Some(RevisionPreview {
        version: proposal.replacement_definition.version,
        execution: proposal.replacement_execution,
        subject: proposal.subject()?,
        revision_reason: replacement
            .origin
            .as_ref()
            .map(|origin| origin.reason.clone()),
        plan_changed,
        git_assignment_changed,
        changes,
        task_graph_reuse: proposal
            .task_graph_reuse
            .map(|mapping| (mapping.node, mapping.artifact_sha256)),
    }))
}

#[cfg(target_os = "linux")]
pub(crate) fn approve(
    store: &PlanningStore,
    repo: &Path,
    key: DefinitionKey,
    execution: Uuid,
    subject: &str,
) -> anyhow::Result<Work> {
    let _guard = crate::core::writer_gate::acquire();
    let expected_revision = store.revision()?;
    let mut work = load_one(store, key.task_intent)?;
    let binding = work
        .planning_workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Workflow is unavailable."))?;
    anyhow::ensure!(
        key.phase == SourceFile::Implementation
            && binding.stage.phase() == key.phase
            && binding.phase_run(key.task_intent, key.phase) == (key, execution)
            && binding.pending_implementation_migration.is_none()
            && work.task_intent_archived_at_ms.is_none()
            && !crate::persistence::cancelled_work::load(store)?
                .contains(&crate::persistence::cancelled_work::planning_id(&work.uid)),
        "The displayed workflow revision is no longer current."
    );
    let proposal = load_proposal(store, key, execution)?
        .ok_or_else(|| anyhow::anyhow!("Workflow revision proposal is unavailable."))?;
    anyhow::ensure!(
        proposal.subject()? == subject,
        "Review the updated revision before approving."
    );
    let inputs = super::replan::inputs(store, key, execution, proposal.settled_sequence)?;
    proposal.verify_inputs(store, inputs.predecessor())?;
    proposal.verify_replacement_scope(
        &inputs.replacement.snapshot.content_hash,
        &inputs.replacement.git_intent.approval_revision,
        &inputs.replacement.sha256()?,
    )?;
    let before = StoredDefinition::load(store, key)?;
    let after = StoredDefinition::load_for_execution(store, proposal.replacement_definition)?;
    anyhow::ensure!(
        before.graph.digest() == proposal.old_graph_sha256,
        "The revision source has changed."
    );
    proposal.verify_replacement(&after)?;
    if proposal.task_graph_reuse.is_some() {
        anyhow::ensure!(
            inputs.predecessor() == &inputs.replacement,
            "The prior task graph cannot be reused after the approved input changes."
        );
        let current_mapping = feature::decomposition::qualify_reuse(
            store,
            repo,
            (key, execution),
            &before,
            &after,
            inputs.predecessor(),
        )?;
        anyhow::ensure!(
            current_mapping == proposal.task_graph_reuse,
            "The task batch no longer qualifies for reuse. Review a fresh revision proposal."
        );
    }

    let mut events = WorkflowJournal::open(store, key, execution)?.read()?;
    anyhow::ensure!(
        events.last().map(|event| event.sequence) == Some(proposal.settled_sequence),
        "The workflow checkpoint changed. Review a fresh revision proposal."
    );
    events.push(fence(&proposal, subject)?);
    ExecutionView::replay(&before.graph, execution, &events).map_err(anyhow::Error::msg)?;
    let path = migration::relative_path(key, execution, subject);
    match store.read(&path) {
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
        Ok(_) => anyhow::bail!("This workflow revision already has a recorded decision."),
    }
    let replacement = proposal.replacement_execution;
    let pending = PendingImplementationMigration {
        version: proposal.replacement_definition.version,
        execution: replacement,
        proposal_sha256: subject.to_owned(),
    };
    let approved = ApprovedMigration {
        proposal,
        approval: GateReceipt {
            receipt_uid: Uuid::new_v4().to_string(),
            subject_uid: replacement.to_string(),
            subject_sha256: subject.to_owned(),
            actor: GateActor::User,
            decision: GateDecision::Approved,
            recorded_at_unix_ms: chrono::Utc::now().timestamp_millis().try_into()?,
            evidence_refs: vec![format!(
                "user-action:activate-workflow-revision:{replacement}"
            )],
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: None,
            author_run_id: None,
            reviewer_session_id: None,
            author_session_id: None,
        },
    };
    work.planning_workflow
        .as_mut()
        .expect("verified workflow binding")
        .pending_implementation_migration = Some(pending);
    let (mut changes, checks) = record_changes(store, &[work])?;
    changes.push((path, serde_json::to_vec(&approved)?));
    store.transaction_with_revision_and_record_revisions(
        &changes,
        Some(&expected_revision),
        &checks,
    )?;
    load_one(store, key.task_intent)
}

#[cfg(target_os = "linux")]
pub(super) fn fence(proposal: &Proposal, subject: &str) -> anyhow::Result<ObservedEvent> {
    Ok(ObservedEvent {
        schema_version: 1,
        execution: proposal.old_execution,
        graph_digest: proposal.old_graph_sha256.clone(),
        sequence: proposal
            .settled_sequence
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Workflow event sequence is exhausted."))?,
        observed_at: chrono::Utc::now(),
        transition: Transition::Superseded {
            replacement_version: proposal.replacement_definition.version,
            replacement_execution: proposal.replacement_execution,
            migration_digest: subject.to_owned(),
        },
    })
}
