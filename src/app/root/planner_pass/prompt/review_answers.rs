use crate::domain::chatlog::{ChatMessage, ChatRole};
use crate::harness::prompt_catalog::{EvidenceConfidentiality, EvidenceItem, EvidenceOrigin};

/// More recent answers get first use of the bounded prompt evidence budget.
pub(super) fn for_revision<'a>(
    history: &'a [ChatMessage],
    revision: &'a str,
    workspace_uid: &'a str,
) -> impl Iterator<Item = EvidenceItem> + 'a {
    history
        .iter()
        .rev()
        .filter(move |message| {
            message.role == ChatRole::User
                && !message.clarification
                && message.answer_context.as_deref() == Some(revision)
        })
        .map(move |answer| EvidenceItem {
            id: format!("plan-review-answer:{}", answer.id),
            workspace_uid: workspace_uid.to_owned(),
            origin: EvidenceOrigin::User,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: format!(
                "User-reported evidence on the current plan review card at {}",
                answer.ts
            ),
            content: crate::core::context_build::clip_bytes(&answer.text, 4096),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_to_reassess_retains_the_earlier_evidence_for_that_revision() {
        let make = |role, text, revision: &str| {
            let mut message = ChatMessage::new(role, text, None);
            message.answer_context = Some(revision.to_owned());
            message
        };
        let factual = make(ChatRole::User, "The caller supplies strings.", "current");
        let reassess = make(
            ChatRole::User,
            "Reassess using the saved answer.",
            "current",
        );
        let stale = make(ChatRole::User, "Obsolete caller.", "previous");
        let mut question = make(ChatRole::User, "What is a caller?", "current");
        question.clarification = true;
        let agent = make(ChatRole::Agent, "Unconfirmed report.", "current");
        let history = [factual, stale, agent, question, reassess];
        let evidence: Vec<_> = for_revision(&history, "current", "workspace").collect();

        assert_eq!(evidence.len(), 2);
        for (item, message) in evidence.iter().zip([&history[4], &history[0]]) {
            assert_eq!(item.id, format!("plan-review-answer:{}", message.id));
            assert_eq!(item.content, message.text);
            assert_eq!(item.workspace_uid, "workspace");
        }
    }
}
