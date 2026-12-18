use super::consolidated_repair;
use super::{KooladeApp, Screen};
use crate::{app::session::Project, core::lifecycle::LifecycleStore};

mod failed_checklist;

impl KooladeApp {
    pub(in crate::app::root) fn adopt_corrective_plan(
        &mut self,
        key: &str,
        binding: &crate::ui::task_detail::CorrectivePlanAdoptionBinding,
        instructions: &[String],
    ) -> bool {
        let result = match &mut self.screen {
            Screen::Connected(project) => adopt(project, key, binding, instructions),
            Screen::Welcome => Err(anyhow::anyhow!(
                "Connect a project before adopting a corrective plan."
            )),
        };
        match result {
            Ok(()) => {
                self.toasts.success(
                    "The corrective checklist was adopted for one additional changed candidate.",
                );
                true
            }
            Err(error) => {
                if binding.failed_checklist.is_some() {
                    self.invalidate_failed_checklist_preview(key, &binding.task_uid);
                }
                self.toasts.warning(format!("{error:#}"));
                false
            }
        }
    }
}

pub(super) fn adopt(
    project: &mut Project,
    ticket: &str,
    binding: &crate::ui::task_detail::CorrectivePlanAdoptionBinding,
    instructions: &[String],
) -> anyhow::Result<()> {
    if binding.failed_checklist.is_some() {
        return failed_checklist::adopt(project, ticket, binding, instructions);
    }
    validate_instructions(instructions)?;
    let document = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
        .ok_or_else(|| anyhow::anyhow!("The task document is missing."))?;
    let metadata = document
        .metadata
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The task identity is missing."))?;
    anyhow::ensure!(
        metadata.uid == binding.planning_item_uid,
        "The task identity changed. Refresh Task Details."
    );
    let intent_uid = metadata
        .task_intent_uid
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("The current TaskIntent is missing."))?;
    let decision_owner = crate::core::planning_work::load(&project.state.planning_store)?
        .into_iter()
        .find(|owner| owner.uid == intent_uid)
        .ok_or_else(|| anyhow::anyhow!("The current TaskIntent decision owner is missing."))?;
    anyhow::ensure!(
        decision_owner.task_intent_root_uid() == Some(intent_uid),
        "The current TaskIntent owner is invalid."
    );
    anyhow::ensure!(
        decision_owner.task_intent_cycle_uid.as_deref()
            == metadata.task_intent_cycle_uid.as_deref(),
        "The TaskIntent cycle changed. Refresh Task Details before adopting a plan."
    );
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle
        .task_for_planning_item(&metadata.uid)?
        .ok_or_else(|| anyhow::anyhow!("The durable lifecycle task is missing."))?;
    anyhow::ensure!(
        decision_owner
            .feature_uid
            .as_deref()
            .is_none_or(|feature_uid| feature_uid == task.feature_uid),
        "The TaskIntent feature identity does not match the lifecycle task."
    );
    preflight(project, &task, &metadata.uid, binding)?;
    let task_spec_sha256 = task
        .task_spec_sha256
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("The validated task contract is missing."))?
        .to_owned();
    let prior = task
        .consolidated_repair
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The prior bounded repair grant is missing."))?;
    let (summary, review, blocking_finding_ids) =
        consolidated_repair::current_blocking_scope(project, &task)?;
    anyhow::ensure!(
        blocking_finding_ids == binding.blocking_finding_ids,
        "The validated Manager blocker list changed. Refresh Task Details."
    );

    let source_message_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let source_context = format!(
        "Corrective plan adoption for task {}; rejected head {}; diff {}; subject {}; receipt {}; Manager blockers: {}",
        task.task_uid,
        summary.head_sha,
        summary.diff_hash,
        summary.subject_hash,
        review.receipt_uid,
        blocking_finding_ids.join(", ")
    );
    let source_context_sha256 = hash(source_context.as_bytes());
    let decision_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let text = decision_text(instructions);
    anyhow::ensure!(
        text.len() <= crate::core::planning_work::MAX_TASK_DECISION_BYTES,
        "The corrective plan is too large to save safely."
    );
    let created_at_unix_ms = chrono::Utc::now().timestamp_millis().max(1) as u64;
    let decision = crate::core::planning_work::TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid: decision_uid.clone(),
        task_uid: task.task_uid.clone(),
        task_intent_uid: intent_uid.to_owned(),
        task_intent_cycle_uid: metadata.task_intent_cycle_uid.clone(),
        feature_uid: task.feature_uid.clone(),
        task_spec_sha256: task_spec_sha256.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: source_message_id.clone(),
        source_context_sha256: source_context_sha256.clone(),
        source: crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: crate::core::lifecycle::GateActor::User,
        authorization_receipt: crate::core::planning_work::TaskDecisionAuthorityReceiptV1 {
            schema_version: 1,
            receipt_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
            task_uid: task.task_uid.clone(),
            task_intent_uid: intent_uid.to_owned(),
            feature_uid: task.feature_uid.clone(),
            task_spec_sha256: task_spec_sha256.clone(),
            approved_plan_sha256: task.approved_plan_sha256.clone(),
            source_context_sha256: source_context_sha256.clone(),
            source_message_id: source_message_id.clone(),
            subject_sha256: hash(text.as_bytes()),
            recorded_at_unix_ms: created_at_unix_ms,
        },
        affected_requirement_ids: task.approved_requirement_ids.clone(),
        created_at_unix_ms,
        created_revision: decision_owner
            .record_revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("The TaskIntent decision revision is exhausted."))?,
        status: crate::core::planning_work::TaskDecisionStatusV1::Active,
        text,
    };
    decision.validate()?;
    let plan_items = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        &decision_uid,
        &decision.text,
    )?;
    let plan_items_sha256 = hash(&serde_json::to_vec(&plan_items)?);
    let prior_grant_sha256 = hash(&serde_json::to_vec(prior)?);
    let review_history_sha256 = hash(&serde_json::to_vec(&task.review_history)?);
    let mut prior_review_bindings = prior.prior_review_bindings.clone();
    prior_review_bindings.push(crate::core::lifecycle::ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior.review_receipt_uid.clone(),
        review_subject_sha256: prior.review_subject_sha256.clone(),
        review_diff_sha256: prior.review_diff_sha256.clone(),
        reviewed_head_sha: prior.reviewed_head_sha.clone(),
    });
    let plan = crate::core::lifecycle::CorrectivePlanV1 {
        decision_uid: decision_uid.clone(),
        source_message_id: source_message_id.clone(),
        source_context_sha256: source_context_sha256.clone(),
        direction_sha256: hash(decision.text.as_bytes()),
        task_spec_sha256: task_spec_sha256.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        rejected_head_sha: summary.head_sha.clone(),
        rejected_diff_sha256: summary.diff_hash.clone(),
        rejected_subject_sha256: summary.subject_hash.clone(),
        rejected_receipt_uid: review.receipt_uid.clone(),
        blocking_finding_ids: blocking_finding_ids.clone(),
        prior_review_bindings: prior_review_bindings.clone(),
        prior_grant: prior.clone(),
        items: plan_items,
        failed_checklist: None,
    };
    let mut authorization = crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id,
        source_context_sha256,
        direction_decision_uid: decision_uid.clone(),
        direction_revision: 0,
        direction_created_at_unix_ms: created_at_unix_ms,
        direction_sha256: hash(decision.text.as_bytes()),
        review_receipt_uid: review.receipt_uid,
        review_subject_sha256: summary.subject_hash,
        review_diff_sha256: summary.diff_hash,
        reviewed_head_sha: summary.head_sha,
        blocking_finding_ids,
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings,
        corrective_plan: Some(Box::new(crate::core::lifecycle::CorrectivePlanAnchorV1 {
            task_spec_sha256,
            prior_grant_decision_uid: prior.direction_decision_uid.clone(),
            prior_grant_sha256,
            review_history_sha256,
            review_history_revision: task.revision,
            plan_items_sha256,
        })),
    };

    authorization.direction_revision = decision.created_revision;
    anyhow::ensure!(
        task.can_adopt_corrective_plan(&authorization, &plan),
        "The corrective plan or authorization anchors are invalid for the current terminal review."
    );
    lifecycle.adopt_corrective_plan(
        &task.task_uid,
        task.revision,
        &uuid::Uuid::new_v4().hyphenated().to_string(),
        decision,
        Box::new(crate::core::lifecycle::TaskEvent::CorrectivePlanAdopted {
            authorization: Box::new(authorization),
            plan: Box::new(plan),
        }),
    )?;
    Ok(())
}

fn preflight(
    project: &Project,
    task: &crate::core::lifecycle::TaskRecord,
    planning_item_uid: &str,
    binding: &crate::ui::task_detail::CorrectivePlanAdoptionBinding,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        task.can_offer_corrective_plan()
            && task.task_uid == binding.task_uid
            && task.planning_item_uid.as_deref() == Some(planning_item_uid)
            && planning_item_uid == binding.planning_item_uid
            && task.revision == binding.task_revision
            && task.reviewed_code_head_sha.as_deref() == Some(binding.rejected_head_sha.as_str())
            && task.implementation_sha256.as_deref() == Some(binding.rejected_diff_sha256.as_str())
            && task.reviewed_code_subject_sha256.as_deref()
                == Some(binding.rejected_subject_sha256.as_str())
            && task
                .code_review
                .as_ref()
                .is_some_and(|review| review.receipt_uid == binding.rejected_receipt_uid),
        "The terminal repair review changed or is no longer eligible. Refresh Task Details before adopting a plan."
    );
    let (summary, review, blockers) = consolidated_repair::current_blocking_scope(project, task)?;
    anyhow::ensure!(
        summary.head_sha == binding.rejected_head_sha
            && summary.diff_hash == binding.rejected_diff_sha256
            && summary.subject_hash == binding.rejected_subject_sha256
            && review.receipt_uid == binding.rejected_receipt_uid
            && blockers == binding.blocking_finding_ids,
        "The validated Manager blockers or independent review changed. Refresh Task Details before adopting a plan."
    );
    Ok(())
}

mod format;
use format::{decision_text, hash, validate_instructions};

#[cfg(test)]
mod tests;
