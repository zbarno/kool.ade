use crate::runtime_qa::{
    QaFunctionalTestEvidenceV1, QaRunRequestV1,
    contracts::{is_sha256, is_uuid},
};

pub(super) fn valid_evidence(
    evidence: &[QaFunctionalTestEvidenceV1],
    request: &QaRunRequestV1,
) -> bool {
    evidence.len() <= 64
        && serde_json::to_vec(evidence).is_ok_and(|bytes| bytes.len() <= 256 * 1024)
        && evidence
            .iter()
            .map(|item| item.receipt.receipt_id.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == evidence.len()
        && evidence.iter().all(|item| {
            item.receipt.validate().is_ok()
                && item.task_uid == request.parent_task_uid
                && item.complete_diff_hash == request.complete_diff_hash
                && item.review_subject_sha256 == request.review_subject_sha256
                && item.execution_id == item.receipt.log_reference.as_deref().unwrap_or_default()
                && is_uuid(&item.execution_id)
                && is_uuid(&item.receipt.receipt_id)
                && item.receipt.operation == crate::project_runtime::RuntimeOperation::Test
                && item.receipt.state == crate::project_runtime::RuntimeReceiptState::Passed
                && item.receipt.exit_code == Some(0)
                && item.receipt.task_id
                    == request
                        .planning_item_uid
                        .as_deref()
                        .unwrap_or(&request.parent_task_uid)
                && item.receipt.target_id == request.target_id.as_deref().unwrap_or_default()
                && item.receipt.source_sha == request.code_head_sha
                && item.approved_dependency_ids.len() <= 128
                && item
                    .approved_dependency_ids
                    .iter()
                    .all(|dependency| item.receipt.prepared_dependency_ids.contains(dependency))
                && !item.named_results.is_empty()
                && item.named_results.len() <= 128
                && item
                    .named_results
                    .iter()
                    .all(|line| valid_named_test_result(line))
                && is_sha256(&item.approved_recipe_argv_sha256)
        })
}

fn valid_named_test_result(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("test ") else {
        return false;
    };
    let Some((name, status)) = rest.split_once(" ... ") else {
        return false;
    };
    !name.is_empty()
        && name.len() <= 256
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'-' | b'.'))
        && status == "ok"
}
