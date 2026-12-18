#[path = "failed_checklist/assertions.rs"]
mod assertions;

use crate::core::{
    lifecycle::{GateReceipt, TaskRecord},
    planning_work::TaskDecisionRecordV1,
};

pub(super) fn assert_model(
    bounded: &TaskRecord,
    terminal_review: &GateReceipt,
    prior_direction: &TaskDecisionRecordV1,
) {
    let prior_plan = bounded.corrective_plan.as_ref().unwrap().clone();
    let failed = crate::core::lifecycle::FailedChecklistRemediationV1 {
        prior_decision_uid: prior_plan.decision_uid.clone(),
        prior_plan: Box::new(prior_plan.clone()),
        rejected_receipt_uid: terminal_review.receipt_uid.clone(),
        rejected_head_sha: "2".repeat(40),
        rejected_diff_sha256: "b".repeat(64),
        rejected_subject_sha256: "d".repeat(64),
        blocking_finding_ids: vec!["synthetic-finding-1".into(), "synthetic-finding-2".into()],
        review_receipt_sha256: "c".repeat(64),
        revised_decision_uid: "00000000-0000-4000-8000-000000000201".into(),
        revised_direction_text: crate::core::lifecycle::CorrectivePlanItemV1::direction_text(&[
            format!(
                "{} Resolve the race and coverage gap require-source-change=src/example.rs require-new-rust-test=repairs_race",
                prior_plan.items[0].instruction
            ),
            prior_plan.items[1].instruction.clone(),
        ])
        .unwrap(),
        prior_item_uids: prior_plan.items.iter().map(|item| item.item_uid.clone()).collect(),
        failed_item_indexes: vec![0],
        bindings: prior_plan
            .items
            .iter()
            .enumerate()
            .flat_map(|(index, item)| {
                let finding_ids = if index == 0 {
                    vec!["synthetic-finding-1", "synthetic-finding-2"]
                } else {
                    Vec::new()
                };
                let prior_item_uid = item.item_uid.clone();
                finding_ids.into_iter().map(move |finding_id| {
                    crate::core::lifecycle::FailedChecklistFindingBindingV1 {
                        finding_id: finding_id.into(),
                        prior_item_index: index as u8,
                        prior_item_uid: prior_item_uid.clone(),
                    }
                })
            })
            .collect(),
    };
    let validated_failed_pairs = failed.bindings.clone();
    let mut proposal = prior_plan.clone();
    proposal.decision_uid = failed.revised_decision_uid.clone();
    proposal.source_message_id = "synthetic-revised-direction".into();
    proposal.source_context_sha256 = "e".repeat(64);
    proposal.direction_sha256 = {
        use sha2::Digest as _;
        format!(
            "{:x}",
            sha2::Sha256::digest(failed.revised_direction_text.as_bytes())
        )
    };
    proposal.rejected_receipt_uid = failed.rejected_receipt_uid.clone();
    proposal.rejected_head_sha = failed.rejected_head_sha.clone();
    proposal.rejected_diff_sha256 = failed.rejected_diff_sha256.clone();
    proposal.rejected_subject_sha256 = failed.rejected_subject_sha256.clone();
    proposal.blocking_finding_ids = failed.blocking_finding_ids.clone();
    let prior_grant = bounded.consolidated_repair.as_ref().unwrap().clone();
    proposal.prior_review_bindings = prior_grant.prior_review_bindings.clone();
    proposal.prior_review_bindings.push(
        crate::core::lifecycle::ConsolidatedRepairReviewBindingV1 {
            review_receipt_uid: prior_grant.review_receipt_uid.clone(),
            review_subject_sha256: prior_grant.review_subject_sha256.clone(),
            review_diff_sha256: prior_grant.review_diff_sha256.clone(),
            reviewed_head_sha: prior_grant.reviewed_head_sha.clone(),
        },
    );
    proposal.prior_grant = prior_grant;
    proposal.items = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        &failed.revised_decision_uid,
        &failed.revised_direction_text,
    )
    .unwrap();
    proposal.failed_checklist = Some(Box::new(failed));
    assertions::assert_rejections(
        bounded,
        prior_direction,
        &prior_plan,
        proposal,
        validated_failed_pairs,
    );
}
