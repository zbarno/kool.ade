use crate::core::executable_workflow::{
    DefinitionKey, ExecutionView, NodeStatus, PlannedGraph,
    usage::{AttemptUsage, ProviderOperation, UsageEvidence, children::History},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    key: DefinitionKey,
    execution: Uuid,
    graph: &PlannedGraph,
    view: &ExecutionView,
) {
    let id = ui.id().with(("export-usage", execution));
    if ui
        .button("Copy workflow graph and metrics as JSON")
        .clicked()
    {
        let result = surface
            .workflow_provider_usage(key, execution)
            .and_then(|usage| {
                let children = surface.workflow_child_usage(key, execution)?;
                let value = snapshot(key, graph, view, &usage, &children);
                serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
            });
        let status = match result {
            Ok(text) => {
                ui.ctx().copy_text(text);
                "Copied workflow graph and metrics.".to_owned()
            }
            Err(error) => format!("Could not export workflow metrics: {error}"),
        };
        ui.data_mut(|data| data.insert_temp(id, status));
    }
    if let Some(status) = ui.data_mut(|data| data.get_temp::<String>(id)) {
        ui.label(status);
    }
}

// Only export enumerated or numeric fields. Task-controlled identifiers are
// replaced by document-local indices so relationships survive redaction.
fn snapshot(
    key: DefinitionKey,
    graph: &PlannedGraph,
    view: &ExecutionView,
    usage: &[AttemptUsage],
    children: &History,
) -> Value {
    let ids: BTreeMap<_, _> = graph
        .nodes()
        .iter()
        .enumerate()
        .map(|(index, node)| (node.node_id.as_str(), index))
        .collect();
    let nodes: Vec<_> = graph
        .nodes()
        .iter()
        .map(|node| {
            let state = match super::super::node_status::displayed(view, node) {
                NodeStatus::Pending => "pending",
                NodeStatus::Running => "running",
                NodeStatus::Waiting => "waiting",
                NodeStatus::Succeeded => "succeeded",
            };
            json!({"kind":node.node_type, "state":state})
        })
        .collect();
    let edges: Vec<_> = graph
        .edges()
        .iter()
        .map(|edge| {
            json!({"from":ids[edge.from.as_str()], "to":ids[edge.to.as_str()],
               "kind":edge.edge_type, "traversed":view.traversed.contains(&edge.edge_id)})
        })
        .collect();
    let attempts: Vec<_> = usage
        .iter()
        .map(|attempt| provider(attempt, &ids))
        .collect();
    let mut tasks = BTreeMap::new();
    let child_attempts: Vec<_> = children.attempts.iter().map(|child| {
        let next = tasks.len();
        let task = *tasks.entry(child.task).or_insert(next);
        let metrics = &child.metrics;
        json!({"task":task, "group":ids.get(child.group.as_str()), "model_records":child.model_records,
               "elapsed_ms":metrics.elapsed_millis, "model_calls":metrics.model_calls,
               "input_tokens":metrics.input_tokens, "output_tokens":metrics.output_tokens,
               "cache_read_tokens":metrics.cache_read_tokens, "cache_write_tokens":metrics.cache_write_tokens,
               "reasoning_tokens":metrics.reasoning_tokens, "total_tokens":metrics.total_tokens,
               "estimated_cost_usd_micros":metrics.estimated_cost_usd_micros,
               "unpriced_records":metrics.unpriced_records, "records_without_total":child.records_without_total})
    }).collect();
    json!({"schema_version":1, "phase":key.phase, "definition_version":key.version,
           "nodes":nodes, "edges":edges, "provider_attempts":attempts, "child_attempts":child_attempts,
           "skipped_project_records":children.skipped_project_records})
}

fn provider(item: &AttemptUsage, ids: &BTreeMap<&str, usize>) -> Value {
    let (operation, node, generation_attempt, failed_attempt) = match &item.attempt.operation {
        ProviderOperation::Generate { attempt } => ("generate", None, Some(*attempt), None),
        ProviderOperation::Revise { attempt } => ("revise", None, Some(*attempt), None),
        ProviderOperation::Draft { node } => ("draft", Some(node), None, None),
        ProviderOperation::Reconcile { node } => ("reconcile", Some(node), None, None),
        ProviderOperation::AggregateReview { node } => ("aggregate_review", Some(node), None, None),
        ProviderOperation::ValidationRepair {
            node,
            failed_attempt,
        } => ("validation_repair", Some(node), None, Some(*failed_attempt)),
        ProviderOperation::PreparePullRequest { node } => {
            ("prepare_pull_request", Some(node), None, None)
        }
    };
    let (evidence, record) = match &item.evidence {
        UsageEvidence::ClaimOnly => ("claim_only", None),
        UsageEvidence::Legacy(_) => ("legacy", None),
        UsageEvidence::Recorded(record) => ("recorded", Some(record.as_ref())),
    };
    let calls: Vec<_> = item.evidence.calls().iter().map(|call| {
        let price = record.and_then(|r| r.prices.get(&call.call_id)).and_then(|p| p.usd_micros);
        json!({"input_tokens":call.input_tokens, "output_tokens":call.output_tokens,
               "reasoning_tokens":call.reasoning_tokens, "cache_read_tokens":call.cache_read_tokens,
               "cache_write_tokens":call.cache_write_tokens, "total_tokens":call.total_tokens,
               "reported_cost_usd_micros":call.estimated_cost_usd_micros, "configured_cost_usd_micros":price})
    }).collect();
    json!({"operation":operation, "node":node.and_then(|n| ids.get(n.as_str())), "generation_attempt":generation_attempt, "failed_attempt":failed_attempt,
           "evidence":evidence, "duration_ms":record.map(|r| r.duration_ms),
           "outcome":record.map(|r| r.outcome), "calls":calls})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::executable_workflow::{SourceFile, WorkflowSource, usage::ProviderAttempt},
        harness::ModelCallUsage,
    };

    #[test]
    fn export_preserves_topology_and_unknown_metrics_without_private_strings() {
        let raw = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/compiled.json"
        ));
        let source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/planning.py"
        ));
        let input = raw.replace("discover", "secretmarker");
        let graph = PlannedGraph::from_compiler(
            input.as_bytes(),
            &WorkflowSource::new(SourceFile::Planning, source),
        )
        .unwrap();
        let key = DefinitionKey {
            phase: SourceFile::Planning,
            task_intent: Uuid::new_v4(),
            version: std::num::NonZeroU32::MIN,
        };
        let execution = Uuid::new_v4();
        let view = ExecutionView::replay(&graph, execution, &[]).unwrap();
        let item = AttemptUsage {
            attempt: ProviderAttempt {
                definition: key,
                execution,
                operation: ProviderOperation::Draft {
                    node: "secretmarker".into(),
                },
            },
            evidence: UsageEvidence::Legacy(vec![ModelCallUsage {
                provider: Some("secretmarker".into()),
                call_id: "secretmarker".into(),
                total_tokens: Some(0),
                ..Default::default()
            }]),
        };
        let repair = AttemptUsage {
            attempt: ProviderAttempt {
                definition: key,
                execution,
                operation: ProviderOperation::ValidationRepair {
                    node: "secretmarker".into(),
                    failed_attempt: 2,
                },
            },
            evidence: UsageEvidence::ClaimOnly,
        };
        let export = snapshot(key, &graph, &view, &[item, repair], &History::default());
        assert_eq!(
            export["nodes"],
            json!([
            {"kind":"approval","state":"pending"},{"kind":"complete","state":"pending"},
            {"kind":"activity","state":"pending"}])
        );
        assert_eq!(
            export["edges"],
            json!([
            {"from":0,"to":1,"kind":"approval","traversed":false},
            {"from":2,"to":0,"kind":"dependency","traversed":false}])
        );
        let attempt = &export["provider_attempts"][0];
        assert_eq!(attempt["node"], 2);
        assert_eq!(attempt["evidence"], "legacy");
        assert_eq!(attempt["calls"][0]["total_tokens"], 0);
        assert_eq!(
            attempt["calls"][0].get("reported_cost_usd_micros"),
            Some(&Value::Null)
        );
        let repair = &export["provider_attempts"][1];
        assert_eq!(repair["operation"], "validation_repair");
        assert_eq!(repair["node"], 2);
        assert_eq!(repair["failed_attempt"], 2);
        assert_eq!(repair["evidence"], "claim_only");
        assert!(!export.to_string().contains("secretmarker"));
        assert!(!export.to_string().contains(&key.task_intent.to_string()));
    }
}
