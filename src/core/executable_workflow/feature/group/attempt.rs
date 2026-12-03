//! Native child observations serialize with other children of the same group.
use super::*;

#[derive(Debug)]
pub(crate) struct ChildAttempt {
    pub(super) task: Uuid,
    pub(super) id: Uuid,
    pub(super) slot: std::sync::Arc<ChildSlot>,
}

impl ChildAttempt {
    pub(crate) fn started(&self) -> anyhow::Result<()> {
        self.record(Transition::ChildStarted {
            node: self.slot.node.clone(),
            task: self.task,
            attempt: self.id,
        })
    }

    pub(crate) fn finished(&self, verified_head: Option<&str>) -> anyhow::Result<()> {
        if let Some(head) = verified_head {
            let record = LifecycleStore::new(&self.slot.store).load_task(&self.task.to_string())?;
            anyhow::ensure!(
                record.approved_plan_sha256 == self.slot.plan
                    && record.reviewed_code_head_sha.as_deref() == Some(head)
                    && record
                        .code_review
                        .as_ref()
                        .is_some_and(|receipt| receipt.decision
                            == crate::core::lifecycle::GateDecision::Approved),
                "child completion requires the native review receipt for its exact head"
            );
        }
        self.record(Transition::ChildFinished {
            node: self.slot.node.clone(),
            task: self.task,
            attempt: self.id,
            verified_head: verified_head.map(str::to_owned),
        })
    }

    fn record(&self, transition: Transition) -> anyhow::Result<()> {
        let slot = &self.slot;
        let lock_path = slot.store.resolve(Path::new(&format!(
            "{}/executions/{}-child-events.lock",
            slot.key.directory(),
            slot.execution
        )))?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lock.lock()?;
        let journal = WorkflowJournal::open(&slot.store, slot.key, slot.execution)?;
        let definition = StoredDefinition::load(&slot.store, slot.key)?;
        let events = journal.read()?;
        journal.append(ObservedEvent {
            schema_version: 1,
            execution: slot.execution,
            graph_digest: definition.graph.digest().into(),
            sequence: events.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition,
        })?;
        Ok(())
    }
}
