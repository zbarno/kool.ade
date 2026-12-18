use crate::{artifacts::planning_store::StoreError, artifacts::task_docs};

pub(super) fn select_current_ticket<'a>(
    docs: &'a [task_docs::TaskDocument],
    planning_item_uid: &str,
) -> Result<&'a task_docs::TaskDocument, StoreError> {
    let matches = docs
        .iter()
        .filter(|doc| {
            doc.metadata
                .as_ref()
                .is_some_and(|metadata| metadata.uid == planning_item_uid)
                || doc
                    .identity
                    .as_ref()
                    .is_some_and(|identity| identity.uid == planning_item_uid)
        })
        .collect::<Vec<_>>();
    if matches.len() != 1 {
        return Err(invalid("current ticket identity is missing or ambiguous"));
    }
    let document = matches[0];
    let metadata = document
        .metadata
        .as_ref()
        .ok_or_else(|| invalid("current ticket metadata is missing"))?;
    let identity = document
        .identity
        .as_ref()
        .ok_or_else(|| invalid("current ticket identity is missing"))?;
    if document.metadata_error.is_some()
        || metadata.uid != planning_item_uid
        || identity.uid != planning_item_uid
        || metadata.validate(Some(identity)).is_err()
    {
        return Err(invalid("current ticket identity is invalid"));
    }
    Ok(document)
}

pub(super) fn state_is_bound_to_ticket(
    state_uid: Option<&str>,
    state_repository_id: Option<&str>,
    planning_item_uid: &str,
    ticket_repository_id: &str,
) -> bool {
    state_uid == Some(planning_item_uid) && state_repository_id == Some(ticket_repository_id)
}

fn invalid(message: &str) -> StoreError {
    StoreError::MalformedState(message.to_owned())
}
