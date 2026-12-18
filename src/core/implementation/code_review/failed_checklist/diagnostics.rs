#[cfg(test)]
use crate::artifacts::planning_store::PlanningStore;
#[cfg(test)]
use crate::core::lifecycle::TaskRecord;

pub(super) fn invalid_state(stage: &'static str) -> anyhow::Error {
    #[cfg(test)]
    {
        anyhow::anyhow!("invalid state").context(format!("failed-checklist stage: {stage}"))
    }
    #[cfg(not(test))]
    {
        let _ = stage;
        anyhow::anyhow!("invalid state")
    }
}

pub(super) fn ensure_state(valid: bool, stage: &'static str) -> anyhow::Result<()> {
    if valid {
        Ok(())
    } else {
        Err(invalid_state(stage))
    }
}

#[cfg(test)]
pub(super) fn failed_checklist_evidence_diagnostic(
    planning_store: &PlanningStore,
    ticket: &str,
    task: &TaskRecord,
) -> anyhow::Result<super::FailedChecklistEvidence> {
    let runner = super::super::Runner {
        gh: String::new(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    super::failed_checklist_evidence_inner(planning_store, ticket, task, &runner)
}
