//! Record a workflow provider response and its observed usage in private application storage.
use super::{AiHarness, LiveProgress, PlanningRequest};
use crate::artifacts::planning_store::PlanningStore;
use crate::core::executable_workflow::usage::{
    InvocationOutcome, InvocationUsage, ProviderAttempt,
};
use std::{
    sync::{atomic::Ordering, mpsc},
    time::Instant,
};

pub(crate) fn invoke_prepared(
    store: &PlanningStore,
    harness: &dyn AiHarness,
    request: PlanningRequest,
    attempt: &ProviderAttempt,
) -> anyhow::Result<String> {
    let response = invoke_metered(store, harness, request, attempt, |request| {
        harness.execute(request)
    })?;
    store.atomic_create(
        format!("{}/response.txt", attempt.directory()),
        response.as_bytes(),
    )?;
    Ok(response)
}

pub(crate) fn invoke_metered(
    store: &PlanningStore,
    harness: &dyn AiHarness,
    mut request: PlanningRequest,
    attempt: &ProviderAttempt,
    dispatch: impl FnOnce(&PlanningRequest) -> Result<super::HarnessOutcome, crate::error::AppError>,
) -> anyhow::Result<String> {
    let path = attempt.directory();
    let harness_name = super::safe_activity_text(&harness.label());
    let route = harness.route_provenance(&request);
    let cancel = request.cancel.clone();
    let (progress, updates) = mpsc::channel();
    request.progress_tx = progress;
    let schedule = crate::persistence::telemetry::pricing::CapturedSchedule::load();
    let started_at = chrono::Utc::now();
    let start = Instant::now();
    let (output, calls) = std::thread::scope(|scope| {
        let observer = scope.spawn(move || {
            let mut progress = LiveProgress::default();
            for update in updates {
                progress.update(update);
            }
            progress.model_calls
        });
        let result = dispatch(&request);
        drop(request);
        (result, observer.join())
    });
    let calls = calls.map_err(|_| anyhow::anyhow!("workflow usage observer stopped"))?;
    let harness_id = route
        .as_ref()
        .map(|r| r.provider_id.as_str())
        .unwrap_or_else(|| harness_name.split_whitespace().next().unwrap_or_default());
    let pinned_model = route.as_ref().and_then(|r| r.selected_model.as_deref());
    let prices = calls
        .iter()
        .filter_map(|call| {
            Some((
                call.call_id.clone(),
                schedule.quote(harness_id, pinned_model, call)?,
            ))
        })
        .collect();
    let metering = InvocationUsage {
        schema_version: 1,
        project: store.project_id,
        attempt: attempt.clone(),
        harness: harness_name,
        provider: route.as_ref().map(|r| r.provider_id.clone()),
        requested_model: route.as_ref().and_then(|r| r.requested_model.clone()),
        selected_model: route.and_then(|r| r.selected_model),
        started_at,
        ended_at: chrono::Utc::now(),
        duration_ms: start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        outcome: if output.is_ok() {
            InvocationOutcome::Succeeded
        } else if cancel.load(Ordering::Acquire) {
            InvocationOutcome::Cancelled
        } else {
            InvocationOutcome::Failed
        },
        prices,
        pricing_diagnostic: schedule.diagnostic,
        calls,
    };
    store.atomic_create(
        format!("{path}/usage.json"),
        &serde_json::to_vec(&metering)?,
    )?;
    let response = output
        .map_err(|error| anyhow::anyhow!(error.detail()))?
        .final_text;
    anyhow::ensure!(
        response.len() <= 1024 * 1024,
        "workflow provider response exceeds limit"
    );
    Ok(response)
}
