//! Strict response contract for focused planning-feature conversations.

pub(crate) const MAX_LINKED_FEATURE_BYTES: usize = 64 * 1024;

pub(crate) fn canonical_feature_body(
    store: &crate::artifacts::planning_store::PlanningStore,
    feature_id: &str,
    feature_uid: &str,
    expected_revision: Option<&str>,
    expected_hash: Option<&str>,
) -> Result<String, String> {
    if expected_revision.is_some() != expected_hash.is_some() {
        return Err(format!(
            "canonical feature {feature_id} requires both confirmed plan revision and content hash"
        ));
    }
    let body =
        crate::artifacts::product_docs::current_document(store, &format!("feature:{feature_id}"))
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("canonical feature {feature_id} is unavailable"))?;
    let identity = crate::domain::ArtifactIdentity::from_markdown(&body)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("canonical feature {feature_id} has no identity"))?;
    if identity.display_id != feature_id || identity.uid != feature_uid {
        return Err(format!(
            "canonical feature {feature_id} does not match the linked UID"
        ));
    }
    if let (Some(expected_revision), Some(expected_hash)) = (expected_revision, expected_hash) {
        let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
            store,
            feature_id,
            &identity,
            &body,
            &crate::core::workflow::feature_contract(&body),
        )?;
        if snapshot.spec_revision != expected_revision || snapshot.content_hash != expected_hash {
            return Err(format!(
                "canonical feature {feature_id} no longer matches the confirmed plan revision and content hash"
            ));
        }
    }
    if body.len() > MAX_LINKED_FEATURE_BYTES {
        return Err(format!(
            "canonical feature {feature_id} exceeds the prompt cap"
        ));
    }
    Ok(body)
}

pub(crate) fn linked_feature_context_for_item(
    store: &crate::artifacts::planning_store::PlanningStore,
    feature_id: &str,
    feature_uid: &str,
    expected_revision: Option<&str>,
    expected_hash: Option<&str>,
) -> Result<String, String> {
    let document = canonical_feature_body(
        store,
        feature_id,
        feature_uid,
        expected_revision,
        expected_hash,
    )?;
    Ok(format!(
        "Feature {feature_id} (immutable UID {feature_uid}; {} bytes):\n{document}",
        document.len()
    ))
}

pub(super) fn for_work(
    state: &crate::core::state::PlannerState,
    work: &crate::core::planning_work::Work,
    context: &str,
    history: &str,
    message: &str,
    include_linked_feature: bool,
) -> String {
    let context = format!(
        "{context}\nTask-specific guidance: {}\nAuthoritative linked feature: {:?}; immutable UID: {:?}. If no feature is linked, this task has no existing feature approval control. Never reuse another task's feature ID from conversation history or the global interview. A next-feature ID is only a candidate for new work. Do not promise an approval control for a Draft feature or after a rejected update.",
        work.kind.planning_guidance(),
        work.feature_id,
        work.feature_uid
    );
    let brief = if work.feature_id.is_some()
        && work.feature_id.as_deref() == state.active_feature.as_ref().map(|(id, _)| id.as_str())
        && crate::artifacts::product_docs::active_feature_for_workflow_in(
            &state.active_features,
            &state.workflow,
        )
        .as_ref()
        .is_some_and(|(owner, _)| Some(owner) == work.feature_id.as_ref())
    {
        serde_json::to_string_pretty(&state.workflow.brief).unwrap_or_default()
    } else {
        "null".into()
    };
    let linked_feature = if include_linked_feature {
        linked_feature_context(work, state)
    } else {
        "No canonical feature body is included in read-only task chat.".into()
    };
    build(
        &context,
        &brief,
        &linked_feature,
        history,
        message,
        crate::artifacts::product_docs::next_feature_id(&state.planning_store),
    )
}

pub(super) fn build(
    context: &str,
    current_brief: &str,
    linked_feature: &str,
    history: &str,
    message: &str,
    next_feature_id: String,
) -> String {
    format!(
        "Continue this typed planning task using the validated Kool.ad/e document and board-item contract. Resolve Agent-owned questions from evidence. Record every currently actionable Human/Review decision as its own board item, including concrete consequences and recommendation rationale; create independent items together and set blocked_by for dependent choices that must wait. Never leave an actionable question only in assistant_message. Compare each proposed item with supplied open items and items in this response; never create a second item for the same decision under different wording or scope. When multiple independent items are on the board, say they can be answered in any order; do not imply that one gates the others. Keep next_question_id null for new items and do not ask the user in assistant_message to answer only one independent item. Record only unresolved questions, ambiguities, or assumptions as new items. Do not create a new item merely to restate an approved decision or an assumption already recorded in the feature. Keep each specification concise: write each fact once in its best-fit section, omit generic boilerplate, and do not copy the user request as a second specification. Next feature ID for genuinely new work: {next_feature_id}. Never write files directly.\n\
         Return exactly one fenced JSON object with schema_version 2 and only these top-level fields: assistant_message, change_summary, document_updates, open_items_added, open_items_updated, open_items_resolved, next_question_id, requested_action, and interview when updating the task plan. Do not wrap the response in mode, phase, result, updated_specification, or other workflow fields. Each document_updates entry must contain document_id and the full replacement content; include typed status only for an intentional feature lifecycle transition. open_items_resolved must be an array of ID strings, never item objects. Use empty arrays for unchanged collections and requested_action null when no application action is requested. If the canonical linked feature context says UNAVAILABLE, do not return a replacement for that feature. To enable task generation after finishing a feature, also return the full interview object with featureName, problem, goal, targetUsers, intendedOutcome, successCriteria, inScope, outOfScope, constraints, readyForTasks=true; set featureName to this feature and preserve its approved scope.\n\
         === FEATURE CONTEXT ===\n{context}\n\
         === CURRENT CANONICAL LINKED FEATURE ===\n{linked_feature}\n\
         === CURRENT TASK PLAN (interview JSON) ===\n{current_brief}\n\
         === THIS FEATURE CONVERSATION ===\n{history}\n\
         === USER REPLY ===\n{message}"
    )
}

fn linked_feature_context(
    work: &crate::core::planning_work::Work,
    state: &crate::core::state::PlannerState,
) -> String {
    let (Some(feature_id), Some(feature_uid)) = (&work.feature_id, &work.feature_uid) else {
        return "No exact immutable feature link is recorded for this task; do not replace an existing feature.".into();
    };
    let confirmation = work.plan_confirmation.as_ref();
    linked_feature_context_for_item(
        &state.planning_store,
        feature_id,
        feature_uid,
        confirmation.map(|value| value.snapshot_spec_revision.as_str()),
        confirmation.map(|value| value.snapshot_content_hash.as_str()),
    )
    .unwrap_or_else(|error| format!("UNAVAILABLE: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlinked_work_cannot_inherit_another_tasks_interview() {
        let temp = tempfile::tempdir().unwrap();
        let mut state = crate::core::state::PlannerState::load(temp.path()).unwrap();
        state.workflow.brief = Some(crate::core::workflow::InterviewBrief {
            feature_name: "UNRELATED FEATURE INTERVIEW".into(),
            ..Default::default()
        });
        state.active_feature = Some(("F7".into(), "Unrelated feature".into()));
        let mut work = crate::core::planning_work::Work::new(
            "task:unlinked".into(),
            "Reorder board".into(),
            "Reorder lanes".into(),
            "".into(),
        );
        let prompt = for_work(
            &state,
            &work,
            "Reorder board",
            "",
            "Where is approval?",
            false,
        );
        assert!(!prompt.contains("UNRELATED FEATURE INTERVIEW"));
        assert!(prompt.contains("Authoritative linked feature: None"));
        assert!(prompt.contains("has no existing feature approval control"));

        let unrelated = (
            "F7".to_owned(),
            "# F7: Unrelated feature interview".to_owned(),
        );
        let selected = ("F8".to_owned(), "# F8: Reorder board".to_owned());
        state.active_features = vec![unrelated.clone(), selected.clone()];
        state.active_feature = Some(selected);
        work.feature_id = Some("F8".into());
        assert!(
            !for_work(&state, &work, "", "", "", false).contains("UNRELATED FEATURE INTERVIEW")
        );
        state.active_feature = Some(unrelated);
        work.feature_id = Some("F7".into());
        assert!(for_work(&state, &work, "", "", "", false).contains("UNRELATED FEATURE INTERVIEW"));
    }

    #[test]
    fn feature_planning_prompt_requires_the_application_wire_shape() {
        let prompt = build(
            "Feature F7",
            "{}",
            "current feature",
            "",
            "Set status to Ready",
            "F8".into(),
        );
        assert!(prompt.contains("schema_version 2"));
        assert!(prompt.contains("only these top-level fields"));
        assert!(prompt.contains("full replacement content"));
        assert!(prompt.contains("interview when updating the task plan"));
        assert!(prompt.contains("readyForTasks=true"));
        assert!(prompt.contains("open_items_resolved must be an array of ID strings"));
        assert!(prompt.contains("Do not wrap the response in mode, phase, result"));
        assert!(prompt.contains("Record only unresolved questions, ambiguities, or assumptions"));
        assert!(prompt.contains("Do not create a new item merely to restate an approved decision"));
        assert!(prompt.contains("never create a second item for the same decision"));
        assert!(prompt.contains(
            "do not ask the user in assistant_message to answer only one independent item"
        ));
        assert!(!prompt.contains("updated_specification as a top-level field"));
    }
}
