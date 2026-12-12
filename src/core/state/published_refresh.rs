use super::PlannerState;

impl PlannerState {
    /// Explicitly refresh the published pin and safely reconcile the current
    /// private feature draft when its affected published documents are intact.
    pub fn refresh_published_spec_with_reconciliation(&mut self) -> anyhow::Result<()> {
        let mut store = self.planning_store.clone();
        store.published_spec_pin = None;
        let mut refreshed = Self::load_with_store(&self.repo_root, &store)?;
        if crate::core::apply::recover_stale_current(&refreshed)? {
            refreshed = Self::load_with_store(&self.repo_root, &refreshed.planning_store)?;
        }
        *self = refreshed;
        Ok(())
    }
}
