use super::*;

/// A pause can win the next slot while an already dispatched provider is returning.
/// Only its validated output may move past an intervening pause or resume.
pub(super) fn append(
    journal: &WorkflowJournal<'_>,
    mut event: ObservedEvent,
) -> anyhow::Result<()> {
    loop {
        let Err(error) = journal.append(event.clone()) else {
            return Ok(());
        };
        let history = journal.read()?;
        let Some(intervening) = history.get((event.sequence - 1) as usize..) else {
            return Err(error.into());
        };
        if intervening.is_empty()
            || !intervening
                .iter()
                .all(|e| matches!(e.transition, Transition::Paused | Transition::Resumed))
        {
            return Err(error.into());
        }
        if !matches!(
            event.transition,
            Transition::ArtifactProduced { .. } | Transition::ValidationRepairApplied { .. }
        ) {
            // Re-evaluate the scheduler decision against the new control state.
            return Ok(());
        }
        event.sequence = history.len() as u64 + 1;
        event.observed_at = chrono::Utc::now();
    }
}
