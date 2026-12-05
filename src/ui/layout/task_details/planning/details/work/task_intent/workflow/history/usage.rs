use crate::{
    core::executable_workflow::{
        DefinitionKey,
        usage::{AttemptUsage, InvocationOutcome, ProviderOperation, UsageEvidence},
    },
    harness::ModelCallUsage,
    ui::Surface,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(in super::super) fn paint(
    ui: &mut egui::Ui,
    surface: &dyn Surface,
    key: DefinitionKey,
    execution: uuid::Uuid,
    id: egui::Id,
) {
    let id = id.with(("provider-usage", execution, key.version));
    egui::CollapsingHeader::new("Workflow provider usage").id_salt(id).show(ui, |ui| {
        type Cache = (Instant, Result<Arc<Vec<AttemptUsage>>, String>);
        let cache = ui.data_mut(|d| d.get_temp::<Cache>(id.with("data")))
            .filter(|(when, _)| when.elapsed() < Duration::from_secs(3))
            .unwrap_or_else(|| {
                let current = (Instant::now(), surface.workflow_provider_usage(key, execution).map(Arc::new));
                ui.data_mut(|d| d.insert_temp(id.with("data"), current.clone()));
                current
            });
        ui.ctx().request_repaint_after(Duration::from_secs(3).saturating_sub(cache.0.elapsed()));
        match cache.1 {
            Err(reason) => { ui.label(reason); }
            Ok(records) if records.is_empty() => { ui.label("No provider attempts recorded for this execution."); }
            Ok(records) => {
                ui.label("Workflow generation and revision, plan drafting, repair, specification reconciliation and PR preparation");
                ui.label(format!("Reported total tokens · {}", sum(&records, |_, c| c.total_tokens, |n| n.to_string())));
                ui.label(format!("Provider-reported cost · {}", sum(&records, |_, c| c.estimated_cost_usd_micros, usd)));
                ui.label(format!("Configured API price estimate · {}", sum(&records, |e, c| price(e, c).and_then(|p| p.usd_micros), usd)));
                for item in records.iter() {
                    let label = match &item.attempt.operation {
                        ProviderOperation::Generate { attempt } => format!("Workflow generation · attempt {attempt}"),
                        ProviderOperation::Revise { attempt } => format!("Workflow revision · attempt {attempt}"),
                        ProviderOperation::Draft { node } => format!("Plan draft · {node}"),
                        ProviderOperation::Reconcile { node } => format!("Specification reconciliation · {node}"),
                        ProviderOperation::AggregateReview { node } => format!("Integrated code review · {node}"),
                        ProviderOperation::ValidationRepair { node, failed_attempt } => format!("Repair after attempt {failed_attempt} · {node}"),
                        ProviderOperation::PreparePullRequest { node } => format!("PR preparation · {node}"),
                    };
                    ui.collapsing(label, |ui| details(ui, &item.evidence));
                }
            }
        }
    });
}

pub(super) fn usd(micros: u128) -> String {
    format!("USD {}.{:06}", micros / 1_000_000, micros % 1_000_000)
}

fn price<'a>(
    evidence: &'a UsageEvidence,
    call: &ModelCallUsage,
) -> Option<&'a crate::persistence::telemetry::pricing::AppliedPrice> {
    match evidence {
        UsageEvidence::Recorded(record) => record.prices.get(&call.call_id),
        _ => None,
    }
}

fn sum(
    records: &[AttemptUsage],
    field: impl Fn(&UsageEvidence, &ModelCallUsage) -> Option<u64>,
    format: impl Fn(u128) -> String,
) -> String {
    let mut total: Option<u128> = None;
    let mut partial = false;
    for record in records {
        let calls = record.evidence.calls();
        partial |= calls.is_empty();
        for call in calls {
            if let Some(n) = field(&record.evidence, call) {
                *total.get_or_insert(0) += u128::from(n);
            } else {
                partial = true;
            }
        }
    }
    match (total, partial) {
        (Some(n), true) => format!("{} known (partial)", format(n)),
        (Some(n), false) => format(n),
        (None, _) => "unknown".into(),
    }
}

fn details(ui: &mut egui::Ui, evidence: &UsageEvidence) {
    match evidence {
        UsageEvidence::Recorded(r) => {
            if let Some(diagnostic) = &r.pricing_diagnostic {
                ui.label(format!("Model prices unavailable · {diagnostic}"));
            }
            let state = match r.outcome {
                InvocationOutcome::Succeeded => "returned",
                InvocationOutcome::Cancelled => "cancelled",
                InvocationOutcome::Failed => "failed",
            };
            ui.label(format!("{} · {state} · {} ms", r.harness, r.duration_ms));
            ui.label(format!(
                "Started {} · Ended {}",
                r.started_at.to_rfc3339(),
                r.ended_at.to_rfc3339()
            ));
            if let Some(provider) = &r.provider {
                ui.label(format!("Provider · {provider}"));
            }
            if let Some(model) = &r.selected_model {
                ui.label(format!("Selected model · {model}"));
            }
            if let Some(model) = &r.requested_model {
                ui.label(format!("Requested model · {model}"));
            }
        }
        UsageEvidence::Legacy(_) => {
            ui.label("Earlier record · invocation timing and outcome unknown");
        }
        UsageEvidence::ClaimOnly => {
            ui.label("Claim recorded · outcome and usage unknown");
            return;
        }
    }
    let number = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_else(|| "unknown".into());
    if evidence.calls().is_empty() {
        ui.label("The provider supplied no model-call usage.");
    }
    for call in evidence.calls() {
        if let Some(quote) = price(evidence, call) {
            ui.label(format!(
                "Configured API price · {} · {} · schedule {}",
                quote
                    .usd_micros
                    .map(|n| usd(u128::from(n)))
                    .unwrap_or_else(|| "unpriced".into()),
                quote.model_price.model,
                quote.revision
            ));
        }

        ui.label(format!(
            "{} · {} · {} total tokens",
            call.provider.as_deref().unwrap_or("Unknown provider"),
            call.model.as_deref().unwrap_or("Unknown model"),
            number(call.total_tokens)
        ));
        ui.label(format!(
            "Input {} · Output {} · Reasoning {} · Cache read {} · Cache write {}",
            number(call.input_tokens),
            number(call.output_tokens),
            number(call.reasoning_tokens),
            number(call.cache_read_tokens),
            number(call.cache_write_tokens)
        ));
        ui.label(format!(
            "Provider-reported cost · {}",
            call.estimated_cost_usd_micros
                .map(|micros| usd(u128::from(micros)))
                .unwrap_or_else(|| "unknown".into())
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::executable_workflow::{SourceFile, usage::ProviderAttempt};
    use uuid::Uuid;

    #[test]
    fn partial_cost_and_unknown_tokens_do_not_turn_into_zero_or_double_count_reasoning() {
        let attempt = ProviderAttempt {
            definition: DefinitionKey {
                task_intent: Uuid::new_v4(),
                phase: SourceFile::Planning,
                version: std::num::NonZeroU32::MIN,
            },
            execution: Uuid::new_v4(),
            operation: ProviderOperation::Generate { attempt: 1 },
        };
        let records = [
            AttemptUsage {
                attempt: attempt.clone(),
                evidence: UsageEvidence::Legacy(vec![ModelCallUsage {
                    total_tokens: Some(13),
                    output_tokens: Some(5),
                    reasoning_tokens: Some(2),
                    estimated_cost_usd_micros: Some(0),
                    ..Default::default()
                }]),
            },
            AttemptUsage {
                attempt: ProviderAttempt {
                    operation: ProviderOperation::Generate { attempt: 2 },
                    ..attempt
                },
                evidence: UsageEvidence::ClaimOnly,
            },
        ];
        let tokens = |_: &UsageEvidence, c: &ModelCallUsage| c.total_tokens;
        let cost = |_: &UsageEvidence, c: &ModelCallUsage| c.estimated_cost_usd_micros;
        assert_eq!(sum(&records[..1], cost, usd), "USD 0.000000");
        assert_eq!(sum(&records, cost, usd), "USD 0.000000 known (partial)");
        assert_eq!(
            sum(&records, tokens, |n| n.to_string()),
            "13 known (partial)"
        );
        assert_eq!(sum(&records[1..], tokens, |n| n.to_string()), "unknown");
    }
}
