use super::{TaskDecisionRecordV1, TaskRecord};
#[path = "positive.rs"]
mod positive;

pub(super) fn assert_rejections(
    bounded: &TaskRecord,
    prior_direction: &TaskDecisionRecordV1,
    prior_plan: &crate::core::lifecycle::CorrectivePlanV1,
    proposal: crate::core::lifecycle::CorrectivePlanV1,
    validated_failed_pairs: Vec<crate::core::lifecycle::FailedChecklistFindingBindingV1>,
) {
    assert!(bounded.can_propose_failed_checklist_remediation(
        &proposal,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut wrong_role = bounded.clone();
    let role = crate::harness::prompt_catalog::PromptRole::RuntimeQaReviewer;
    crate::core::lifecycle::tests::set_prompt_role(wrong_role.code_review.as_mut().unwrap(), role);
    let latest = wrong_role.review_history.last_mut().unwrap();
    crate::core::lifecycle::tests::set_prompt_role(latest, role);
    assert!(wrong_role.code_review.as_ref().unwrap().validate().is_ok());
    assert!(!wrong_role.can_propose_failed_checklist_remediation(
        &proposal,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut wrong_feature_direction = prior_direction.clone();
    wrong_feature_direction.feature_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &proposal,
        &validated_failed_pairs,
        &wrong_feature_direction,
    ));
    let mut wrong_requirement_direction = prior_direction.clone();
    wrong_requirement_direction.affected_requirement_ids =
        vec!["synthetic-other-requirement".into()];
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &proposal,
        &validated_failed_pairs,
        &wrong_requirement_direction,
    ));
    for required_reference in [
        "review-checklist-evidence:v1",
        "checklist-test-bindings-v1",
        "review-receipt-sha256:",
    ] {
        let mut missing_reference = bounded.clone();
        let review = missing_reference.code_review.as_mut().unwrap();
        review.evidence_refs.retain(|reference| {
            if required_reference.ends_with(':') {
                !reference.starts_with(required_reference)
            } else {
                reference != required_reference
            }
        });
        let latest = missing_reference.review_history.last_mut().unwrap();
        *latest = review.clone();
        assert!(!missing_reference.can_propose_failed_checklist_remediation(
            &proposal,
            &validated_failed_pairs,
            prior_direction,
        ));
    }

    let mut replayed_test = proposal.clone();
    let remediation = replayed_test.failed_checklist.as_mut().unwrap();
    remediation.bindings[1].finding_id = remediation.bindings[0].finding_id.clone();
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &replayed_test,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut wrong_index = proposal.clone();
    wrong_index.failed_checklist.as_mut().unwrap().bindings[0].prior_item_index = 1;
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &wrong_index,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut changed_prior_checklist = proposal.clone();
    changed_prior_checklist
        .failed_checklist
        .as_mut()
        .unwrap()
        .prior_plan
        .items[0]
        .instruction
        .push_str(" altered");
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &changed_prior_checklist,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut changed_prior_grant = proposal.clone();
    changed_prior_grant
        .failed_checklist
        .as_mut()
        .unwrap()
        .prior_plan
        .prior_grant
        .direction_revision += 1;
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &changed_prior_grant,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut changed_authority = proposal.clone();
    changed_authority
        .prior_grant
        .source_message_id
        .push_str("-changed");
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &changed_authority,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut replayed_rejection = proposal.clone();
    replayed_rejection
        .failed_checklist
        .as_mut()
        .unwrap()
        .rejected_receipt_uid = prior_plan.rejected_receipt_uid.clone();
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &replayed_rejection,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut omitted_finding = proposal.clone();
    omitted_finding
        .failed_checklist
        .as_mut()
        .unwrap()
        .blocking_finding_ids
        .pop();
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &omitted_finding,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut omitted_pair = proposal.clone();
    omitted_pair
        .failed_checklist
        .as_mut()
        .unwrap()
        .bindings
        .pop();
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &omitted_pair,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut extraneous_pair = proposal.clone();
    extraneous_pair
        .failed_checklist
        .as_mut()
        .unwrap()
        .bindings
        .push(crate::core::lifecycle::FailedChecklistFindingBindingV1 {
            finding_id: "synthetic-unreported-finding".into(),
            prior_item_index: 0,
            prior_item_uid: prior_plan.items[0].item_uid.clone(),
        });
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &extraneous_pair,
        &validated_failed_pairs,
        prior_direction,
    ));

    let mut one_finding_many_items = proposal.clone();
    let one_finding_many_items_pairs = {
        let remediation = one_finding_many_items.failed_checklist.as_mut().unwrap();
        remediation.blocking_finding_ids = vec!["synthetic-finding-2".into()];
        one_finding_many_items.blocking_finding_ids = remediation.blocking_finding_ids.clone();
        remediation.failed_item_indexes = vec![0, 1];
        remediation.revised_direction_text = crate::core::lifecycle::CorrectivePlanItemV1::direction_text(&[
            format!(
                "{} Resolve the affected path require-source-change=src/example.rs require-new-rust-test=repairs_race",
                prior_plan.items[0].instruction
            ),
            format!(
                "{} Extend coverage for the same blocker require-source-change=src/example.rs require-new-rust-test=preserves_review",
                prior_plan.items[1].instruction
            ),
        ])
        .unwrap();
        remediation.bindings = vec![
            crate::core::lifecycle::FailedChecklistFindingBindingV1 {
                finding_id: "synthetic-finding-2".into(),
                prior_item_index: 0,
                prior_item_uid: prior_plan.items[0].item_uid.clone(),
            },
            crate::core::lifecycle::FailedChecklistFindingBindingV1 {
                finding_id: "synthetic-finding-2".into(),
                prior_item_index: 1,
                prior_item_uid: prior_plan.items[1].item_uid.clone(),
            },
        ];
        one_finding_many_items.items =
            crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
                &remediation.revised_decision_uid,
                &remediation.revised_direction_text,
            )
            .unwrap();
        remediation.bindings.clone()
    };
    assert!(bounded.can_propose_failed_checklist_remediation(
        &one_finding_many_items,
        &one_finding_many_items_pairs,
        prior_direction,
    ));
    one_finding_many_items
        .failed_checklist
        .as_mut()
        .unwrap()
        .bindings
        .pop();
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &one_finding_many_items,
        &one_finding_many_items_pairs,
        prior_direction,
    ));

    let mut recursive_escalation = proposal.clone();
    let nested_failure = recursive_escalation.failed_checklist.clone();
    recursive_escalation
        .failed_checklist
        .as_mut()
        .unwrap()
        .prior_plan
        .failed_checklist = nested_failure;
    assert!(!bounded.can_propose_failed_checklist_remediation(
        &recursive_escalation,
        &validated_failed_pairs,
        prior_direction,
    ));

    let before = bounded.clone();
    let mut generic_transition = bounded.clone();
    assert!(
        generic_transition
            .apply(
                generic_transition.revision,
                crate::core::lifecycle::TaskEvent::FailedChecklistRemediationProposed {
                    plan: Box::new(proposal.clone()),
                },
            )
            .is_err()
    );
    assert_eq!(generic_transition, before);

    let mut unauthorized_adoption = bounded.clone();
    let current_grant = unauthorized_adoption
        .consolidated_repair
        .as_ref()
        .unwrap()
        .clone();
    let expected_revision = unauthorized_adoption.revision;
    assert!(
        unauthorized_adoption
            .adopt_failed_checklist_remediation(
                expected_revision,
                current_grant,
                proposal.clone(),
                crate::core::lifecycle::FailedChecklistAdoptionEvidence {
                    validated_failed_pairs: &validated_failed_pairs,
                    review_receipt_sha256: &"c".repeat(64),
                },
                prior_direction,
                prior_direction,
            )
            .is_err()
    );
    assert_eq!(unauthorized_adoption, bounded.clone());

    let mut wrong_scope_adoption = bounded.clone();
    let mut wrong_scope_prior = prior_direction.clone();
    wrong_scope_prior.affected_requirement_ids = vec!["synthetic-other-requirement".into()];
    let mut wrong_scope_direction = prior_direction.clone();
    wrong_scope_direction.affected_requirement_ids =
        wrong_scope_prior.affected_requirement_ids.clone();
    assert!(
        wrong_scope_adoption
            .adopt_failed_checklist_remediation(
                expected_revision,
                bounded.consolidated_repair.as_ref().unwrap().clone(),
                proposal.clone(),
                crate::core::lifecycle::FailedChecklistAdoptionEvidence {
                    validated_failed_pairs: &validated_failed_pairs,
                    review_receipt_sha256: &"c".repeat(64),
                },
                &wrong_scope_prior,
                &wrong_scope_direction,
            )
            .is_err()
    );
    assert_eq!(wrong_scope_adoption, bounded.clone());

    positive::adoption_keeps_qa_history_gate(
        bounded,
        proposal,
        validated_failed_pairs,
        prior_direction,
    );
}
