use crate::core::implementation::Report;

#[derive(Debug)]
pub(crate) struct ChecklistMarkerRejection(pub(crate) String);

impl std::fmt::Display for ChecklistMarkerRejection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ChecklistMarkerRejection {}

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
    } else if !repair.is_runtime_qa()
        && crate::core::implementation::repair_checklist::items(direction, latest_decision_uid)?
            .is_some()
        && crate::core::implementation::repair_checklist::requires_new_rust_tests(direction)
    {
        validate_single_checklist_work_evidence(report, &repair.work_id)?;
    }
    validate_direction_checklist_evidence(report, direction, latest_decision_uid)
}

fn validate_single_checklist_work_evidence(report: &Report, work_id: &str) -> anyhow::Result<()> {
    let marker = format!("work_id={work_id}");
    let mut count = 0usize;
    let mut substantive = false;
    let mut separate_row = true;
    for criterion in &report.acceptance_criteria {
        let tokens = criterion.evidence.split_whitespace().collect::<Vec<_>>();
        for (index, _) in tokens
            .iter()
            .enumerate()
            .filter(|(_, token)| **token == marker)
        {
            count += 1;
            separate_row &= index == 0
                && tokens
                    .iter()
                    .filter(|token| token.starts_with("work_id="))
                    .count()
                    == 1
                && !tokens
                    .iter()
                    .any(|token| token.starts_with("direction_item="));
            substantive |= tokens[index + 1..]
                .iter()
                .filter(|token| {
                    !token.starts_with("work_id=") && !token.starts_with("direction_item=")
                })
                .flat_map(|token| token.chars())
                .filter(|ch| ch.is_alphanumeric())
                .count()
                >= 12;
        }
    }
    anyhow::ensure!(
        count == 1 && substantive && separate_row,
        "Checklist repair report needs exactly one standalone work_id marker with separate substantive acceptance_criteria evidence for its assigned finding"
    );
    Ok(())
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
    let stacked_markers = report.acceptance_criteria.iter().any(|criterion| {
        criterion
            .evidence
            .split_whitespace()
            .collect::<Vec<_>>()
            .windows(2)
            .any(|pair| {
                (pair[0].starts_with("direction_item=") || pair[0].starts_with("work_id="))
                    && (pair[1].starts_with("direction_item=") || pair[1].starts_with("work_id="))
            })
    });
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
    if !missing.is_empty() || !duplicate.is_empty() {
        return Err(ChecklistMarkerRejection(format!(
        "Checklist evidence needs one standalone direction_item=<decision-uuid>/<number> token at the start of each item's evidence, followed by separate substantive acceptance_criteria evidence for each required item; missing or empty items: [{}]; duplicate items: [{}].{} Recheck each missing item against the actual production boundary and requested behavior, implement any missing in-scope behavior, and report the specific file and test result or concrete observation for each item. Do not only reformat this report. In acceptance_criteria, make separate entries for each work_id and direction_item, repeating the criterion string when needed; each entry's evidence begins with exactly one marker, followed immediately by substantive item-specific evidence. Do not stack markers. Do not rely on generic existing-suite pass claims, or rerun unchanged successful focused checks solely to fix marker formatting.",
        missing.join(", "),
        duplicate.join(", "),
        if stacked_markers {
            " Adjacent stacked markers were detected; split them into separate acceptance_criteria entries."
        } else {
            ""
        }
        )).into());
    }
    Ok(())
}

#[cfg(test)]
mod batch_evidence_tests;
