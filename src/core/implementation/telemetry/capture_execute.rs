use super::CaptureHarness;
use crate::harness::{HarnessOutcome, LiveProgress, PlanningRequest, ReviewExecutionIdentity};
use std::{sync::mpsc, time::Instant};

pub(crate) fn execute_plan_review(
    harness: &dyn crate::harness::AiHarness,
    request: &PlanningRequest,
    project_root: &std::path::Path,
    feature: &str,
    identity: &ReviewExecutionIdentity,
) -> Result<HarnessOutcome, crate::error::AppError> {
    let mut capture = CaptureHarness::new(
        harness,
        project_root,
        project_root,
        "",
        None,
        request.task_id.as_deref(),
    );
    capture.feature = Some(feature.to_owned());
    execute(&capture, request, Some(identity))
}

pub(crate) fn execute_investigation(
    harness: &dyn crate::harness::AiHarness,
    request: &PlanningRequest,
    item: &crate::domain::OpenItem,
) -> Result<HarnessOutcome, crate::error::AppError> {
    let root = &request.repo_root;
    let task = item.task_intent_uid.as_deref().or(item.uid.as_deref());
    let mut capture = CaptureHarness::new(harness, root, root, "", None, task);
    capture.feature.clone_from(&item.feature_id);
    execute(&capture, request, None)
}

pub(super) fn execute(
    capture: &CaptureHarness<'_>,
    request: &PlanningRequest,
    identity: Option<&ReviewExecutionIdentity>,
) -> Result<HarnessOutcome, crate::error::AppError> {
    let schedule = crate::persistence::telemetry::pricing::CapturedSchedule::load();
    let start = Instant::now();
    let (tx, rx) = mpsc::channel();
    let mut captured = request.clone();
    captured.progress_tx = tx;
    if let Some(identity) = identity {
        captured.review_identity = Some(identity.clone());
    }
    if captured.mode == crate::harness::ExecutionMode::Implementation {
        captured.runtime_config_source = Some(capture.runtime_config_source.clone());
    }
    let (execution, latest) = std::thread::scope(|scope| {
        let target = request.progress_tx.clone();
        let reader = scope.spawn(move || {
            let mut aggregate = LiveProgress::default();
            let mut saw_progress = false;
            while let Ok(mut progress) = rx.recv() {
                if progress.prompt_manifest.is_none() {
                    progress.prompt_manifest = request.prompt_manifest.clone();
                }
                let _ = target.send(progress.clone());
                aggregate.update(progress);
                saw_progress = true;
            }
            saw_progress.then_some(aggregate)
        });
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(identity) = identity {
                capture.inner.execute_review(&captured, identity)
            } else {
                capture.inner.execute(&captured)
            }
        }));
        drop(captured);
        (result, reader.join().ok().flatten())
    });
    let outcome = match &execution {
        Ok(result) => super::invocation_outcome(result),
        Err(_) => "interrupted",
    };
    if let Some(error) =
        capture.persist(request, start, latest.clone(), outcome, identity, &schedule)
    {
        capture
            .telemetry_complete
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if identity.is_some() {
            return Err(crate::error::AppError::Other(format!(
                "Independent reviewer run identity could not be durably recorded: {error}"
            )));
        }
        let mut progress = latest.unwrap_or_default();
        progress.activity = Some(format!(
            "Invocation telemetry could not be saved: {error}. Work continues; metrics may be incomplete."
        ));
        let _ = request.progress_tx.send(progress);
    }
    match execution {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}
