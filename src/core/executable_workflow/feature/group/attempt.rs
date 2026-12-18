//! Native child observations serialize with other children of the same group.
use super::*;

#[derive(Debug)]
pub(crate) struct ChildAttempt {
    pub(super) task: Uuid,
    pub(super) id: Uuid,
    pub(super) slot: std::sync::Arc<ChildSlot>,
}

pub(crate) struct PrerequisiteBase {
    pub(crate) workspace: std::path::PathBuf,
    pub(crate) commit: String,
    pub(crate) context: String,
}

impl ChildAttempt {
    pub(crate) fn prerequisite_base(
        &self,
        code_root: &Path,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> anyhow::Result<Option<PrerequisiteBase>> {
        if self.slot.prerequisites.is_empty() {
            return Ok(None);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (code_root, cancel);
            anyhow::bail!("workflow prerequisite integration requires the supported Linux runtime");
        }
        #[cfg(target_os = "linux")]
        {
            let slot = &self.slot;
            slot.verify()?;
            let input = implementation_input(&slot.store, slot.key, slot.execution)?;
            let heads = slot
                .prerequisites
                .iter()
                .map(|(uid, head)| (uid.to_string(), head.clone()))
                .collect();
            let (workspace, commit) = crate::core::implementation::integrate_workflow_heads(
                &slot.store,
                code_root,
                slot.execution,
                &input.git_intent,
                &heads,
                cancel,
            )?;
            slot.verify()?;
            let mut context =
                String::from("Reviewed prerequisites included in the assigned checkout:\n");
            for (uid, head) in heads {
                context.push_str(&format!("Task {uid}: {head}\n"));
            }
            Ok(Some(PrerequisiteBase {
                workspace,
                commit,
                context,
            }))
        }
    }

    pub(crate) fn telemetry_scope(&self) -> crate::persistence::telemetry::record::WorkflowChild {
        crate::persistence::telemetry::record::WorkflowChild {
            project: self.slot.store.project_id,
            definition: self.slot.key,
            execution: self.slot.execution,
            group: self.slot.node.clone(),
            child: self.task,
            planning_uid: Some(self.slot.planning_uid.clone()),
            attempt: self.id,
        }
    }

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
        let _lock = super::lock_children(&slot.store, slot.key, slot.execution)?;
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
