use crate::domain::{ChatMessage, ChatRole};

pub(in crate::app::root) fn latest_context(
    messages: &[ChatMessage],
    user_name: &str,
) -> Option<String> {
    let epoch = messages
        .iter()
        .rposition(|message| {
            message.role == ChatRole::Agent
                && (message.id.starts_with("needs-attention:")
                    || message.text.starts_with("## What Happened"))
        })
        .map_or(0, |index| index + 1);
    let messages = &messages[epoch..];
    let explicit = messages.iter().rev().find(|message| {
        message.role == ChatRole::User
            && !message.clarification
            && message.text.starts_with("I choose option (")
    });
    explicit
        .or_else(|| {
            messages.iter().rev().find(|message| {
                message.role == ChatRole::User
                    && !message.clarification
                    && !message.text.starts_with("I need clarification:")
                    && !message.text.starts_with("I'm not sure")
                    && !message.text.trim_end().ends_with('?')
                    && message.text
                        != "I approve creating a pull request for the verified implementation."
                    && message.text != "I am requesting changes before approving a pull request."
            })
        })
        .map(|message| format_answer(message, user_name))
}

fn format_answer(message: &ChatMessage, user_name: &str) -> String {
    format!(
        "Submitted at {} by {}:\n{}",
        message.ts,
        if user_name.trim().is_empty() {
            "the current user"
        } else {
            user_name
        },
        message.text
    )
}

pub(in crate::app::root) fn latest_context_for(
    messages: &[ChatMessage],
    user_name: &str,
    context: Option<&str>,
) -> Option<String> {
    if let Some(context) = context {
        messages
            .iter()
            .rev()
            .find(|message| {
                message.role == ChatRole::User
                    && !message.clarification
                    && message.answer_context.as_deref() == Some(context)
            })
            .map(|message| format_answer(message, user_name))
            .or_else(|| {
                let epoch = messages.iter().rposition(|message| {
                    message.role == ChatRole::Agent && message.id.starts_with("needs-attention:")
                })?;
                if messages[epoch].id != context {
                    return None;
                }
                let legacy = messages[epoch + 1..]
                    .iter()
                    .filter(|message| message.answer_context.is_none())
                    .cloned()
                    .collect::<Vec<_>>();
                latest_context(&legacy, user_name)
            })
    } else {
        latest_context(messages, user_name)
    }
}
