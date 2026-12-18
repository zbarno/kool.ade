/// Optional syntax is standalone `repair-checklist` plus contiguous `item-1`..`item-N`
/// tokens (2 <= N <= 12), read only from the latest validated direction's text.
pub(crate) fn items(
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<Option<Vec<u8>>> {
    let Some(direction) = direction else {
        return Ok(None);
    };
    direction.validate()?;
    anyhow::ensure!(
        direction.status == crate::core::planning_work::TaskDecisionStatusV1::Active,
        "Checklist direction is not active"
    );
    anyhow::ensure!(
        Some(direction.decision_uid.as_str()) == latest_decision_uid,
        "Checklist direction is not the latest validated decision"
    );
    let tokens = direction.text.split_whitespace().collect::<Vec<_>>();
    let triggers = tokens
        .iter()
        .enumerate()
        .filter_map(|(index, token)| (*token == "repair-checklist").then_some(index))
        .collect::<Vec<_>>();
    if triggers.is_empty() {
        return Ok(None);
    }
    anyhow::ensure!(
        triggers.len() == 1,
        "Use repair-checklist exactly once in the latest direction"
    );
    let trigger = triggers[0];
    let mut numbers = Vec::new();
    for (index, token) in tokens.into_iter().enumerate() {
        if token.starts_with("item-") {
            anyhow::ensure!(
                index > trigger,
                "Checklist item tokens must follow repair-checklist"
            );
            let suffix = token.strip_prefix("item-").unwrap_or_default();
            let number = suffix.parse::<u8>().map_err(|_| {
                anyhow::anyhow!(
                    "Invalid checklist item token; use canonical item-1 through item-12"
                )
            })?;
            anyhow::ensure!(
                suffix.bytes().all(|b| b.is_ascii_digit())
                    && (1..=12).contains(&number)
                    && suffix == number.to_string(),
                "Invalid checklist item token; use canonical standalone item-1 through item-12"
            );
            numbers.push(number);
        }
    }
    numbers.sort_unstable();
    anyhow::ensure!(
        (2..=12).contains(&numbers.len())
            && numbers
                .iter()
                .enumerate()
                .all(|(i, n)| *n as usize == i + 1),
        "repair-checklist requires unique contiguous standalone tokens item-1 through item-N, with N from 2 to 12"
    );
    Ok(Some(numbers))
}

pub(crate) fn requires_new_rust_tests(
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
) -> bool {
    direction.is_some_and(|direction| {
        direction
            .text
            .split_whitespace()
            .any(|token| token == "require-new-rust-tests")
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn direction(text: &str) -> crate::core::planning_work::TaskDecisionRecordV1 {
        use crate::core::planning_work::TaskDecisionRecordV1;
        use sha2::Digest as _;
        let task = "00000000-0000-4000-8000-000000000010";
        let mut value: TaskDecisionRecordV1 = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "decisionUid": "00000000-0000-4000-8000-000000000011", "taskUid": task,
            "taskIntentUid": "00000000-0000-4000-8000-000000000012", "taskIntentCycleUid": null,
            "featureUid": "00000000-0000-4000-8000-000000000013", "taskSpecSha256": "a".repeat(64),
            "approvedPlanSha256": "b".repeat(64), "sourceMessageId": "direction-message", "sourceContextSha256": "c".repeat(64),
            "source": "explicit_implementation_direction", "authority": "user", "authorizationReceipt": {
                "schemaVersion": 1, "receiptUid": "00000000-0000-4000-8000-000000000014", "taskUid": task,
                "taskIntentUid": "00000000-0000-4000-8000-000000000012", "featureUid": "00000000-0000-4000-8000-000000000013",
                "taskSpecSha256": "a".repeat(64), "approvedPlanSha256": "b".repeat(64), "sourceContextSha256": "c".repeat(64),
                "sourceMessageId": "direction-message", "subjectSha256": "", "recordedAtUnixMs": 1
            }, "affectedRequirementIds": [], "createdAtUnixMs": 1, "createdRevision": 1, "status": "active", "text": text
        })).unwrap();
        value.authorization_receipt.subject_sha256 =
            format!("{:x}", sha2::Sha256::digest(text.as_bytes()));
        value
    }

    #[test]
    fn parses_only_current_exact_contiguous_checklist_tokens() {
        let uid = "00000000-0000-4000-8000-000000000011";
        assert_eq!(
            items(
                Some(&direction("fix issues repair-checklist item-1 item-2")),
                Some(uid)
            )
            .unwrap(),
            Some(vec![1, 2])
        );
        assert_eq!(
            items(Some(&direction("item-1 item-2")), Some(uid)).unwrap(),
            None
        );
        assert!(
            items(
                Some(&direction("repair-checklist item-1 item-3")),
                Some(uid)
            )
            .is_err()
        );
        assert!(
            items(
                Some(&direction("repair-checklist item-1 item-2,")),
                Some(uid)
            )
            .is_err()
        );
        assert!(
            items(
                Some(&direction("repair-checklist item-1 item-1")),
                Some(uid)
            )
            .is_err()
        );
        assert!(
            items(
                Some(&direction("repair-checklist item-1 item-13")),
                Some(uid)
            )
            .is_err()
        );
        assert!(
            items(
                Some(&direction("repair-checklist item-01 item-2")),
                Some(uid)
            )
            .is_err()
        );
        assert!(
            items(
                Some(&direction("repair-checklist item-1 item-2")),
                Some("00000000-0000-4000-8000-000000000099")
            )
            .is_err()
        );
    }
}
