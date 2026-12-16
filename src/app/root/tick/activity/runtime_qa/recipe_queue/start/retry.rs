use crate::{
    app::session::Project,
    core::lifecycle::TaskRecord,
    project_runtime::{ProjectRuntimeStore, RuntimeOperation, RuntimeReceiptV1},
};

pub(crate) fn retry_legacy_test(
    project: &Project,
    task: &TaskRecord,
    expected_task_revision: u64,
    target_id: &str,
    receipt_id: &str,
) -> Result<crate::runtime_qa::RuntimeRecipeWorkerHandle, String> {
    if task.revision != expected_task_revision
        || task.phase != crate::core::lifecycle::TaskPhase::AwaitingRuntimeQa
        || task.code_review.as_ref().is_none_or(|review| {
            review.decision != crate::core::lifecycle::GateDecision::Approved
                || review.subject_uid != task.task_uid
                || task.implementation_sha256.as_deref() != Some(review.subject_sha256.as_str())
        })
    {
        return Err(
            "The reviewed task revision changed; refresh Task Details before retrying.".into(),
        );
    }
    let candidate =
        super::super::candidate_for_legacy_test_retry(project, task, target_id, receipt_id)?
            .ok_or_else(|| {
                "This legacy Test receipt is no longer eligible for its one-time retry.".to_owned()
            })?;
    if candidate.operation != RuntimeOperation::Test {
        return Err("The approved retry target is no longer a Test operation.".into());
    }
    super::start_candidate(project, task, candidate)
}

pub(super) fn retry_claim_receipt_id(failed_receipt_id: &str) -> Result<String, String> {
    let namespace = uuid::Uuid::parse_str(failed_receipt_id)
        .map_err(|_| "The failed Test receipt identity is invalid.".to_owned())?;
    Ok(
        uuid::Uuid::new_v5(&namespace, b"koolade-runtime-test-retry-running-claim-v1")
            .hyphenated()
            .to_string(),
    )
}

fn is_atomic_claim_collision(error: &crate::artifacts::planning_store::StoreError) -> bool {
    matches!(
        error,
        crate::artifacts::planning_store::StoreError::Io { source, .. }
            if source.kind() == std::io::ErrorKind::AlreadyExists
    )
}

pub(super) fn append_retry_claim_once(
    store: &ProjectRuntimeStore<'_>,
    claim: &RuntimeReceiptV1,
) -> Result<bool, crate::artifacts::planning_store::StoreError> {
    match store.append_receipt(claim) {
        Ok(()) => Ok(true),
        Err(error) if is_atomic_claim_collision(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
