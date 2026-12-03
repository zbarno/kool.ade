use super::*;
use crate::core::lifecycle::SpecDeltaRecordV1;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderEvidence {
    run: Uuid,
    origin: String,
    qa_report: String,
    product_spec: String,
    claim_sha256: String,
    response_sha256: String,
    deltas_sha256: String,
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn proof_path(a: &Assignment) -> String {
    format!("{}/attempt/validated.json", a.directory)
}

pub(crate) fn bind(
    store: &PlanningStore,
    a: &Assignment,
    run: Uuid,
    product_spec: &str,
    claim: &[u8],
    response: &str,
    deltas: &[SpecDeltaRecordV1],
) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(&ProviderEvidence {
        run,
        origin: a.origin.clone(),
        qa_report: a.report.clone(),
        product_spec: product_spec.into(),
        claim_sha256: hash(claim),
        response_sha256: hash(response.as_bytes()),
        deltas_sha256: hash(&serde_json::to_vec(deltas)?),
    })?;
    let file = proof_path(a);
    match store.atomic_create(&file, &bytes) {
        Ok(()) => Ok(()),
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                artifacts::read(store, &file)? == bytes,
                "validated SpecReconciler output changed"
            );
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

pub(super) fn verify(
    store: &PlanningStore,
    a: &Assignment,
    current: &SpecRevisionV1,
) -> anyhow::Result<String> {
    let proof = artifacts::read(store, &proof_path(a))?;
    let recorded: ProviderEvidence = serde_json::from_slice(&proof)?;
    let prefix = format!("{}/attempt", a.directory);
    let history = LifecycleStore::new(store).spec_revision_history(&a.qa.feature)?;
    let run = recorded.run.to_string();
    let (original, deltas) = history
        .iter()
        .find(|(r, _)| {
            r.produced_by_run_id.as_ref() == Some(&run) && r.origin_events.contains(&a.origin)
        })
        .ok_or_else(|| {
            anyhow::anyhow!("validated SpecReconciler invocation has no matching native revision")
        })?;
    anyhow::ensure!(
        recorded.origin == a.origin
            && recorded.qa_report == a.report
            && original.content_hash == recorded.product_spec
            && original.implementation_head_sha.as_ref() == Some(&a.qa.head)
            && original.seq <= current.seq
            && recorded.deltas_sha256 == hash(&serde_json::to_vec(deltas)?)
            && recorded.claim_sha256
                == hash(&artifacts::read(store, &format!("{prefix}/claim.json"))?)
            && recorded.response_sha256
                == hash(&artifacts::read(store, &format!("{prefix}/response.txt"))?),
        "persisted reconciliation input, result or specification history changed"
    );
    if original.seq != current.seq {
        let latest = history
            .iter()
            .find(|(r, _)| r.seq == current.seq)
            .ok_or_else(|| anyhow::anyhow!("missing native resolution revision"))?;
        anyhow::ensure!(
            !deltas.is_empty()
                && latest.1.len() == deltas.len()
                && latest.1.iter().zip(deltas).all(|(resolved, original)| {
                    let mut comparable = resolved.clone();
                    comparable.operator_decision = original.operator_decision.clone();
                    comparable.needs_user_reapproval = original.needs_user_reapproval;
                    comparable == *original
                }),
            "native decisions do not resolve the original SpecReconciler proposal"
        );
    }
    Ok(hash(&proof))
}
