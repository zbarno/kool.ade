use super::*;

/// Records Kool.ad/e's active implementation span independently from model
/// calls, even when no provider usage is available or a run ends with error.
pub(in crate::core::implementation) struct ActiveSpan {
    record: InvocationRecord,
    started: Instant,
    progress: std::sync::mpsc::Sender<LiveProgress>,
}

impl ActiveSpan {
    pub(in crate::core::implementation) fn new(
        capture: &CaptureHarness<'_>,
        progress: std::sync::mpsc::Sender<LiveProgress>,
    ) -> Self {
        let project = capture
            .project_root
            .canonicalize()
            .unwrap_or_else(|_| capture.project_root.clone());
        let mut record = InvocationRecord::new(project_slug(&project), "Kool.ad/e");
        record.session = Some(capture.session.clone());
        record.workflow_child = capture.workflow_child.clone();
        record.repository = capture.repository.clone();
        record.feature = capture.feature.clone();
        record.batch = capture.batch.clone();
        record.task = capture.task.clone();
        record.phase = Some("active_implementation".into());
        record.model_calls = Some(0);
        Self {
            record,
            started: Instant::now(),
            progress,
        }
    }
}

impl Drop for ActiveSpan {
    fn drop(&mut self) {
        let ended_at = chrono::Utc::now();
        let duration = self.started.elapsed();
        self.record.started_at =
            Some(ended_at - chrono::Duration::from_std(duration).unwrap_or_default());
        self.record.ended_at = Some(ended_at);
        self.record.duration_millis = Some(duration.as_millis().min(u128::from(u64::MAX)) as u64);
        self.record.outcome = "ended".into();
        let slug = self.record.project.clone();
        if let Err(error) = crate::persistence::telemetry::append(&slug, &self.record) {
            let _ = self.progress.send(LiveProgress {
                activity: Some(format!("Active-time telemetry could not be saved: {error}. Work continues; metrics may be incomplete.")),
                ..Default::default()
            });
        }
    }
}
