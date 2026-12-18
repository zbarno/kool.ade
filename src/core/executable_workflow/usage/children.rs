//! Join implementation telemetry to observed group attempts, including earlier retries.
use super::super::{DefinitionKey, ObservedEvent, Transition, WorkflowJournal};
use crate::{
    artifacts::planning_store::PlanningStore,
    persistence::{
        project_slug,
        telemetry::{self, ImplementationMetrics, InvocationRecord},
    },
};
use std::collections::BTreeMap;
use uuid::Uuid;

pub struct ChildUsage {
    pub group: String,
    pub task: Uuid,
    pub attempt: Uuid,
    pub metrics: ImplementationMetrics,
    pub model_records: usize,
    pub records_without_total: usize,
}

#[derive(Default)]
pub struct History {
    pub attempts: Vec<ChildUsage>,
    pub skipped_project_records: usize,
}

pub fn load(store: &PlanningStore, key: DefinitionKey, execution: Uuid) -> anyhow::Result<History> {
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    if !events
        .iter()
        .any(|event| matches!(event.transition, Transition::ChildStarted { .. }))
    {
        return Ok(History::default());
    }
    let slug = project_slug(&store.root.canonicalize()?);
    let (records, skipped_project_records) = telemetry::store::load_matching(&slug, |record| {
        belongs(record, &slug, store.project_id, key, execution)
    })?;
    let attempts = project(&events, &records);
    Ok(History {
        attempts,
        skipped_project_records,
    })
}

fn belongs(
    record: &InvocationRecord,
    slug: &str,
    project: Uuid,
    key: DefinitionKey,
    execution: Uuid,
) -> bool {
    // The ledger task is a planning document ID. The claimed workflow scope
    // carries the lifecycle child ID recorded in the journal.
    record.project == slug
        && record.workflow_child.as_ref().is_some_and(|scope| {
            scope.project == project && scope.definition == key && scope.execution == execution
        })
}

fn project(events: &[ObservedEvent], records: &[InvocationRecord]) -> Vec<ChildUsage> {
    let mut grouped = BTreeMap::<(&str, Uuid, Uuid), Vec<&InvocationRecord>>::new();
    for record in records {
        if let Some(scope) = &record.workflow_child {
            grouped
                .entry((&scope.group, scope.child, scope.attempt))
                .or_default()
                .push(record);
        }
    }
    events
        .iter()
        .filter_map(|event| {
            let Transition::ChildStarted {
                node,
                task,
                attempt,
            } = &event.transition
            else {
                return None;
            };
            let rows = grouped
                .remove(&(node.as_str(), *task, *attempt))
                .unwrap_or_default();
            let model_rows = rows.iter().filter(|r| {
                r.phase.as_deref() != Some("active_implementation") && r.model_calls != Some(0)
            });
            Some(ChildUsage {
                group: node.clone(),
                task: *task,
                attempt: *attempt,
                model_records: model_rows.clone().count(),
                records_without_total: model_rows.filter(|r| r.total_tokens.is_none()).count(),
                metrics: telemetry::report::aggregate(rows.into_iter()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::executable_workflow::SourceFile, persistence::telemetry::record::WorkflowChild,
    };

    #[test]
    fn retries_require_exact_scope_and_missing_evidence_stays_unknown() {
        let project_id = Uuid::new_v4();
        let key = DefinitionKey {
            task_intent: Uuid::new_v4(),
            phase: SourceFile::Implementation,
            version: std::num::NonZeroU32::MIN,
        };
        let execution = Uuid::new_v4();
        let task = Uuid::new_v4();
        let attempts = [Uuid::new_v4(), Uuid::new_v4()];
        let events: Vec<_> = attempts
            .into_iter()
            .enumerate()
            .map(|(i, attempt)| ObservedEvent {
                schema_version: 1,
                execution,
                graph_digest: "d".repeat(64),
                sequence: i as u64 + 1,
                observed_at: chrono::Utc::now(),
                transition: Transition::ChildStarted {
                    node: "children".into(),
                    task,
                    attempt,
                },
            })
            .collect();
        let mut old = InvocationRecord::new("repo", "fixture");
        old.task = Some(Uuid::new_v4().to_string());
        assert!(!belongs(&old, "repo", project_id, key, execution));
        let mut row = old.clone();
        row.total_tokens = Some(12);
        row.model_calls = Some(1);
        row.workflow_child = Some(WorkflowChild {
            project: project_id,
            definition: key,
            execution,
            group: "children".into(),
            child: task,
            planning_uid: None,
            attempt: attempts[1],
        });
        assert!(belongs(&row, "repo", project_id, key, execution));
        assert!(!belongs(&row, "other", project_id, key, execution));
        assert!(!belongs(&row, "repo", Uuid::new_v4(), key, execution));
        assert!(!belongs(&row, "repo", project_id, key, Uuid::new_v4()));
        let mut unrelated = row.clone();
        unrelated.workflow_child.as_mut().unwrap().group = "another-group".into();
        let result = super::project(&events, &[row, unrelated, old]);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].attempt, attempts[0]);
        assert_eq!(result[0].metrics.total_tokens, None);
        assert_eq!(result[0].model_records, 0);
        assert_eq!(result[1].attempt, attempts[1]);
        assert_eq!(result[1].metrics.total_tokens, Some(12));
        assert_eq!(result[1].metrics.unpriced_records, 1);
        assert_eq!(result[1].model_records, 1);
    }
}
