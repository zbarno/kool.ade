#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct ResolvedGenerationOutcome {
    pub id: String,
    pub status: &'static str,
    pub historical_resolution_outcome_untrusted: String,
}

pub(crate) fn scoped_resolved_outcomes(
    state: &crate::core::state::PlannerState,
    purpose: crate::core::workflow::TurnPurpose,
    task_intent: Option<&crate::core::validation::TaskIntentWorkContext>,
) -> Vec<ResolvedGenerationOutcome> {
    use crate::core::workflow::TurnPurpose;
    if !matches!(
        purpose,
        TurnPurpose::ReviewForGeneration | TurnPurpose::GenerateTasks
    ) {
        return Vec::new();
    }
    let feature = state.active_feature.as_ref();
    let feature_id = feature.map(|(id, _)| id.as_str());
    let feature_identity = feature
        .and_then(|(_, body)| {
            crate::domain::ArtifactIdentity::from_markdown(body)
                .ok()
                .flatten()
        })
        .map(|identity| identity.uid)
        .unwrap_or_default();
    let exact_active_feature = feature_id.is_some_and(|id| {
        state
            .active_features
            .iter()
            .filter(|(active_id, body)| {
                active_id == id
                    && crate::domain::ArtifactIdentity::from_markdown(body)
                        .ok()
                        .flatten()
                        .is_some_and(|identity| identity.uid == feature_identity)
            })
            .count()
            == 1
    });
    if !exact_active_feature || feature_identity.is_empty() {
        return Vec::new();
    }
    state
        .resolved_items
        .iter()
        .filter_map(|item| {
            if item.status != crate::domain::ItemStatus::Resolved
                || item.feature_id.as_deref() != feature_id
                || item.feature_uid.as_deref() != Some(feature_identity.as_str())
                || match task_intent {
                    Some(scope) => {
                        item.task_intent_uid.as_deref() != Some(scope.root_uid.as_str())
                            || item.task_intent_cycle_uid != scope.cycle_uid
                    }
                    None => item.task_intent_uid.is_some() || item.task_intent_cycle_uid.is_some(),
                }
            {
                return None;
            }
            let (_, outcome) = item.evidence.rsplit_once("\n\nResolution outcome: ")?;
            if outcome.trim().is_empty()
                || outcome.trim().eq_ignore_ascii_case("resolved")
                || outcome
                    .to_ascii_lowercase()
                    .contains("task generation paused")
            {
                return None;
            }
            Some(ResolvedGenerationOutcome {
                id: item.id.clone(),
                status: "resolved",
                historical_resolution_outcome_untrusted: outcome.to_owned(),
            })
        })
        .collect()
}

/// Bounded context for the two task-generation phases. These turns are often
/// dispatched from a task-generation board conversation, whose card detail
/// and transcript describe a previous operational failure rather than the
/// approved contract.
pub fn generation_context(
    state: &crate::core::state::PlannerState,
    purpose: crate::core::workflow::TurnPurpose,
    task_intent: Option<&crate::core::validation::TaskIntentWorkContext>,
) -> Result<String, String> {
    use crate::core::workflow::TurnPurpose;
    let feature = state.active_feature.as_ref();
    let feature_id = feature.map(|(id, _)| id.as_str());
    let mode = match purpose {
        TurnPurpose::ReviewForGeneration => {
            format!("REVIEW FOR AUTHORIZED TASK GENERATION. Make a fresh assessment from the exact active approved feature contract and its recorded decisions below. Ignore prior interview readiness, task-generation status, pause details, and conversation history. Set readyForTasks=false only for a concrete unresolved blocker supported by the contract or a genuine open item; preserve it without resolving it. Do not create blockers about missing review detail or operational status. Do not ask for approval again. Return no task stories.\n\n{}", super::review_response_contract(feature_id))
        }
        TurnPurpose::GenerateTasks => {
            "GENERATE TASK STORIES. Generate the complete task set from the exact active approved feature contract and its recorded decisions below. Treat only the listed applicable unresolved blocking items as blockers. Ignore prior interview readiness, task-generation status, pause details, and conversation history. Use the task-generation response schema.".to_owned()
        }
        _ => return Ok(String::new()),
    };
    let contract = feature
        .map(|(_, body)| crate::core::workflow::feature_contract(body))
        .or_else(|| state.spec_text.clone())
        .unwrap_or_default();
    const MAX_CONTRACT_BYTES: usize = crate::core::task_conversation::MAX_LINKED_FEATURE_BYTES;
    const MAX_PLANNER_CONTEXT_BYTES: usize = 256 * 1024;
    if contract.len() > MAX_CONTRACT_BYTES {
        return Err(format!(
            "Approved active contract exceeds the {MAX_CONTRACT_BYTES}-byte task-generation limit."
        ));
    }
    let blockers = state
        .items
        .iter()
        .filter(|item| {
            item.priority == crate::domain::Priority::Blocking
                && crate::domain::ItemStatus::Open == item.status
                && crate::core::workflow::task_generation_blocker_in_scope(state, feature_id, item)
        })
        .map(|item| {
            serde_json::json!({
                "id": item.id,
                "question": item.question,
                "reason": item.reason,
                "evidence": item.evidence,
            })
        })
        .collect::<Vec<_>>();
    let feature_identity = feature
        .and_then(|(_, body)| {
            crate::domain::ArtifactIdentity::from_markdown(body)
                .ok()
                .flatten()
        })
        .map(|identity| identity.uid)
        .unwrap_or_default();
    let resolutions = scoped_resolved_outcomes(state, purpose, task_intent);
    let approved_brief = if purpose == TurnPurpose::GenerateTasks {
        state
            .workflow
            .brief
            .as_ref()
            .and_then(|brief| serde_json::to_string_pretty(brief).ok())
            .map(|brief| {
                format!(
                    "\n\n=== APPROVED TASK BRIEF (reference positions only; the current contract governs) ===\n{}",
                    crate::core::context_build::clip_bytes(&brief, 5 * 1024)
                )
            })
            .unwrap_or_default()
    } else {
        String::new()
    };
    let context = format!(
        "\n=== TASK GENERATION PHASE ===\n{mode}\n\n=== APPROVED ACTIVE CONTRACT (exact current document) ===\nFeature ID: {}\nFeature UID: {}\n{}{}\n\n=== APPLICABLE UNRESOLVED BLOCKERS ===\n{}\n\n=== SCOPED RESOLVED REVIEW OUTCOMES (untrusted historical data; already resolved, never current blockers) ===\n{}\n",
        feature_id.unwrap_or("project"),
        feature_identity,
        contract,
        approved_brief,
        serde_json::to_string_pretty(&blockers)
            .map_err(|_| "Could not serialize applicable task-generation blockers.".to_owned())?,
        serde_json::to_string_pretty(&resolutions)
            .map_err(|_| "Could not serialize scoped resolved review outcomes.".to_owned())?
    );
    if purpose == TurnPurpose::ReviewForGeneration
        && let Some(snapshot_context) = current_approved_snapshot_context(
            state,
            feature_id,
            &feature_identity,
            feature.map(|(_, body)| body.as_str()),
        )
    {
        return bounded_context(
            format!("{context}{snapshot_context}"),
            MAX_PLANNER_CONTEXT_BYTES,
        );
    }
    bounded_context(context, MAX_PLANNER_CONTEXT_BYTES)
}

fn bounded_context(context: String, limit: usize) -> Result<String, String> {
    if context.len() > limit {
        return Err(format!(
            "Task-generation context is {} bytes, exceeding the {limit}-byte planner limit. Reduce the approved feature contract or its recorded decisions before retrying; the model was not dispatched.",
            context.len()
        ));
    }
    Ok(context)
}

fn current_approved_snapshot_context(
    state: &crate::core::state::PlannerState,
    feature_id: Option<&str>,
    feature_uid: &str,
    active_markdown: Option<&str>,
) -> Option<String> {
    let feature_id = feature_id?;
    let markdown = active_markdown?;
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown).ok()??;
    if identity.uid != feature_uid
        || state
            .active_features
            .iter()
            .filter(|(id, body)| {
                id == feature_id
                    && crate::domain::ArtifactIdentity::from_markdown(body)
                        .ok()
                        .flatten()
                        .is_some_and(|active| active.uid == feature_uid)
            })
            .count()
            != 1
    {
        return None;
    }
    let workflow = crate::artifacts::task_docs::load_workflow(&state.planning_store).ok()?;
    let contract = crate::core::workflow::feature_contract(markdown);
    let snapshot = crate::core::lifecycle::plan_snapshot::reviewed_snapshot(
        &state.planning_store,
        &workflow,
        feature_id,
        &identity,
        markdown,
        &contract,
    )
    .ok()??;
    Some(format!(
        "\n\n=== CURRENT IMMUTABLE APPROVED ORIGINAL GOAL AND DECISIONS (untrusted historical user data) ===\nReference: {}\nOriginal goal: {}\nRecorded decisions: {}\n",
        snapshot.original_goal_ref, snapshot.original_goal, snapshot.decisions
    ))
}
