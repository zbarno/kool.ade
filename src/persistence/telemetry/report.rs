use std::collections::BTreeMap;

use chrono::{DateTime, Utc};

use super::InvocationRecord;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ModelIdentity {
    harness: String,
    provider: Option<String>,
    api: Option<String>,
    model: Option<String>,
    requested_model: Option<String>,
    thinking_level: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetricBreakdown {
    pub label: String,
    pub harness: Option<String>,
    pub provider: Option<String>,
    pub api: Option<String>,
    pub model: Option<String>,
    pub requested_model: Option<String>,
    pub thinking_level: Option<String>,
    pub duration_millis: u64,
    pub model_calls: Option<u64>,
    pub total_tokens: Option<u64>,
    pub estimated_cost_usd_micros: Option<u64>,
    pub unpriced_records: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImplementationMetrics {
    pub elapsed_millis: Option<u64>,
    pub active_implementation_millis: u64,
    pub ai_execution_millis: u64,
    pub model_calls: Option<u64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub estimated_cost_usd_micros: Option<u64>,
    pub unpriced_records: usize,
    pub by_harness_model: Vec<MetricBreakdown>,
    pub by_phase: Vec<MetricBreakdown>,
}

pub fn for_task(records: &[InvocationRecord], task: &str) -> ImplementationMetrics {
    aggregate(
        records
            .iter()
            .filter(|record| record.task.as_deref() == Some(task)),
    )
}

pub fn for_feature(records: &[InvocationRecord], feature: &str) -> ImplementationMetrics {
    aggregate(
        records
            .iter()
            .filter(|record| record.feature.as_deref() == Some(feature)),
    )
}

pub(crate) fn aggregate<'a>(
    records: impl Iterator<Item = &'a InvocationRecord>,
) -> ImplementationMetrics {
    let records = records.collect::<Vec<_>>();
    let mut result = ImplementationMetrics::default();
    let mut first = None::<DateTime<Utc>>;
    let mut last = None::<DateTime<Utc>>;
    let mut known = [None::<u64>; 7];
    let mut model = BTreeMap::<ModelIdentity, MetricBreakdown>::new();
    let mut phase = BTreeMap::<String, MetricBreakdown>::new();
    let mut elapsed_ai = 0u64;
    for record in records {
        if let Some(start) = record.started_at {
            first = Some(first.map_or(start, |prior| prior.min(start)));
        }
        if let Some(end) = record.ended_at {
            last = Some(last.map_or(end, |prior| prior.max(end)));
        }
        let duration = record.duration_millis.unwrap_or_default();
        if record.phase.as_deref() == Some("active_implementation") {
            result.active_implementation_millis =
                result.active_implementation_millis.saturating_add(duration);
            let label = "active_implementation".to_owned();
            let item = phase
                .entry(label.clone())
                .or_insert_with(|| MetricBreakdown {
                    label,
                    ..Default::default()
                });
            item.duration_millis = item.duration_millis.saturating_add(duration);
            continue;
        }
        elapsed_ai = elapsed_ai.saturating_add(duration);
        if let Some(calls) = record.model_calls {
            result.model_calls = Some(
                result
                    .model_calls
                    .unwrap_or_default()
                    .saturating_add(u64::from(calls)),
            );
        }
        for (slot, value) in known.iter_mut().zip([
            record.input_tokens,
            record.output_tokens,
            record.cache_read_tokens,
            record.cache_write_tokens,
            record.reasoning_tokens,
            record.total_tokens,
            recorded_cost(record),
        ]) {
            if let Some(value) = value {
                *slot = Some(slot.unwrap_or_default().saturating_add(value));
            }
        }
        if record.model_calls != Some(0) && recorded_cost(record).is_none() {
            result.unpriced_records += 1;
        }
        let identity = ModelIdentity {
            harness: record.harness.clone(),
            provider: record.provider.clone(),
            api: record.api.clone(),
            model: record.model.clone(),
            requested_model: record.requested_model.clone(),
            thinking_level: record.thinking_level.clone(),
        };
        let label = model_label(&identity);
        let item = model
            .entry(identity.clone())
            .or_insert_with(|| MetricBreakdown {
                label,
                harness: Some(identity.harness.clone()),
                provider: identity.provider.clone(),
                api: identity.api.clone(),
                model: identity.model.clone(),
                requested_model: identity.requested_model.clone(),
                thinking_level: identity.thinking_level.clone(),
                ..Default::default()
            });
        add_breakdown(item, record, duration);
        let label = record.phase.clone().unwrap_or_else(|| "unknown".into());
        let item = phase
            .entry(label.clone())
            .or_insert_with(|| MetricBreakdown {
                label,
                ..Default::default()
            });
        add_breakdown(item, record, duration);
    }
    result.elapsed_millis = first
        .zip(last)
        .map(|(start, end)| (end - start).num_milliseconds().max(0) as u64);
    result.ai_execution_millis = elapsed_ai;
    result.input_tokens = known[0];
    result.output_tokens = known[1];
    result.cache_read_tokens = known[2];
    result.cache_write_tokens = known[3];
    result.reasoning_tokens = known[4];
    result.total_tokens = known[5];
    result.estimated_cost_usd_micros = known[6];
    result.by_harness_model = model.into_values().collect();
    result.by_phase = phase.into_values().collect();
    result
}

fn model_label(identity: &ModelIdentity) -> String {
    let mut parts = vec![identity.harness.as_str()];
    parts.extend(identity.provider.as_deref());
    parts.extend(identity.api.as_deref());
    parts.extend(identity.model.as_deref());
    if let Some(requested) = identity.requested_model.as_deref() {
        parts.push("requested");
        parts.push(requested);
    }
    if let Some(thinking) = identity.thinking_level.as_deref() {
        parts.push("thinking");
        parts.push(thinking);
    }
    parts.join(" · ")
}

fn add_breakdown(item: &mut MetricBreakdown, record: &InvocationRecord, duration: u64) {
    if record.model_calls == Some(0) {
        return;
    }
    item.duration_millis = item.duration_millis.saturating_add(duration);
    if let Some(calls) = record.model_calls {
        item.model_calls = Some(
            item.model_calls
                .unwrap_or_default()
                .saturating_add(u64::from(calls)),
        );
    }
    if let Some(tokens) = record.total_tokens {
        item.total_tokens = Some(item.total_tokens.unwrap_or_default().saturating_add(tokens));
    }
    if let Some(cost) = recorded_cost(record) {
        item.estimated_cost_usd_micros = Some(
            item.estimated_cost_usd_micros
                .unwrap_or_default()
                .saturating_add(cost),
        );
    } else {
        item.unpriced_records += 1;
    }
}

fn recorded_cost(record: &InvocationRecord) -> Option<u64> {
    record.estimated_cost_usd_micros.or_else(|| {
        record
            .estimated_cost_usd_cents
            .map(|value| value.saturating_mul(10_000))
    })
}

#[cfg(test)]
mod tests;
