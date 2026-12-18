use super::*;

pub fn bind_prior_decision(task: &mut TaskRecord, owner: &Work) -> TaskDecisionRecordV1 {
    let grant = task.consolidated_repair.as_ref().unwrap();
    let decision = super::decision(
        task,
        owner,
        grant.direction_decision_uid.clone(),
        "Preserve the previously recorded synthetic direction.",
        15,
        planning_work::TaskDecisionStatusV1::Active,
    );
    let grant = task.consolidated_repair.as_mut().unwrap();
    grant.direction_revision = decision.created_revision;
    grant.direction_created_at_unix_ms = decision.created_at_unix_ms;
    grant.source_message_id = decision.source_message_id.clone();
    grant.source_context_sha256 = decision.source_context_sha256.clone();
    grant.direction_sha256 = decision.authorization_receipt.subject_sha256.clone();
    decision
}
