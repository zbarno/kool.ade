use crate::core::lifecycle::{CorrectivePlanItemV1, FailedChecklistFindingBindingV1};

use super::{TaskDecisionRecordV1, TaskRecord};

pub(super) fn exercise(
    task: &TaskRecord,
    proposal: &crate::core::lifecycle::CorrectivePlanV1,
    current: &crate::core::lifecycle::CorrectivePlanV1,
    failed_pairs: &[FailedChecklistFindingBindingV1],
    prior_direction: &TaskDecisionRecordV1,
) {
    let mut unsupported_alias = proposal.clone();
    let remediation = unsupported_alias.failed_checklist.as_mut().unwrap();
    remediation.revised_direction_text = CorrectivePlanItemV1::direction_text(&[
        "require-new-rust-tests Replace the instruction require-source-change=src/example.rs require-test-name=proof_path_rejects_alias require-test-calls=check_one,check_two".into(),
        current.items[1].instruction.clone(),
    ])
    .unwrap();
    unsupported_alias.direction_sha256 = sha256(remediation.revised_direction_text.as_bytes());
    unsupported_alias.items = CorrectivePlanItemV1::parse_direction(
        &remediation.revised_decision_uid,
        &remediation.revised_direction_text,
    )
    .unwrap();
    assert!(!task.can_propose_failed_checklist_remediation(
        &unsupported_alias,
        failed_pairs,
        prior_direction,
    ));

    let mut changed_source_path = proposal.clone();
    let remediation = changed_source_path.failed_checklist.as_mut().unwrap();
    remediation.revised_direction_text = CorrectivePlanItemV1::direction_text(&[
        "require-new-rust-tests Replace the instruction require-source-change=src/other.rs require-new-rust-test=proof_path_rejects_alias require-test-calls=check_one,check_two".into(),
        current.items[1].instruction.clone(),
    ])
    .unwrap();
    changed_source_path.direction_sha256 = sha256(remediation.revised_direction_text.as_bytes());
    changed_source_path.items = CorrectivePlanItemV1::parse_direction(
        &remediation.revised_decision_uid,
        &remediation.revised_direction_text,
    )
    .unwrap();
    assert!(!task.can_propose_failed_checklist_remediation(
        &changed_source_path,
        failed_pairs,
        prior_direction,
    ));

    let repeated_calls = CorrectivePlanItemV1::direction_text(&[
        "require-new-rust-tests Replace the instruction require-source-change=src/example.rs require-new-rust-test=proof_path_rejects_alias require-test-calls=check_one,check_one".into(),
        current.items[1].instruction.clone(),
    ]);
    assert!(repeated_calls.is_err());

    // A single call parses as a direction, then fails the proof evidence contract.
    let mut insufficient_calls = proposal.clone();
    let remediation = insufficient_calls.failed_checklist.as_mut().unwrap();
    remediation.revised_direction_text = CorrectivePlanItemV1::direction_text(&[
        "require-new-rust-tests Replace the instruction require-source-change=src/example.rs require-new-rust-test=proof_path_rejects_alias require-test-calls=check_one".into(),
        current.items[1].instruction.clone(),
    ])
    .unwrap();
    insufficient_calls.direction_sha256 = sha256(remediation.revised_direction_text.as_bytes());
    insufficient_calls.items = CorrectivePlanItemV1::parse_direction(
        &remediation.revised_decision_uid,
        &remediation.revised_direction_text,
    )
    .unwrap();
    assert!(!task.can_propose_failed_checklist_remediation(
        &insufficient_calls,
        failed_pairs,
        prior_direction,
    ));

    let mut omitted_failed_item = proposal.clone();
    omitted_failed_item
        .failed_checklist
        .as_mut()
        .unwrap()
        .failed_item_indexes
        .clear();
    assert!(!task.can_propose_failed_checklist_remediation(
        &omitted_failed_item,
        failed_pairs,
        prior_direction,
    ));
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(bytes))
}
