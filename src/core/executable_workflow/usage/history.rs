//! Read only the claimed invocations owned by the requested definition and execution.
use super::*;
use crate::{
    artifacts::planning_store::PlanningStore, core::executable_workflow::StoredDefinition,
};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
};

#[derive(Clone, Debug)]
pub struct AttemptUsage {
    pub attempt: ProviderAttempt,
    pub evidence: UsageEvidence,
}

#[derive(Clone, Debug)]
pub enum UsageEvidence {
    Recorded(Box<InvocationUsage>),
    Legacy(Vec<ModelCallUsage>),
    ClaimOnly,
}

impl UsageEvidence {
    pub fn calls(&self) -> &[ModelCallUsage] {
        match self {
            Self::Recorded(record) => &record.calls,
            Self::Legacy(calls) => calls,
            Self::ClaimOnly => &[],
        }
    }
}

pub fn load(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<Vec<AttemptUsage>> {
    let mut results = Vec::new();
    for attempt in 1..=3 {
        for operation in [
            ProviderOperation::Generate { attempt },
            ProviderOperation::Revise { attempt },
        ] {
            read_attempt(
                store,
                ProviderAttempt {
                    definition: key,
                    execution,
                    operation,
                },
                &mut results,
            )?;
        }
    }
    let definition = match StoredDefinition::load(store, key) {
        Ok(definition) => definition,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == ErrorKind::NotFound =>
        {
            return Ok(results);
        }
        Err(error) => return Err(error.into()),
    };
    for node in definition.graph.nodes() {
        let node_id = || node.node_id.clone();
        if node.node_type == crate::core::executable_workflow::NodeType::RepairLoop {
            let limit = node
                .arguments
                .get("max_attempts")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("repair recipe has no attempt limit"))?;
            for failed_attempt in 1..usize::try_from(limit)? {
                read_attempt(
                    store,
                    ProviderAttempt {
                        definition: key,
                        execution,
                        operation: ProviderOperation::ValidationRepair {
                            node: node_id(),
                            failed_attempt,
                        },
                    },
                    &mut results,
                )?;
            }
            continue;
        }
        let operation = match (
            node.arguments.get("operation").and_then(|v| v.as_str()),
            node.arguments.get("capability").and_then(|v| v.as_str()),
        ) {
            (Some("specification.generate" | "planning.generate"), _) => {
                ProviderOperation::Draft { node: node_id() }
            }
            (_, Some("specification.reconcile")) => {
                ProviderOperation::Reconcile { node: node_id() }
            }
            (_, Some("github.publish_pr_if_authorized")) => {
                ProviderOperation::PreparePullRequest { node: node_id() }
            }
            _ if node.node_type == super::super::NodeType::ReviewLoop => {
                ProviderOperation::AggregateReview { node: node_id() }
            }
            _ => continue,
        };
        read_attempt(
            store,
            ProviderAttempt {
                definition: key,
                execution,
                operation,
            },
            &mut results,
        )?;
    }
    Ok(results)
}

fn read_attempt(
    store: &PlanningStore,
    attempt: ProviderAttempt,
    results: &mut Vec<AttemptUsage>,
) -> anyhow::Result<()> {
    let directory = attempt.directory();
    let claim = match attempt.operation {
        ProviderOperation::Generate { .. }
        | ProviderOperation::Revise { .. }
        | ProviderOperation::Draft { .. } => "invocation.json",
        ProviderOperation::AggregateReview { .. } => "intent.json",
        ProviderOperation::ValidationRepair { .. } => "repair-dispatch.json",
        _ => "claim.json",
    };
    if !store
        .resolve(Path::new(&format!("{directory}/{claim}")))?
        .try_exists()?
    {
        return Ok(());
    }
    let file = store.resolve(Path::new(&format!("{directory}/usage.json")))?;
    let evidence = match File::open(file) {
        Ok(file) => {
            const LIMIT: u64 = 2 * 1024 * 1024;
            let mut bytes = Vec::new();
            file.take(LIMIT + 1).read_to_end(&mut bytes)?;
            anyhow::ensure!(
                bytes.len() as u64 <= LIMIT,
                "workflow usage record exceeds its size limit"
            );
            #[derive(Deserialize)]
            #[serde(untagged)]
            enum Saved {
                Recorded(Box<InvocationUsage>),
                Legacy(Vec<ModelCallUsage>),
            }
            match serde_json::from_slice(&bytes)? {
                Saved::Recorded(record) => {
                    anyhow::ensure!(
                        record.schema_version == 1
                            && record.project == store.project_id
                            && record.attempt == attempt,
                        "workflow usage record belongs to another attempt or format"
                    );
                    UsageEvidence::Recorded(record)
                }
                Saved::Legacy(calls) => UsageEvidence::Legacy(calls),
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => UsageEvidence::ClaimOnly,
        Err(e) => return Err(e.into()),
    };
    results.push(AttemptUsage { attempt, evidence });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{artifacts::planning_store::StoreMode, core::executable_workflow::SourceFile};

    #[test]
    fn generation_history_before_compilation_preserves_unknown_and_rejects_misattribution() {
        let root = tempfile::tempdir().unwrap();
        let store = PlanningStore::new(Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
        let key = DefinitionKey {
            task_intent: Uuid::new_v4(),
            phase: SourceFile::Planning,
            version: std::num::NonZeroU32::MIN,
        };
        let execution = Uuid::new_v4();
        let attempt = |n| ProviderAttempt {
            definition: key,
            execution,
            operation: ProviderOperation::Generate { attempt: n },
        };
        let first = attempt(1).directory();
        let repair = attempt(2).directory();
        for path in [&first, &repair] {
            store
                .atomic_create(format!("{path}/invocation.json"), b"{}")
                .unwrap();
        }
        let old = ModelCallUsage {
            call_id: "old-call".into(),
            output_tokens: Some(6),
            reasoning_tokens: Some(3),
            ..Default::default()
        };
        store
            .atomic_create(
                format!("{first}/usage.json"),
                &serde_json::to_vec(&[old]).unwrap(),
            )
            .unwrap();
        let records = load(&store, key, execution).unwrap();
        assert_eq!(records.len(), 2);
        let calls = records[0].evidence.calls();
        assert_eq!(calls[0].output_tokens, Some(6));
        assert_eq!(calls[0].total_tokens, None);
        assert!(matches!(records[1].evidence, UsageEvidence::ClaimOnly));
        assert!(load(&store, key, Uuid::new_v4()).unwrap().is_empty());

        let candidate = DefinitionKey {
            phase: SourceFile::Implementation,
            version: std::num::NonZeroU32::new(2).unwrap(),
            ..key
        };
        let revision = ProviderAttempt {
            definition: candidate,
            execution,
            operation: ProviderOperation::Revise { attempt: 1 },
        };
        store
            .atomic_create(format!("{}/invocation.json", revision.directory()), b"{}")
            .unwrap();
        let attempts = load(&store, candidate, execution).unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].attempt, revision);
        assert!(matches!(attempts[0].evidence, UsageEvidence::ClaimOnly));

        let recorded = InvocationUsage {
            schema_version: 1,
            project: store.project_id,
            attempt: attempt(1),
            harness: "fixture".into(),
            provider: None,
            selected_model: None,
            requested_model: None,
            started_at: Utc::now(),
            ended_at: Utc::now(),
            duration_ms: 4,
            outcome: InvocationOutcome::Failed,
            prices: Default::default(),
            pricing_diagnostic: None,
            calls: vec![],
        };
        store
            .atomic_create(
                format!("{repair}/usage.json"),
                &serde_json::to_vec(&recorded).unwrap(),
            )
            .unwrap();
        assert!(
            load(&store, key, execution)
                .unwrap_err()
                .to_string()
                .contains("another attempt")
        );
    }
}
