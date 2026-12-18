use crate::core::implementation::Report;

pub(in crate::core::implementation::verification::prepare) fn validate_batch_work_evidence(
    report: &Report,
    repair: &crate::core::implementation::ManagerRepairContextV1,
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<()> {
    if repair.is_runtime_qa() {
        return Ok(());
    }
    if !repair.code_review_findings.is_empty() {
        let assigned = std::iter::once(repair.work_id.as_str()).chain(
            repair
                .code_review_findings
                .iter()
                .map(|finding| finding.work_id.as_str()),
        );
        let mut missing = Vec::new();
        let mut duplicate = Vec::new();
        for work_id in assigned {
            let token = format!("work_id={work_id}");
            let mut count = 0usize;
            let mut substantive = false;
            for criterion in &report.acceptance_criteria {
                let parts = criterion.evidence.split_whitespace().collect::<Vec<_>>();
                for (index, _) in parts.iter().enumerate().filter(|(_, part)| **part == token) {
                    count += 1;
                    let end = parts[index + 1..]
                        .iter()
                        .position(|part| {
                            part.starts_with("work_id=") || part.starts_with("direction_item=")
                        })
                        .map_or(parts.len(), |offset| index + 1 + offset);
                    substantive |= parts[index + 1..end]
                        .iter()
                        .filter(|part| {
                            !part.starts_with("work_id=") && !part.starts_with("direction_item=")
                        })
                        .flat_map(|part| part.chars())
                        .filter(|ch| ch.is_alphanumeric())
                        .count()
                        >= 12;
                }
            }
            if count == 0 {
                missing.push(work_id.to_owned());
            } else if count > 1 {
                duplicate.push(work_id.to_owned());
            } else if !substantive {
                missing.push(work_id.to_owned());
            }
        }
        anyhow::ensure!(
            duplicate.is_empty() && missing.is_empty(),
            "Multi-finding code-review report needs one exact work_id token and substantive acceptance_criteria evidence for each assigned item; missing IDs: [{}]; duplicate IDs: [{}]",
            missing.join(", "),
            duplicate.join(", ")
        );
    }
    validate_direction_checklist_evidence(report, direction, latest_decision_uid)
}

pub(crate) fn validate_direction_checklist_evidence(
    report: &Report,
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<()> {
    let Some(items) =
        crate::core::implementation::repair_checklist::items(direction, latest_decision_uid)?
    else {
        return Ok(());
    };
    let decision_uid =
        latest_decision_uid.ok_or_else(|| anyhow::anyhow!("Checklist has no decision UID"))?;
    let allowed = items
        .iter()
        .map(|number| format!("direction_item={decision_uid}/{number}"))
        .collect::<std::collections::HashSet<_>>();
    let has_misleading = report
        .acceptance_criteria
        .iter()
        .flat_map(|criterion| criterion.evidence.split_whitespace())
        .any(|token| token.starts_with("direction_item=") && !allowed.contains(token));
    anyhow::ensure!(
        !has_misleading,
        "Checklist evidence contains a misleading or out-of-scope direction_item marker. Use only the exact markers in this assignment."
    );
    let mut missing = Vec::new();
    let mut duplicate = Vec::new();
    for number in items {
        let token = format!("direction_item={decision_uid}/{number}");
        let mut count = 0usize;
        let mut substantive = false;
        for criterion in &report.acceptance_criteria {
            let parts = criterion.evidence.split_whitespace().collect::<Vec<_>>();
            for (index, _) in parts.iter().enumerate().filter(|(_, part)| **part == token) {
                count += 1;
                let end = parts[index + 1..]
                    .iter()
                    .position(|part| {
                        part.starts_with("direction_item=") || part.starts_with("work_id=")
                    })
                    .map_or(parts.len(), |offset| index + 1 + offset);
                substantive |= parts[index + 1..end]
                    .iter()
                    .filter(|part| !part.starts_with("work_id="))
                    .flat_map(|part| part.chars())
                    .filter(|ch| ch.is_alphanumeric())
                    .count()
                    >= 12;
            }
        }
        if count == 0 || !substantive {
            missing.push(number.to_string());
        } else if count > 1 {
            duplicate.push(number.to_string());
        }
    }
    anyhow::ensure!(
        missing.is_empty() && duplicate.is_empty(),
        "Checklist evidence needs one standalone direction_item=<decision-uuid>/<number> token at the start of each item's evidence, followed by separate substantive acceptance_criteria evidence for each required item; missing or empty items: [{}]; duplicate items: [{}]. Recheck each missing item against the actual production behavior, implement any missing in-scope behavior, then report the specific file and test result or concrete observation. Do not only reformat this report.",
        missing.join(", "),
        duplicate.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod batch_evidence_tests {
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

    const FIRST: &str = "00000000-0000-4000-8000-000000000001";
    const SECOND: &str = "00000000-0000-4000-8000-000000000002";

    #[test]
    fn rejects_partial_batch_evidence_and_accepts_all_work_ids() {
        let repair = repair();
        assert!(validate_batch_work_evidence(
            &report(&format!("work_id={FIRST} Fixed the first assigned finding with a focused regression check.")),
            &repair, None, None
        )
        .unwrap_err()
        .to_string()
        .contains(SECOND));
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
        validate_batch_work_evidence(&report(&valid), &repair, Some(&direction), Some(uid))
            .unwrap();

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
        let error = validate_direction_checklist_evidence(&partial, Some(&direction), Some(uid))
            .unwrap_err()
            .to_string();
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
}
