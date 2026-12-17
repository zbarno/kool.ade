use super::catalog::code_reviews::{self, FindingTarget};

/// Return only current blocking review finding IDs for a planning item.
/// The catalog stays private to Manager while approval validation can use its
/// validated, receipt-bound targets.
pub(crate) fn current_blocking_review_finding_ids(
    project: &crate::app::session::Project,
    ticket: &str,
    planning_item_uid: &str,
    summary: &crate::core::implementation::ManagerCodeReviewFindings,
) -> Result<Vec<String>, String> {
    let current = code_reviews::current_findings(project)?;
    let planning_state = project.implementation_states.values().any(|state| {
        state.ticket == ticket && state.task_uid.as_deref() == Some(planning_item_uid)
    });
    if !planning_state {
        return Ok(Vec::new());
    }
    let receipt_binding = code_reviews::receipt_binding(summary);
    Ok(current
        .into_iter()
        .filter(|(_, target)| {
            current_blocking_target(
                target,
                planning_item_uid,
                &summary.subject_hash,
                &receipt_binding,
            )
        })
        .map(|(_, target)| target.finding_id)
        .collect())
}

fn current_blocking_target(
    target: &FindingTarget,
    planning_item_uid: &str,
    subject_sha256: &str,
    receipt_binding: &str,
) -> bool {
    target.task_uid == planning_item_uid
        && target.subject_hash == subject_sha256
        && target.scope == crate::harness::prompt_catalog::FindingScopeV1::Blocking
        && target.receipt_binding == receipt_binding
}

#[cfg(test)]
mod tests {
    use super::{FindingTarget, current_blocking_target};

    #[test]
    fn finding_eligibility_uses_planning_identity_and_current_review_scope() {
        let target = |task_uid: &str, scope, receipt_binding: &str| FindingTarget {
            task_uid: task_uid.into(),
            feature_uid: "synthetic-feature".into(),
            subject_hash: "b".repeat(64),
            finding_id: "finding-1".into(),
            finding_fingerprint: "c".repeat(64),
            scope,
            receipt_binding: receipt_binding.into(),
        };
        let current = target(
            "planning-item-uid",
            crate::harness::prompt_catalog::FindingScopeV1::Blocking,
            "receipt-current",
        );
        assert!(current_blocking_target(
            &current,
            "planning-item-uid",
            &"b".repeat(64),
            "receipt-current"
        ));
        assert!(!current_blocking_target(
            &current,
            "lifecycle-task-uid",
            &"b".repeat(64),
            "receipt-current"
        ));
        assert!(!current_blocking_target(
            &target(
                "planning-item-uid",
                crate::harness::prompt_catalog::FindingScopeV1::NonBlocking,
                "receipt-current"
            ),
            "planning-item-uid",
            &"b".repeat(64),
            "receipt-current"
        ));
        assert!(!current_blocking_target(
            &target(
                "planning-item-uid",
                crate::harness::prompt_catalog::FindingScopeV1::Blocking,
                "receipt-stale"
            ),
            "planning-item-uid",
            &"b".repeat(64),
            "receipt-current"
        ));
    }
}
