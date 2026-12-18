use super::*;

fn repair() -> crate::core::implementation::ManagerRepairContextV1 {
    crate::core::implementation::ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: "00000000-0000-4000-8000-000000000010".into(),
        finding_id: "finding-one".into(),
        finding_fingerprint: None,
        reviewed_subject_hash: "a".repeat(64),
        reviewed_head_sha: "b".repeat(40),
        evidence_ref: format!("code-review-finding:{}", "c".repeat(24)),
        manager_reason: "A sufficiently detailed reason".into(),
        finding_record: "finding record".into(),
        reviewed_receipt_binding: Some("d".repeat(64)),
        code_review_findings: vec![
            crate::core::implementation::ManagerCodeReviewRepairFindingV1 {
                work_id: "00000000-0000-4000-8000-000000000002".into(),
                finding_id: "finding-two".into(),
                finding_fingerprint: "e".repeat(64),
                evidence_ref: format!("code-review-finding:{}", "f".repeat(24)),
                manager_reason: "Another sufficiently detailed reason".into(),
                finding_record: "another finding record".into(),
            },
        ],
    }
}

fn report(evidence: &str) -> Report {
    Report {
        status: crate::core::implementation::report::ReportStatus::Complete,
        blocker_disposition: crate::core::implementation::report::BlockerDisposition::None,
        summary: "Repair is complete".into(),
        acceptance_criteria: vec![crate::core::implementation::report::Criterion {
            criterion: "Ticket criterion remains unchanged".into(),
            evidence: evidence.into(),
        }],
        verification: vec!["cargo test".into()],
        remaining: Vec::new(),
        human_choices: Vec::new(),
    }
}

fn report_entries(evidence: &[&str]) -> Report {
    let mut report = report("");
    report.acceptance_criteria = evidence
        .iter()
        .map(|evidence| crate::core::implementation::report::Criterion {
            criterion: "Same approved criterion".into(),
            evidence: (*evidence).into(),
        })
        .collect();
    report
}

const FIRST: &str = "00000000-0000-4000-8000-000000000001";
const SECOND: &str = "00000000-0000-4000-8000-000000000002";

#[test]
fn rejects_partial_batch_evidence_and_accepts_all_work_ids() {
    let repair = repair();
    assert!(
        validate_batch_work_evidence(
            &report(&format!(
                "work_id={FIRST} Fixed the first assigned finding with a focused regression check."
            )),
            &repair,
            None,
            None
        )
        .unwrap_err()
        .to_string()
        .contains(SECOND)
    );
    validate_batch_work_evidence(
        &report(&format!("work_id={FIRST} Fixed first assigned finding with focused regression evidence. work_id={SECOND} Fixed second assigned finding with focused regression evidence.")),
        &repair, None, None,
    )
    .unwrap();
}

#[test]
fn rejects_duplicate_ids_and_substring_only_ids() {
    let repair = repair();
    let duplicate = format!(
        "work_id={FIRST} First finding evidence is substantive. work_id={FIRST} Duplicate first finding evidence. work_id={SECOND} Second finding evidence is substantive."
    );
    assert!(validate_batch_work_evidence(&report(&duplicate), &repair, None, None).is_err());
    let substring = format!(
        "prefixwork_id={FIRST} First finding evidence is substantive. work_id={SECOND} Second finding evidence is substantive."
    );
    assert!(validate_batch_work_evidence(&report(&substring), &repair, None, None).is_err());
}

#[test]
fn each_work_id_requires_its_own_following_proof_segment() {
    let repair = repair();
    let evidence = format!(
        "work_id={FIRST} Fixed both assigned findings with a focused regression check. work_id={SECOND}"
    );
    assert!(
        validate_batch_work_evidence(&report(&evidence), &repair, None, None)
            .unwrap_err()
            .to_string()
            .contains(SECOND)
    );
}

#[test]
fn validates_each_current_direction_item_and_rejects_fake_or_empty_markers() {
    let repair = repair();
    let uid = "00000000-0000-4000-8000-000000000011";
    let direction = crate::core::implementation::repair_checklist::tests::direction(
        "repair-checklist item-1 item-2",
    );
    let valid = format!(
        "work_id={FIRST} First finding has substantive regression evidence. direction_item={uid}/1 The first direction correction is implemented and verified. work_id={SECOND} Second finding has substantive regression evidence. direction_item={uid}/2 The second direction correction is implemented and verified."
    );
    validate_batch_work_evidence(&report(&valid), &repair, Some(&direction), Some(uid)).unwrap();

    let omitted = format!(
        "work_id={FIRST} First finding has substantive regression evidence. direction_item={uid}/1 The first direction correction is implemented and verified. work_id={SECOND} Second finding has substantive regression evidence."
    );
    assert!(
        validate_batch_work_evidence(&report(&omitted), &repair, Some(&direction), Some(uid))
            .is_err()
    );
    let fake = format!(
        "work_id={FIRST} First finding has substantive regression evidence. direction_item={uid}/1 The first direction correction is implemented and verified. work_id={SECOND} Second finding has substantive regression evidence. direction_item=00000000-0000-4000-8000-000000000099/2 The second direction correction is implemented and verified."
    );
    assert!(
        validate_batch_work_evidence(&report(&fake), &repair, Some(&direction), Some(uid))
            .unwrap_err()
            .to_string()
            .contains("misleading")
    );
    let empty = format!(
        "work_id={FIRST} First finding has substantive regression evidence. direction_item={uid}/1 work_id={SECOND} Second finding has substantive regression evidence. direction_item={uid}/2 The second direction correction is implemented and verified."
    );
    assert!(
        validate_batch_work_evidence(&report(&empty), &repair, Some(&direction), Some(uid))
            .is_err()
    );
}

#[test]
fn manager_repair_without_review_findings_still_requires_checklist_markers() {
    let mut repair = repair();
    repair.code_review_findings.clear();
    let uid = "00000000-0000-4000-8000-000000000011";
    let direction = crate::core::implementation::repair_checklist::tests::direction(
        "repair-checklist item-1 item-2",
    );
    let err = validate_batch_work_evidence(
        &report("The repair is complete and the requested behavior was verified."),
        &repair,
        Some(&direction),
        Some(uid),
    )
    .unwrap_err();
    assert!(err.downcast_ref::<ChecklistMarkerRejection>().is_some());
}

#[test]
fn single_checklist_repair_requires_separate_work_id_evidence() {
    let mut repair = repair();
    repair.code_review_findings.clear();
    let uid = "00000000-0000-4000-8000-000000000011";
    let checklist = (1..=6)
        .map(|number| format!("item-{number}"))
        .collect::<Vec<_>>()
        .join(" ");
    let direction = crate::core::implementation::repair_checklist::tests::direction(&format!(
        "repair-checklist {checklist} require-new-rust-tests"
    ));
    let direction_rows = (1..=6)
        .map(|number| {
            format!(
                "direction_item={uid}/{number} Implemented and verified this requested correction."
            )
        })
        .collect::<Vec<_>>();
    let no_work_id = report_entries(
        &direction_rows
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert!(
        validate_batch_work_evidence(&no_work_id, &repair, Some(&direction), Some(uid)).is_err()
    );

    let mut valid_rows = vec![format!(
        "work_id={FIRST} Fixed the assigned finding with focused regression evidence."
    )];
    valid_rows.extend(direction_rows.iter().cloned());
    let valid = report_entries(&valid_rows.iter().map(String::as_str).collect::<Vec<_>>());
    validate_batch_work_evidence(&valid, &repair, Some(&direction), Some(uid)).unwrap();

    let mut shared_rows = vec![format!(
        "work_id={FIRST} Fixed the assigned finding with focused regression evidence. direction_item={uid}/1 Implemented the first correction."
    )];
    shared_rows.extend(direction_rows.iter().skip(1).cloned());
    let shared = report_entries(&shared_rows.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(validate_batch_work_evidence(&shared, &repair, Some(&direction), Some(uid)).is_err());

    let mut wrong_rows = vec![format!(
        "work_id={SECOND} Fixed a finding with focused regression evidence."
    )];
    wrong_rows.extend(direction_rows.iter().cloned());
    let wrong = report_entries(&wrong_rows.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(validate_batch_work_evidence(&wrong, &repair, Some(&direction), Some(uid)).is_err());

    let mut duplicate_rows = vec![
        format!("work_id={FIRST} Fixed the assigned finding with focused regression evidence."),
        format!("work_id={FIRST} Repeated the assigned finding with focused regression evidence."),
    ];
    duplicate_rows.extend(direction_rows);
    let duplicate = report_entries(
        &duplicate_rows
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert!(
        validate_batch_work_evidence(&duplicate, &repair, Some(&direction), Some(uid)).is_err()
    );
}

#[test]
fn forced_author_correction_requires_exact_current_direction_checklist_without_manager() {
    let uid = "00000000-0000-4000-8000-000000000011";
    let direction = crate::core::implementation::repair_checklist::tests::direction(
        "repair-checklist item-1 item-2",
    );
    let valid = report(&format!(
        "direction_item={uid}/1 First correction completed with concrete evidence. direction_item={uid}/2 Second correction completed with concrete evidence."
    ));
    validate_direction_checklist_evidence(&valid, Some(&direction), Some(uid)).unwrap();

    let partial = report(&format!(
        "direction_item={uid}/1 First correction completed with concrete evidence."
    ));
    let error =
        validate_direction_checklist_evidence(&partial, Some(&direction), Some(uid)).unwrap_err();
    assert!(error.downcast_ref::<ChecklistMarkerRejection>().is_some());
    let error = error.to_string();
    assert!(error.contains("at the start of each item's evidence"));
    assert!(error.contains("implement any missing in-scope behavior"));
    assert!(error.contains("Do not only reformat this report"));
    assert!(
        validate_direction_checklist_evidence(
            &valid,
            Some(&direction),
            Some("00000000-0000-4000-8000-000000000099")
        )
        .is_err()
    );
}

#[test]
fn stacked_markers_get_actionable_feedback_and_separate_entries_pass() {
    let repair = repair();
    let uid = "00000000-0000-4000-8000-000000000011";
    let direction = crate::core::implementation::repair_checklist::tests::direction(
        "repair-checklist item-1 item-2",
    );
    let mixed = report_entries(&[
        &format!(
            "direction_item={uid}/1\nwork_id={FIRST} First assigned behavior was corrected and checked."
        ),
        &format!("work_id={SECOND} Second assigned behavior was corrected and checked."),
        &format!("direction_item={uid}/2 Second direction behavior was implemented and verified."),
    ]);
    let error = validate_batch_work_evidence(&mixed, &repair, Some(&direction), Some(uid))
        .unwrap_err()
        .to_string();
    assert!(error.contains("Adjacent stacked markers were detected"));
    assert!(error.contains("separate entries"));
    assert!(error.contains("production boundary and requested behavior"));
    assert!(error.contains("rerun unchanged successful focused checks"));

    let separate = report_entries(&[
        &format!("work_id={FIRST} Fixed this assigned finding with a focused check."),
        &format!("direction_item={uid}/1 Implemented and verified the scoped correction."),
        &format!("work_id={SECOND} Fixed this finding with a focused regression check."),
        &format!("direction_item={uid}/2 Implemented and verified the scoped correction."),
    ]);
    assert_eq!(
        separate.acceptance_criteria[0].criterion,
        separate.acceptance_criteria[1].criterion
    );
    validate_batch_work_evidence(&separate, &repair, Some(&direction), Some(uid)).unwrap();
}
