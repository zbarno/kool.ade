//! Focused prompts assembled from board identity and durable planning artifacts.
use crate::core::{context_build::clip, state::PlannerState};

pub(crate) mod answer_receipt;
mod documentation_refresh;
mod feature_planning;
pub(crate) use feature_planning::{MAX_LINKED_FEATURE_BYTES, canonical_feature_body};
mod opportunity;
mod references;
pub(crate) use opportunity::is_conversation_key as is_opportunity_conversation_key;
use opportunity::uid_from_conversation_key;
pub(crate) use opportunity::{
    conversation_key as opportunity_conversation_key,
    discussion_requests_project_change as opportunity_discussion_requests_project_change,
};

/// Immediate opening copy from the current in-memory board. Opening a chat
/// must not wait for a model or perform repository I/O on an input frame.
pub fn presentation(
    state: &PlannerState,
    docs: &[crate::artifacts::task_docs::TaskDocument],
    key: &str,
) -> Option<(String, String)> {
    if let Some(uid) = uid_from_conversation_key(key) {
        return opportunity::presentation(state, uid);
    }
    if key.starts_with("planning:")
        || key.starts_with("feature:")
        || key.starts_with("task:")
        || key.starts_with("task-generation:")
    {
        let context = crate::core::planning_work::context(state, key)?;
        let kind = crate::core::planning_work::find_card(state, key)?.kind;
        let greeting = match kind {
            crate::core::planning_work::WorkKind::Question => {
                "Continue investigating this question here. Any user decision Kool.ad/e discovers will appear on the board."
            }
            crate::core::planning_work::WorkKind::TaskGeneration => {
                "Review this task's story-generation status here. Resolve the issue described in its details, then choose Generate tasks on the board to try again."
            }
            crate::core::planning_work::WorkKind::PlanReviewDisposition => {
                "Continue this plan-review decision here. The finding and Manager disposition are attached to this thread; plan changes still require fresh user confirmation."
            }
            crate::core::planning_work::WorkKind::CodeReviewDisposition => {
                "Continue this code-review disposition here. The current finding and Manager decision are attached to this thread; code changes require fresh verification and independent review."
            }
            crate::core::planning_work::WorkKind::QaFindingDisposition => {
                "Continue this Runtime QA finding here. Propose a repair within the approved requirements and require fresh independent review and Runtime QA."
            }
            _ => {
                "Continue planning this task here. Questions and assumptions are tracked on the board."
            }
        };
        return Some((context, greeting.into()));
    }
    use crate::domain::{Authority, ItemStatus};
    let item = state
        .items
        .iter()
        .chain(&state.resolved_items)
        .find(|item| item.conversation_key() == key);
    let user = state.effective_user();
    let eligible = |item: &crate::domain::OpenItem| {
        item.status == ItemStatus::Open
            && item.authority != Authority::Agent
            && crate::core::routing::evaluate(item, &user).is_eligible()
    };
    if let Some(item) = item {
        let context = format!(
            "{} · {}\n{}\n\nWhy this matters: {}\nRecommendation: {}\nRecorded evidence: {}\nStatus: {:?}",
            item.id,
            item.kind,
            item.question,
            item.reason,
            item.recommendation,
            item.evidence,
            item.status
        );
        let ask = if eligible(item) {
            item.question.clone()
        } else {
            "You can ask me about this item.".into()
        };
        let greeting = format!(
            "We’re discussing {}: {}\n\n{}\n\n---\n- {ask}",
            item.id,
            item.question,
            clip(&item.reason, 1200)
        );
        return Some((context, greeting));
    }
    let doc = docs
        .iter()
        .find(|doc| doc.path == key && !doc.path.ends_with("/README.md"))?;
    // Only explicitly related open questions belong in a task's introduction.
    let pending = state
        .items
        .iter()
        .filter(|item| eligible(item))
        .filter(|item| {
            references::tokens(&doc.text).any(|token| token == item.id)
                || item.evidence.contains(&doc.path)
                || item.reason.contains(&doc.path)
        })
        .min_by_key(|item| (item.priority.rank(), &item.id));
    let ask = pending
        .map(|item| format!("{}: {}", item.id, item.question))
        .unwrap_or_else(|| format!("You can ask me about {}.", doc.title));
    let next = if pending.is_some() {
        format!("---\n- {ask}")
    } else {
        ask
    };
    Some((
        format!("{}\n{}", doc.path, doc.text),
        format!(
            "We’re discussing {}. The task description and acceptance criteria are available in Task context.\n\n{next}",
            doc.title
        ),
    ))
}

pub fn prompt(
    state: &PlannerState,
    key: &str,
    message: &str,
    history: &[(String, String)],
) -> Result<String, String> {
    prompt_with_reply_intent(state, key, message, history, false, false)
}

pub(crate) fn prompt_with_reply_intent(
    state: &PlannerState,
    key: &str,
    message: &str,
    history: &[(String, String)],
    explicit_reply: bool,
    include_linked_feature: bool,
) -> Result<String, String> {
    if let Some(uid) = key.strip_prefix("clarification:") {
        let (question, _) = crate::core::planning::QuestionStore::new(&state.planning_store)
            .load(uid)
            .map_err(|error| error.to_string())?;
        return Ok(format!(
            "Explain this question briefly in plain language. This is clarification chat, not a submitted answer. Do not resolve the question, change a selected option, invent a decision, or modify any project state. Answers are submitted separately through the answer controls.\nQUESTION CONTEXT\n{}\nCONVERSATION\n{}\nUSER QUESTION\n{}",
            serde_json::to_string_pretty(&question).map_err(|error| error.to_string())?,
            history
                .iter()
                .map(|(speaker, text)| format!("{speaker}: {}", clip(text, 2000)))
                .collect::<Vec<_>>()
                .join("\n"),
            message
        ));
    }
    if let Some(uid) = uid_from_conversation_key(key) {
        return opportunity::prompt(state, uid, message, history);
    }
    let docs = crate::artifacts::task_docs::load_board(&state.planning_store, &state.workflow);
    let linked_item = state
        .items
        .iter()
        .chain(&state.resolved_items)
        .find(|item| item.conversation_key() == key);
    let mut subject = if let Some(item) = linked_item {
        serde_json::to_string_pretty(item).map_err(|e| e.to_string())?
    } else if let Some(doc) = docs
        .iter()
        .find(|doc| doc.path == key && !doc.path.ends_with("/README.md"))
    {
        format!("{}\n{}\n{}", doc.path, doc.title, doc.text)
    } else {
        let context = (if include_linked_feature {
            crate::core::planning_work::prompt_context(state, key)
        } else {
            crate::core::planning_work::context(state, key)
        })
        .ok_or_else(|| format!("Board item {key} no longer exists; refresh the board."))?;
        let work = crate::core::planning_work::find_card(state, key)
            .ok_or_else(|| format!("Board item {key} no longer exists; refresh the board."))?;
        if include_linked_feature
            && work.kind == crate::core::planning_work::WorkKind::PlanConfirmation
        {
            let confirmation = work.plan_confirmation.as_ref().ok_or_else(|| {
                "Plan confirmation record is missing; refresh the board.".to_owned()
            })?;
            let feature_id = work.feature_id.as_deref().ok_or_else(|| {
                "Plan confirmation has no linked feature ID; refresh the board.".to_owned()
            })?;
            let feature_uid = work.feature_uid.as_deref().ok_or_else(|| {
                "Plan confirmation has no linked feature UID; refresh the board.".to_owned()
            })?;
            if confirmation.feature_uid != feature_uid {
                return Err(
                    "Plan confirmation feature identity changed; refresh the board.".into(),
                );
            }
            feature_planning::canonical_feature_body(
                &state.planning_store,
                feature_id,
                feature_uid,
                Some(&confirmation.snapshot_spec_revision),
                Some(&confirmation.snapshot_content_hash),
            )?;
        }
        let history = history
            .iter()
            .map(|(speaker, text)| format!("{speaker}: {}", clip(text, 2000)))
            .collect::<Vec<_>>()
            .join("\n");
        if work.kind == crate::core::planning_work::WorkKind::Question {
            return Ok(question::build(&context, &history, message));
        }
        if work.kind == crate::core::planning_work::WorkKind::DocumentationRefresh {
            return Ok(documentation_refresh::build(
                &context,
                &history,
                message,
                "docs/koolade/product",
            ));
        }
        return Ok(feature_planning::for_work(
            state,
            &work,
            &context,
            &history,
            message,
            include_linked_feature,
        ));
    };
    if let Some(worker) = crate::core::implementation::load_with_store(
        &state.planning_store,
        &state.planning_store.root,
        key,
    ) {
        subject.push_str(&format!(
            "\nCurrent implementation status: {}\n{}\nPull request: {}\nMerged commit: {}",
            worker.status,
            clip(&worker.detail, 1500),
            worker.pr_url.as_deref().unwrap_or("none"),
            worker.merged_commit.as_deref().unwrap_or("none")
        ));
    }
    let related = state
        .items
        .iter()
        .chain(&state.resolved_items)
        .filter(|item| {
            item.conversation_key() != key
                && references::tokens(&subject).any(|token| token == item.id)
        })
        .collect::<Vec<_>>();
    let exact_feature = explicit_reply
        .then(|| {
            linked_item
                .and_then(|item| Some((item.feature_id.as_deref()?, item.feature_uid.as_deref()?)))
        })
        .flatten();
    let canonical_feature = exact_feature.map_or_else(String::new, |(feature_id, feature_uid)| {
        format!(
            "\n\nEXACT CANONICAL LINKED FEATURE\n{}",
            feature_planning::linked_feature_context_for_item(
                &state.planning_store,
                feature_id,
                feature_uid,
                None,
                None,
            )
            .unwrap_or_else(|error| format!("UNAVAILABLE: {error}"))
        )
    });
    let mut references = String::new();
    for id in references::tokens(&subject)
        .filter(|id| crate::artifacts::product_docs::valid_feature_id(id))
        .filter(|id| exact_feature.is_none_or(|(linked_id, _)| *id != linked_id))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .take(3)
    {
        if let Ok(Some(body)) = crate::artifacts::product_docs::current_document(
            &state.planning_store,
            &format!("feature:{id}"),
        ) {
            references.push_str(&format!("\nFeature {id}\n{}", clip(&body, 10000)));
        }
    }
    if let Ok(Some(modules)) = crate::artifacts::product_docs::load_documents(&state.planning_store)
    {
        for document in modules {
            let published_path = format!("docs/koolade/product/{}", document.module.path);
            if subject.contains(&published_path) {
                references.push_str(&format!(
                    "\n{} ({})\n{}",
                    document.module.title,
                    document.module.path,
                    clip(&document.content, 8000)
                ));
            } else {
                let selected = references::referenced_sections(&document.content, &subject);
                if !selected.is_empty() {
                    references.push_str(&format!(
                        "\n{} ({})\n{selected}",
                        document.module.title, document.module.path
                    ));
                }
            }
        }
    } else if let Some(spec) = &state.spec_text {
        references.push_str(&references::referenced_sections(spec, &subject));
        if references.is_empty() {
            // Small project synopsis for an early, unreferenced question.
            references.push_str(&clip(spec.split("\n## ").next().unwrap_or(spec), 1200));
        }
    }
    for doc in &docs {
        let filename = std::path::Path::new(&doc.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        if doc.path != key
            && !doc.path.ends_with("/README.md")
            && (subject.contains(&doc.path) || subject.contains(filename.as_ref()))
        {
            references.push_str(&format!(
                "\nExplicitly related task: {}\n{}",
                doc.path,
                clip(&doc.text, 4000)
            ));
        }
    }
    let history = history
        .iter()
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|(speaker, text)| format!("{speaker}: {}", clip(text, 2000)))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!(
        "=== TASK CONVERSATION: {key} ===\nYou are continuing this board task, not generic Main Chat. Do not generate task stories or claim implementation work. Answer clarifying questions briefly in everyday language, usually one or two sentences. A question, uncertainty, or request for explanation is not a submitted answer: leave existing decisions unresolved and do not change their selected options. Preserve established decisions instead of asking for confirmation again. Only persist an explicit answer through validated specification and item updates. Resolve only existing CLR-numbered items. Resolve Agent-owned uncertainty from evidence; add all actionable independent Human/Review items together, include their consequences and rationale, and set blocked_by for dependent decisions that must wait. Never ask an actionable question only in prose; summarize progress and point to the board. Do not claim implementation worker status changes through prose.\n\nPROJECT: {}\nCURRENT USER: {:?}\n\nDURABLE TASK CONTEXT\n{}\n\nEXPLICITLY RELATED ITEMS\n{}\n\nREFERENCED SPECIFICATION\n{}\nRead referenced source artifacts if more context is needed; never write files directly.{canonical_feature}\n\nTHIS TASK'S CONVERSATION ONLY\n{history}\n\nUSER REPLY\n{message}",
        state.title,
        state.effective_user(),
        clip(&subject, 16000),
        serde_json::to_string(&related).unwrap_or_default(),
        clip(&references, 16000)
    ))
}

mod question;

#[cfg(test)]
#[path = "task_conversation/tests.rs"]
mod tests;
