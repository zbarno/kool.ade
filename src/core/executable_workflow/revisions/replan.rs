//! Start a replacement planning run from a settled, paused implementation.
mod assignment;
use super::{generation::RevisionCheckpoint, versions};
use crate::{
    artifacts::planning_store::PlanningStore,
    core::{
        executable_workflow::{
            DefinitionKey, PlanningBinding, PlanningRun, PlanningStage, SourceFile,
        },
        git_intent::GitIntentV1,
        planning_work::{Work, WorkStatus, load_one, record_changes},
    },
};
pub(crate) use assignment::pending_git_intent;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    predecessor: DefinitionKey,
    predecessor_execution: Uuid,
    predecessor_sequence: u64,
    predecessor_input_sha256: String,
    predecessor_stage: PlanningStage,
    #[serde(default)]
    predecessor_status: Option<WorkStatus>,
    #[serde(default)]
    predecessor_detail: String,
    predecessor_feature_id: String,
    predecessor_feature_uid: String,
    replacement: PlanningRun,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replacement_git_intent: Option<GitIntentV1>,
    reason: String,
}

fn request_path(key: DefinitionKey, run: PlanningRun) -> String {
    format!(
        "{}/revision-requests/{}.json",
        key.directory(),
        run.execution
    )
}

pub(crate) fn start(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    reason: &str,
    replacement_git_intent: Option<GitIntentV1>,
) -> anyhow::Result<Work> {
    let reason = reason.trim();
    anyhow::ensure!(
        !reason.is_empty() && reason.len() <= 4096,
        "Describe the revised plan in 4,096 bytes or fewer."
    );
    let _guard = crate::core::writer_gate::acquire();
    let revision = store.revision()?;
    let mut work = load_one(store, key.task_intent)?;
    let binding = work
        .planning_workflow
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("The workflow assignment is unavailable."))?;
    anyhow::ensure!(
        binding.pending_planning_run.is_none(),
        "Resolve the pending planning run before starting a replacement."
    );
    let checkpoint = RevisionCheckpoint::capture(store, key, execution, reason)?;
    let input = checkpoint.current_inputs(store)?;
    if let Some(intent) = &replacement_git_intent {
        intent.validate()?;
        anyhow::ensure!(
            intent.repository_id == input.git_intent.repository_id
                && intent.publication_mode == input.git_intent.publication_mode,
            "A replacement plan must keep its approved repository and publication mode."
        );
    }
    let planning = binding.approved_plan_run();
    let plan_key = DefinitionKey {
        phase: SourceFile::Planning,
        version: planning.version,
        ..key
    };
    let latest = versions(store, plan_key)?
        .last()
        .copied()
        .unwrap_or(planning.version);
    let version = latest
        .get()
        .checked_add(1)
        .and_then(NonZeroU32::new)
        .ok_or_else(|| anyhow::anyhow!("No planning version is available."))?;
    let replacement = PlanningRun {
        version,
        execution: Uuid::new_v4(),
    };
    let request = Request {
        predecessor: key,
        predecessor_execution: execution,
        predecessor_sequence: checkpoint.last_sequence,
        predecessor_input_sha256: input.sha256()?,
        predecessor_stage: binding.stage.clone(),
        predecessor_status: Some(work.status),
        predecessor_detail: work.detail.clone(),
        predecessor_feature_id: work
            .feature_id
            .take()
            .ok_or_else(|| anyhow::anyhow!("The predecessor feature is unavailable."))?,
        predecessor_feature_uid: work
            .feature_uid
            .take()
            .ok_or_else(|| anyhow::anyhow!("The predecessor feature identity is unavailable."))?,
        replacement,
        replacement_git_intent,
        reason: reason.into(),
    };
    binding
        .prior_feature_uids
        .insert(request.predecessor_feature_uid.clone());
    // The validated predecessor input also proves approval for older records
    // that use the implicit version-one planning run.
    binding.approved_planning_run = Some(planning);
    binding.pending_planning_run = Some(replacement);
    binding.stage = PlanningStage::Generating;
    work.status = WorkStatus::InProgress;
    work.detail = "Preparing a replacement plan. Implementation remains paused.".into();
    let (mut changes, checks) = record_changes(store, &[work])?;
    changes.push((
        request_path(key, replacement),
        serde_json::to_vec(&request)?,
    ));
    store.transaction_with_revision_and_record_revisions(&changes, Some(&revision), &checks)?;
    load_one(store, key.task_intent)
}

pub(crate) fn discard(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<Work> {
    let _guard = crate::core::writer_gate::acquire();
    let revision = store.revision()?;
    let mut work = load_one(store, key.task_intent)?;
    let binding = work
        .planning_workflow
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("The workflow assignment is unavailable."))?;
    let run = binding
        .pending_planning_run
        .ok_or_else(|| anyhow::anyhow!("There is no pending replacement plan."))?;
    anyhow::ensure!(
        binding.pending_implementation_migration.is_none()
            && binding.phase_run(key.task_intent, SourceFile::Implementation) == (key, execution)
            && work.task_intent_archived_at_ms.is_none()
            && !crate::persistence::cancelled_work::load(store)?
                .contains(&crate::persistence::cancelled_work::planning_id(&work.uid)),
        "This replacement plan can no longer be discarded."
    );
    let request: Request = serde_json::from_slice(&store.read(request_path(key, run))?)?;
    let checkpoint = RevisionCheckpoint::capture(store, key, execution, &request.reason)?;
    anyhow::ensure!(
        request.predecessor == key
            && request.predecessor_execution == execution
            && request.predecessor_sequence == checkpoint.last_sequence
            && request.replacement == run,
        "The paused workflow changed while its replacement was pending."
    );
    binding.pending_planning_run = None;
    binding.stage = request.predecessor_stage;
    binding
        .prior_feature_uids
        .remove(&request.predecessor_feature_uid);
    if let Some(discarded) = work.feature_uid.take() {
        binding.prior_feature_uids.insert(discarded);
    }
    work.feature_id = Some(request.predecessor_feature_id);
    work.feature_uid = Some(request.predecessor_feature_uid);
    work.status = request.predecessor_status.unwrap_or(WorkStatus::InProgress);
    work.detail = request.predecessor_detail;
    let (mut changes, checks) = record_changes(store, &[work])?;
    changes.push((
        format!(
            "{}/revision-requests/{}.discarded.json",
            key.directory(),
            run.execution
        ),
        serde_json::to_vec(&run)?,
    ));
    store.transaction_with_revision_and_record_revisions(&changes, Some(&revision), &checks)?;
    load_one(store, key.task_intent)
}

pub(crate) fn planning_goal(
    store: &PlanningStore,
    task: Uuid,
    binding: &PlanningBinding,
    goal: String,
) -> anyhow::Result<String> {
    let Some(run) = binding
        .pending_planning_run
        .filter(|_| binding.approved_planning_run.is_some())
    else {
        return Ok(goal);
    };
    let (predecessor, execution) = binding.phase_run(task, SourceFile::Implementation);
    let request: Request = serde_json::from_slice(&store.read(request_path(predecessor, run))?)?;
    anyhow::ensure!(
        request.predecessor == predecessor
            && request.predecessor_execution == execution
            && request.replacement == run,
        "The replacement planning request changed."
    );
    Ok(format!(
        "{goal}\n\nOperator's requested plan change\n\n{}",
        request.reason
    ))
}

pub(super) struct Inputs {
    predecessor: Option<super::super::feature::ImplementationInput>,
    pub(super) replacement: super::super::feature::ImplementationInput,
}

impl Inputs {
    pub(super) fn predecessor(&self) -> &super::super::feature::ImplementationInput {
        self.predecessor.as_ref().unwrap_or(&self.replacement)
    }
}

/// Resolve a prospective approved plan separately from the immutable predecessor handoff.
pub(super) fn inputs(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    sequence: u64,
) -> anyhow::Result<Inputs> {
    use super::super::feature::{ImplementationInput, implementation_input, planning_input};
    let work = load_one(store, key.task_intent)?;
    let binding = work
        .planning_workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The workflow assignment is unavailable."))?;
    let Some(run) = binding.pending_planning_run else {
        return Ok(Inputs {
            predecessor: None,
            replacement: implementation_input(store, key, execution)?,
        });
    };
    anyhow::ensure!(
        binding.stage == PlanningStage::PlanApproved
            && binding.phase_run(key.task_intent, SourceFile::Implementation) == (key, execution),
        "Complete and approve the replacement plan before revising implementation."
    );
    let request: Request = serde_json::from_slice(&store.read(request_path(key, run))?)?;
    anyhow::ensure!(
        request.predecessor == key
            && request.predecessor_execution == execution
            && request.predecessor_sequence == sequence
            && request.replacement == run,
        "The replacement request no longer matches the paused implementation."
    );
    let old: ImplementationInput =
        serde_json::from_slice(&store.read(format!("{}/approved-input.json", key.directory()))?)?;
    let intent = work
        .git_intents
        .get("root")
        .ok_or_else(|| anyhow::anyhow!("The current repository assignment is unavailable."))?;
    anyhow::ensure!(
        old.task_intent == key.task_intent
            && old.sha256()? == request.predecessor_input_sha256
            && old.snapshot.feature_uid == request.predecessor_feature_uid
            && old.snapshot.feature_id == request.predecessor_feature_id
            && &old.git_intent == intent,
        "The predecessor plan or assigned repository has changed since replacement planning began."
    );
    let replacement_intent = pending_git_intent(store, key.task_intent, binding, Some(intent))?
        .ok_or_else(|| anyhow::anyhow!("The replacement Git assignment is unavailable."))?;
    let replacement = planning_input(
        store,
        key.task_intent,
        &work,
        binding,
        run,
        &replacement_intent,
    )?;
    Ok(Inputs {
        predecessor: Some(old),
        replacement,
    })
}
