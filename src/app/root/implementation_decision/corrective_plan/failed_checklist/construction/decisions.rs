use super::super::super::hash;

pub(in super::super) fn make_decision(
    input: super::super::DecisionInput<'_>,
) -> anyhow::Result<crate::core::planning_work::TaskDecisionRecordV1> {
    let super::super::DecisionInput {
        task,
        owner,
        intent_uid,
        cycle_uid,
        task_spec_sha256,
        source_message_id,
        source_context_sha256,
        decision_uid,
        text,
        created_at_unix_ms,
    } = input;
    let decision = crate::core::planning_work::TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid: decision_uid.to_owned(),
        task_uid: task.task_uid.clone(),
        task_intent_uid: intent_uid.to_owned(),
        task_intent_cycle_uid: cycle_uid,
        feature_uid: task.feature_uid.clone(),
        task_spec_sha256: task_spec_sha256.to_owned(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: source_message_id.to_owned(),
        source_context_sha256: source_context_sha256.to_owned(),
        source: crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: crate::core::lifecycle::GateActor::User,
        authorization_receipt: crate::core::planning_work::TaskDecisionAuthorityReceiptV1 {
            schema_version: 1,
            receipt_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
            task_uid: task.task_uid.clone(),
            task_intent_uid: intent_uid.to_owned(),
            feature_uid: task.feature_uid.clone(),
            task_spec_sha256: task_spec_sha256.to_owned(),
            approved_plan_sha256: task.approved_plan_sha256.clone(),
            source_context_sha256: source_context_sha256.to_owned(),
            source_message_id: source_message_id.to_owned(),
            subject_sha256: hash(text.as_bytes()),
            recorded_at_unix_ms: created_at_unix_ms,
        },
        affected_requirement_ids: task.approved_requirement_ids.clone(),
        created_at_unix_ms,
        created_revision: owner
            .record_revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("The TaskIntent decision revision is exhausted."))?,
        status: crate::core::planning_work::TaskDecisionStatusV1::Active,
        text: text.to_owned(),
    };
    decision.validate()?;
    Ok(decision)
}

pub(in super::super) fn amended_plan(
    input: super::super::AmendedPlanInput<'_>,
) -> crate::core::lifecycle::CorrectivePlanV1 {
    let super::super::AmendedPlanInput {
        task,
        prior,
        decision,
        items,
        grant,
        prior_review_bindings,
        summary,
        review,
        blockers,
        failed,
    } = input;
    let mut plan = prior.clone();
    plan.decision_uid = decision.decision_uid.clone();
    plan.source_message_id = decision.source_message_id.clone();
    plan.source_context_sha256 = decision.source_context_sha256.clone();
    plan.direction_sha256 = hash(decision.text.as_bytes());
    plan.task_spec_sha256 = decision.task_spec_sha256.clone();
    plan.approved_plan_sha256 = task.approved_plan_sha256.clone();
    plan.rejected_head_sha = summary.head_sha.clone();
    plan.rejected_diff_sha256 = summary.diff_hash.clone();
    plan.rejected_subject_sha256 = summary.subject_hash.clone();
    plan.rejected_receipt_uid = review.receipt_uid.clone();
    plan.blocking_finding_ids = blockers;
    plan.prior_review_bindings = prior_review_bindings;
    plan.prior_grant = grant;
    plan.items = items;
    plan.failed_checklist = Some(Box::new(failed));
    plan
}
