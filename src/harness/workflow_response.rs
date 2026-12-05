//! Record a workflow provider response and its observed usage in private application storage.
use super::{AiHarness, LiveProgress, PlanningRequest};
use crate::artifacts::planning_store::PlanningStore;
use std::sync::mpsc;

pub(crate) fn invoke_prepared(
    store: &PlanningStore,
    harness: &dyn AiHarness,
    mut request: PlanningRequest,
    path: &str,
) -> anyhow::Result<String> {
    let (progress, updates) = mpsc::channel();
    request.progress_tx = progress;
    let (output, calls) = std::thread::scope(|scope| {
        let observer = scope.spawn(move || {
            let mut progress = LiveProgress::default();
            for update in updates {
                progress.update(update);
            }
            progress.model_calls
        });
        let result = harness.execute(&request);
        drop(request);
        (result, observer.join())
    });
    let calls = calls.map_err(|_| anyhow::anyhow!("workflow usage observer stopped"))?;
    store.atomic_create(format!("{path}/usage.json"), &serde_json::to_vec(&calls)?)?;
    let response = output
        .map_err(|error| anyhow::anyhow!(error.detail()))?
        .final_text;
    anyhow::ensure!(
        response.len() <= 1024 * 1024,
        "workflow provider response exceeds limit"
    );
    store.atomic_create(format!("{path}/response.txt"), response.as_bytes())?;
    Ok(response)
}
