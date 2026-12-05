//! Explicit operator consent for a single frozen hosted PR proposal.
use crate::artifacts::planning_store::PlanningStore;
use crate::core::executable_workflow::{
    DefinitionKey,
    feature::publication::{PublicationCandidate, publication_scope},
};
use crate::core::lifecycle::GateReceipt;
use crate::core::lifecycle::LifecycleStore;
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Authorization {
    candidate: PublicationCandidate,
    receipt: GateReceipt,
}

impl PublicationCandidate {
    fn observe_approval(
        &self,
        store: &PlanningStore,
        key: DefinitionKey,
        execution: Uuid,
        scope: &str,
        receipt: &GateReceipt,
    ) -> anyhow::Result<()> {
        use crate::core::executable_workflow::{
            ObservedEvent, StoredDefinition, Transition, WorkflowJournal,
        };
        let graph = StoredDefinition::load(store, key)?.graph;
        let journal = WorkflowJournal::open(store, key, execution)?;
        let events = journal.read()?;
        for event in &events {
            if let Transition::PublicationAuthorized {
                node,
                preview,
                scope: observed,
                receipt: prior,
            } = &event.transition
                && node == &self.node
            {
                anyhow::ensure!(
                    preview == &self.preview && observed == scope && **prior == *receipt,
                    "workflow history and native publication approval disagree"
                );
                return Ok(());
            }
        }
        journal.append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: graph.digest().into(),
            sequence: events.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::PublicationAuthorized {
                node: self.node.clone(),
                preview: self.preview.clone(),
                scope: scope.to_owned(),
                receipt: Box::new(receipt.clone()),
            },
        })?;
        Ok(())
    }

    fn digest(&self) -> anyhow::Result<String> {
        Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(self)?)))
    }

    fn authorization_path(&self, key: DefinitionKey, execution: Uuid) -> String {
        format!(
            "{}/results/{execution}/pr-authorization-{}.json",
            key.directory(),
            self.work_item
        )
    }

    fn saved(
        &self,
        store: &PlanningStore,
        key: DefinitionKey,
        execution: Uuid,
        digest: &str,
    ) -> anyhow::Result<Option<Authorization>> {
        let bytes = match store.read(self.authorization_path(key, execution)) {
            Ok(bytes) => bytes,
            Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let saved: Authorization = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(
            saved.candidate == *self
                && saved
                    .receipt
                    .approves_pull_request(&self.work_item.to_string(), Some(digest)),
            "recorded publication approval and current scope differ"
        );
        Ok(Some(saved))
    }
}

impl LifecycleStore<'_> {
    pub(crate) fn workflow_pr_readiness(
        &self,
        key: DefinitionKey,
        execution: Uuid,
        subject: &str,
    ) -> anyhow::Result<(String, bool)> {
        let candidate = publication_scope(self.store, key, execution, subject)?;
        let digest = candidate.digest()?;
        let Some(saved) = candidate.saved(self.store, key, execution, &digest)? else {
            return Ok((digest, false));
        };
        // A restart can land between persisting consent and recording its observation.
        self.store.with_consistent_read(|| {
            candidate.observe_approval(self.store, key, execution, &digest, &saved.receipt)
        })?;
        Ok((digest, true))
    }

    pub(crate) fn approved_workflow_pr(
        &self,
        key: DefinitionKey,
        execution: Uuid,
        preview: &str,
    ) -> anyhow::Result<(PublicationCandidate, GateReceipt)> {
        let candidate = publication_scope(self.store, key, execution, preview)?;
        let digest = candidate.digest()?;
        let saved = candidate
            .saved(self.store, key, execution, &digest)?
            .ok_or_else(|| {
                anyhow::anyhow!("pull request requires explicit publication approval")
            })?;
        self.store.with_consistent_read(|| {
            candidate.observe_approval(self.store, key, execution, &digest, &saved.receipt)
        })?;
        Ok((candidate, saved.receipt))
    }

    /// Called only from a click on the live execution's authorization action.
    pub(crate) fn authorize_workflow_pr(
        &self,
        key: DefinitionKey,
        execution: Uuid,
        preview: &str,
        displayed_scope: &str,
    ) -> anyhow::Result<()> {
        let store = self.store;
        let revision = store.revision()?;
        let candidate = publication_scope(self.store, key, execution, preview)?;
        let digest = candidate.digest()?;
        anyhow::ensure!(
            digest == displayed_scope,
            "the displayed PR scope changed; inspect the current preview"
        );
        store.with_consistent_read(|| {
            anyhow::ensure!(
                store.revision()? == revision,
                "the project changed while authorizing the PR"
            );
            if let Some(saved) = candidate.saved(self.store, key, execution, &digest)? {
                return candidate.observe_approval(store, key, execution, &digest, &saved.receipt);
            }
            let path = candidate.authorization_path(key, execution);
            let receipt = GateReceipt::approve_pull_request(
                &candidate.work_item.to_string(),
                &digest,
                chrono::Utc::now().timestamp_millis().try_into()?,
            );
            receipt.validate().map_err(anyhow::Error::msg)?;
            let approval = Authorization { candidate, receipt };
            store.atomic_create(path, &serde_json::to_vec(&approval)?)?;
            approval
                .candidate
                .observe_approval(store, key, execution, &digest, &approval.receipt)
        })
    }
}
