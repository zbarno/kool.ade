use crate::core::lifecycle::{CorrectivePlanItemV1, FailedChecklistFindingBindingV1, TaskRecord};

use super::TaskDecisionRecordV1;

pub(super) fn exercise(
    task: &TaskRecord,
    proposal: &crate::core::lifecycle::CorrectivePlanV1,
    current: &crate::core::lifecycle::CorrectivePlanV1,
    failed_pairs: &[FailedChecklistFindingBindingV1],
    prior_direction: &TaskDecisionRecordV1,
) {
    let mut changed_failed_set = proposal.clone();
    let second_failure = FailedChecklistFindingBindingV1 {
        finding_id: "synthetic-second-item-finding".into(),
        prior_item_index: 1,
        prior_item_uid: current.items[1].item_uid.clone(),
    };
    let mut changed_failed_pairs = failed_pairs.to_vec();
    changed_failed_pairs.push(second_failure);
    {
        let remediation = changed_failed_set.failed_checklist.as_mut().unwrap();
        remediation.failed_item_indexes = vec![0, 1];
        remediation.bindings = changed_failed_pairs.clone();
        remediation.blocking_finding_ids = vec![
            "synthetic-alias-finding".into(),
            "synthetic-second-item-finding".into(),
        ];
        remediation.revised_direction_text = CorrectivePlanItemV1::direction_text(&[
            "require-new-rust-tests Replace the prior alias-based instruction with direct source and test obligations require-source-change=src/example.rs require-new-rust-test=proof_path_rejects_alias require-test-calls=check_one,check_two".into(),
            "require-new-rust-tests Repair the newly failed second item require-source-change=src/example.rs require-new-rust-test=proof_second_item require-test-calls=check_three,check_four".into(),
        ])
        .unwrap();
        changed_failed_set.items = CorrectivePlanItemV1::parse_direction(
            &remediation.revised_decision_uid,
            &remediation.revised_direction_text,
        )
        .unwrap();
        changed_failed_set.direction_sha256 = sha256(remediation.revised_direction_text.as_bytes());
        changed_failed_set.blocking_finding_ids = remediation.blocking_finding_ids.clone();
    }
    assert!(task.can_propose_failed_checklist_remediation(
        &changed_failed_set,
        &changed_failed_pairs,
        prior_direction,
    ));

    let mut omitted_current_failure = changed_failed_set.clone();
    omitted_current_failure
        .failed_checklist
        .as_mut()
        .unwrap()
        .failed_item_indexes = vec![0];
    assert!(!task.can_propose_failed_checklist_remediation(
        &omitted_current_failure,
        &changed_failed_pairs,
        prior_direction,
    ));
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(bytes))
}
