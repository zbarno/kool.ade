use crate::{
    artifacts::task_docs::TaskDocument,
    core::implementation::{Implementation, ImplementationStatus, PullRequestState},
};
use std::collections::BTreeMap;

pub fn next_ticket(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
) -> Result<Option<String>, String> {
    next_ready_ticket(docs, states, &Default::default())
}

pub fn next_ready_ticket(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    excluded: &std::collections::BTreeSet<String>,
) -> Result<Option<String>, String> {
    next_ready_ticket_with_running_scopes(docs, states, excluded, &Default::default())
}

pub fn next_ready_ticket_with_running_scopes(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    excluded: &std::collections::BTreeSet<String>,
    running: &std::collections::BTreeSet<String>,
) -> Result<Option<String>, String> {
    next_ready_ticket_with_lifecycle_subtasks(docs, states, excluded, running, &Default::default())
}

pub fn next_ready_ticket_with_lifecycle_subtasks(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    excluded: &std::collections::BTreeSet<String>,
    running: &std::collections::BTreeSet<String>,
    completed_subtasks: &std::collections::BTreeSet<String>,
) -> Result<Option<String>, String> {
    next_ready_ticket_with_reviewed_dependencies(
        docs,
        states,
        excluded,
        running,
        completed_subtasks,
        &Default::default(),
    )
}

pub fn next_ready_ticket_with_reviewed_dependencies(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    excluded: &std::collections::BTreeSet<String>,
    running: &std::collections::BTreeSet<String>,
    completed_subtasks: &std::collections::BTreeSet<String>,
    reviewed_edges: &std::collections::BTreeSet<(String, String)>,
) -> Result<Option<String>, String> {
    let mut docs = docs
        .iter()
        .filter(|doc| !doc.path.ends_with("/README.md"))
        .collect::<Vec<_>>();
    docs.sort_by_key(|doc| &doc.path);
    let done = |path: &str| {
        states.get(path).is_some_and(|state| {
            state.status == ImplementationStatus::Completed
                || state.pr_state == Some(PullRequestState::Merged)
        })
    };
    let mut waiting = Vec::new();
    'tasks: for doc in &docs {
        if done(&doc.path) || excluded.contains(&doc.path) || running.contains(&doc.path) {
            continue;
        }
        if states
            .get(&doc.path)
            .is_some_and(|state| state.pr_url.is_some())
        {
            waiting.push(format!(
                "Waiting for the existing PR for {} to merge",
                doc.title
            ));
            continue;
        }
        if states.get(&doc.path).is_some_and(|state| {
            matches!(
                state.status,
                ImplementationStatus::ReadyToPublish
                    | ImplementationStatus::AwaitingApproval
                    | ImplementationStatus::ChangesRequested
            )
        }) {
            waiting.push(format!(
                "{} is verified and waiting for you to publish",
                doc.title
            ));
            continue;
        }
        if let Err(reason) =
            dependency_waiting_reason(doc, &docs, states, completed_subtasks, reviewed_edges)
        {
            waiting.push(reason);
            continue 'tasks;
        }
        if let Some(reason) = super::scope_conflicts::conflict_for_active_docs(doc, &docs, running)
        {
            waiting.push(reason);
            continue 'tasks;
        }
        return Ok(Some(doc.path.clone()));
    }
    if waiting.is_empty() {
        Ok(None)
    } else {
        Err(waiting.join("\n"))
    }
}

/// Collect every runnable ticket in deterministic legacy path order.
/// The queue uses this complete set to age and schedule work fairly.
pub fn ready_tickets_with_lifecycle_subtasks(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    excluded: &std::collections::BTreeSet<String>,
    running: &std::collections::BTreeSet<String>,
    completed_subtasks: &std::collections::BTreeSet<String>,
) -> Vec<String> {
    ready_tickets_with_reviewed_dependencies(
        docs,
        states,
        excluded,
        running,
        completed_subtasks,
        &Default::default(),
    )
}

pub fn ready_tickets_with_reviewed_dependencies(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    excluded: &std::collections::BTreeSet<String>,
    running: &std::collections::BTreeSet<String>,
    completed_subtasks: &std::collections::BTreeSet<String>,
    reviewed_edges: &std::collections::BTreeSet<(String, String)>,
) -> Vec<String> {
    let mut excluded = excluded.clone();
    let mut ready = Vec::new();
    while let Ok(Some(ticket)) = next_ready_ticket_with_reviewed_dependencies(
        docs,
        states,
        &excluded,
        running,
        completed_subtasks,
        reviewed_edges,
    ) {
        excluded.insert(ticket.clone());
        ready.push(ticket);
    }
    ready
}

pub fn ticket_readiness(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    ticket: &str,
) -> Result<(), String> {
    ticket_readiness_with_lifecycle_subtasks(docs, states, ticket, &Default::default())
}

pub fn ticket_readiness_with_lifecycle_subtasks(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    ticket: &str,
    completed_subtasks: &std::collections::BTreeSet<String>,
) -> Result<(), String> {
    ticket_readiness_with_reviewed_dependencies(
        docs,
        states,
        ticket,
        completed_subtasks,
        &Default::default(),
    )
}

pub fn ticket_readiness_with_reviewed_dependencies(
    docs: &[TaskDocument],
    states: &BTreeMap<String, Implementation>,
    ticket: &str,
    completed_subtasks: &std::collections::BTreeSet<String>,
    reviewed_edges: &std::collections::BTreeSet<(String, String)>,
) -> Result<(), String> {
    let docs = docs
        .iter()
        .filter(|doc| !doc.path.ends_with("/README.md"))
        .collect::<Vec<_>>();
    let doc = docs
        .iter()
        .find(|doc| doc.path == ticket)
        .ok_or_else(|| format!("Task {ticket} is no longer on the board"))?;
    dependency_waiting_reason(doc, &docs, states, completed_subtasks, reviewed_edges)
}

fn dependency_waiting_reason(
    doc: &TaskDocument,
    docs: &[&TaskDocument],
    states: &BTreeMap<String, Implementation>,
    completed_subtasks: &std::collections::BTreeSet<String>,
    reviewed_edges: &std::collections::BTreeSet<(String, String)>,
) -> Result<(), String> {
    if let Some(metadata) = &doc.metadata
        && metadata.parent_task_uid.is_none()
    {
        for child in docs.iter().filter(|candidate| {
            candidate
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.parent_task_uid.as_deref())
                == Some(metadata.uid.as_str())
        }) {
            let child_uid = child
                .metadata
                .as_ref()
                .expect("filtered metadata")
                .uid
                .as_str();
            if !completed_subtasks.contains(child_uid) {
                return Err(format!(
                    "{} is waiting for subtask {} to finish review, QA, and specification reconciliation",
                    doc.title, child.title
                ));
            }
        }
    }
    let dependencies = task_dependencies(doc, docs).map_err(|error| {
        format!(
            "{} is waiting because its task dependency metadata is invalid: {error}",
            doc.title
        )
    })?;
    for dependency in dependencies {
        if let Some(metadata) = &doc.metadata
            && docs
                .iter()
                .find(|candidate| candidate.path == dependency)
                .and_then(|candidate| candidate.metadata.as_ref())
                .is_some_and(|prior| {
                    reviewed_edges.contains(&(metadata.uid.clone(), prior.uid.clone()))
                })
        {
            continue;
        }
        let sibling_subtask = doc
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.parent_task_uid.as_deref())
            .zip(
                docs.iter()
                    .find(|candidate| candidate.path == dependency)
                    .and_then(|candidate| candidate.metadata.as_ref())
                    .and_then(|metadata| metadata.parent_task_uid.as_deref()),
            )
            .is_some_and(|(parent, dependency_parent)| parent == dependency_parent);
        if sibling_subtask
            && docs
                .iter()
                .find(|candidate| candidate.path == dependency)
                .and_then(|candidate| candidate.metadata.as_ref())
                .is_some_and(|metadata| completed_subtasks.contains(&metadata.uid))
        {
            continue;
        }
        let done = states.get(&dependency).is_some_and(|state| {
            state.status == ImplementationStatus::Completed
                || state.pr_state == Some(PullRequestState::Merged)
        });
        if !done {
            return Err(format!(
                "{} is waiting for dependency {dependency}",
                doc.title
            ));
        }
    }
    Ok(())
}

pub(crate) fn task_dependencies(
    doc: &TaskDocument,
    docs: &[&TaskDocument],
) -> Result<Vec<String>, String> {
    if let Some(error) = &doc.metadata_error {
        return Err(error.clone());
    }
    if let Some(metadata) = &doc.metadata {
        metadata
            .validate(doc.identity.as_ref())
            .map_err(|error| error.to_string())?;
        return metadata
            .dependency_uids
            .iter()
            .map(|uid| {
                docs.iter()
                    .find(|candidate| candidate.identity.as_ref().is_some_and(|id| &id.uid == uid))
                    .map(|candidate| candidate.path.clone())
                    .ok_or_else(|| format!("dependency identity {uid} is not on the task board"))
            })
            .collect();
    }
    Err("task document lacks current Kool.ad/e task metadata".into())
}
