use super::CorrectivePlanItemV1;

impl CorrectivePlanItemV1 {
    /// Serializes and validates the operator's checklist using the same parser
    /// used by lifecycle authorization and dispatch.
    pub fn direction_text(instructions: &[String]) -> anyhow::Result<String> {
        anyhow::ensure!(
            (2..=12).contains(&instructions.len()),
            "A corrective plan requires 2 to 12 ordered checklist items"
        );
        anyhow::ensure!(
            instructions.iter().all(|item| {
                !item.trim().is_empty()
                    && item.len() <= 2_048
                    && !item.contains('\0')
                    && item
                        .split_whitespace()
                        .all(|token| token != "repair-checklist" && !token.starts_with("item-"))
            }),
            "Corrective checklist items contain invalid or reserved syntax"
        );
        let checklist = instructions
            .iter()
            .enumerate()
            .map(|(index, item)| format!("item-{} {}", index + 1, item.trim()))
            .collect::<Vec<_>>()
            .join(" ");
        let text = format!("repair-checklist {checklist}");
        Self::parse_direction("00000000-0000-4000-8000-000000000001", &text)?;
        Ok(text)
    }

    /// Parses the operator's raw repair checklist and assigns stable item IDs.
    pub fn parse_direction(
        decision_uid: &str,
        text: &str,
    ) -> anyhow::Result<Vec<CorrectivePlanItemV1>> {
        anyhow::ensure!(
            uuid::Uuid::parse_str(decision_uid).is_ok(),
            "Corrective plan decision identity is invalid"
        );
        anyhow::ensure!(
            text.len() <= 8_000 && text.starts_with("repair-checklist "),
            "Corrective plan must be a raw repair-checklist direction without a prefix"
        );

        let direction = checklist_direction(decision_uid, text)?;
        let parsed = crate::core::implementation::repair_checklist::items(
            Some(&direction),
            Some(decision_uid),
        )?;
        anyhow::ensure!(parsed.is_some(), "Corrective plan checklist is missing");

        let mut cursor = 0;
        let tokens = text
            .split_whitespace()
            .map(|token| {
                let start = cursor + text[cursor..].find(token).unwrap_or_default();
                cursor = start + token.len();
                (start, cursor, token)
            })
            .collect::<Vec<_>>();
        let markers = tokens
            .iter()
            .filter(|(_, _, token)| token.starts_with("item-"))
            .map(|(start, end, token)| (*start, *end, *token))
            .collect::<Vec<_>>();
        anyhow::ensure!(
            (2..=12).contains(&markers.len()),
            "Corrective plan requires 2 to 12 ordered checklist items"
        );
        let mut items = Vec::with_capacity(markers.len());
        for (index, (marker_start, marker_end, marker)) in markers.iter().copied().enumerate() {
            anyhow::ensure!(
                text[..marker_start].ends_with(char::is_whitespace),
                "Checklist item markers must be standalone tokens"
            );
            let expected = format!("item-{}", index + 1);
            anyhow::ensure!(
                marker == expected,
                "Corrective plan items must be unique and ordered from item-1"
            );
            let instruction_start = marker_end;
            let instruction_end = markers
                .get(index + 1)
                .map(|(start, _, _)| *start)
                .unwrap_or(text.len());
            let instruction = text[instruction_start..instruction_end].trim();
            anyhow::ensure!(
                !instruction.is_empty()
                    && instruction.len() <= 2_048
                    && !instruction.contains('\0'),
                "Corrective plan instructions must be nonempty and at most 2048 bytes"
            );
            let ordinal = (index + 1).to_string();
            let name = format!("koolade:corrective-plan:{decision_uid}:{ordinal}");
            items.push(CorrectivePlanItemV1 {
                item_uid: uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, name.as_bytes())
                    .hyphenated()
                    .to_string(),
                instruction: instruction.to_owned(),
            });
        }
        anyhow::ensure!(
            items
                .iter()
                .map(|item| item.instruction.len())
                .sum::<usize>()
                <= 8_000,
            "Corrective plan instructions exceed 8000 bytes"
        );
        Ok(items)
    }
}

fn checklist_direction(
    decision_uid: &str,
    text: &str,
) -> anyhow::Result<crate::core::planning_work::TaskDecisionRecordV1> {
    use crate::core::lifecycle::GateActor;
    use crate::core::planning_work::{
        TaskDecisionAuthorityReceiptV1, TaskDecisionRecordV1, TaskDecisionSourceV1,
        TaskDecisionStatusV1,
    };
    use sha2::Digest as _;

    let blank = "00000000-0000-4000-8000-000000000001";
    let text_hash = format!("{:x}", sha2::Sha256::digest(text.as_bytes()));
    let receipt = TaskDecisionAuthorityReceiptV1 {
        schema_version: 1,
        receipt_uid: blank.into(),
        task_uid: blank.into(),
        task_intent_uid: blank.into(),
        feature_uid: blank.into(),
        task_spec_sha256: "a".repeat(64),
        approved_plan_sha256: "b".repeat(64),
        source_context_sha256: "c".repeat(64),
        source_message_id: "corrective-plan-parser".into(),
        subject_sha256: text_hash,
        recorded_at_unix_ms: 1,
    };
    let direction = TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid: decision_uid.into(),
        task_uid: blank.into(),
        task_intent_uid: blank.into(),
        task_intent_cycle_uid: None,
        feature_uid: blank.into(),
        task_spec_sha256: "a".repeat(64),
        approved_plan_sha256: "b".repeat(64),
        source_message_id: "corrective-plan-parser".into(),
        source_context_sha256: "c".repeat(64),
        source: TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: GateActor::User,
        authorization_receipt: receipt,
        affected_requirement_ids: Vec::new(),
        created_at_unix_ms: 1,
        created_revision: 1,
        status: TaskDecisionStatusV1::Active,
        text: text.into(),
    };
    direction.validate()?;
    Ok(direction)
}

#[cfg(test)]
mod tests {
    use super::CorrectivePlanItemV1;

    const DECISION_UID: &str = "00000000-0000-4000-8000-000000000001";

    #[test]
    fn embedded_item_substrings_are_instruction_text_not_markers() {
        let instructions = vec!["checklist-item-specific guidance".into(), "verify".into()];
        let direction = CorrectivePlanItemV1::direction_text(&instructions).unwrap();
        let parsed = CorrectivePlanItemV1::parse_direction(DECISION_UID, &direction).unwrap();
        assert_eq!(
            parsed
                .iter()
                .map(|item| item.instruction.as_str())
                .collect::<Vec<_>>(),
            ["checklist-item-specific guidance", "verify"]
        );
    }

    #[test]
    fn serialized_checklist_must_fit_actual_direction_limit() {
        let instructions = vec!["x".repeat(2_048); 4];
        assert!(CorrectivePlanItemV1::direction_text(&instructions).is_err());
    }

    #[test]
    fn canonical_marker_tokens_remain_reserved_in_instructions() {
        let instructions = vec!["item-foo is reserved".into(), "verify".into()];
        assert!(CorrectivePlanItemV1::direction_text(&instructions).is_err());
    }
}
