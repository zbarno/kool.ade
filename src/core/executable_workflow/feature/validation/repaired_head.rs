use super::*;
use std::collections::BTreeSet;

pub(in crate::core::executable_workflow::feature) struct Revision {
    pub(in crate::core::executable_workflow::feature) head: String,
    pub(in crate::core::executable_workflow::feature) authors: BTreeSet<(String, String)>,
}

pub(in crate::core::executable_workflow::feature) fn resolve(
    store: &PlanningStore,
    directory: &str,
    node_id: &str,
    original_head: &str,
    events: &[ObservedEvent],
) -> anyhow::Result<Revision> {
    let mut head = original_head.to_string();
    let mut authors = BTreeSet::new();
    for event in events {
        let Transition::ValidationRepairApplied {
            node,
            failed,
            candidate,
            next_attempt,
        } = &event.transition
        else {
            continue;
        };
        if node != node_id {
            continue;
        }
        let previous = next_attempt
            .checked_sub(1)
            .ok_or_else(|| anyhow::anyhow!("invalid repair attempt"))?;
        let dir = format!("{directory}/{node}/attempt-{previous}");
        let bytes = artifacts::read(store, &format!("{dir}/repair-candidate.json"))?;
        let response = artifacts::read(store, &format!("{dir}/repair-provider-result.json"))?;
        let prior = artifacts::read(store, &format!("{dir}/result.json"))?;
        let receipt: serde_json::Value = serde_json::from_slice(&bytes)?;
        let source: Evidence = serde_json::from_slice(&prior)?;
        let identity = Uuid::new_v5(&Uuid::parse_str(&source.operation)?, failed.as_bytes());
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == *candidate
                && format!("{:x}", Sha256::digest(&prior)) == *failed
                && source.head == head
                && !source.recorded_verdict("failed_validation_ref")?
                && receipt["operation"] == identity.to_string()
                && receipt["failed_validation_ref"] == *failed
                && receipt["failed_head"] == head
                && receipt["response_sha256"] == format!("{:x}", Sha256::digest(&response)),
            "repaired revision no longer matches its recorded validation or author response"
        );
        verify_logs(store, &dir, &source)?;
        let author = |key: &str| -> anyhow::Result<String> {
            let value = receipt[key]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing repair execution identity"))?;
            Ok(Uuid::parse_str(value)?.to_string())
        };
        authors.insert((author("author_run")?, author("author_session")?));
        let next = receipt["head"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing repaired commit"))?;
        anyhow::ensure!(
            crate::execution::contract::is_valid_sha(next) && next != head,
            "invalid repaired commit"
        );
        head = next.to_string();
    }
    Ok(Revision { head, authors })
}
