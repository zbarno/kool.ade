//! Run the native SpecReconciler on the reviewed aggregate and append its validated result to feature history.
use super::{
    evidence_items, map_deltas,
    request::{RequestInputs, build_request},
    spec_binding_hash, validate_delta,
};
use crate::{
    artifacts::planning_store::PlanningStore,
    core::{
        executable_workflow::{DefinitionKey, PlanningStage, feature::reconciliation},
        lifecycle::{
            LifecycleStore, SpecReconciliationStatusV1, SpecRevisionDraftV1, product_spec,
        },
    },
    harness::{AiHarness, prompt_catalog::RoleOutputV1},
    runtime_qa::RuntimeQaStore,
};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

pub(in crate::app::root) fn run(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
    harness: &dyn AiHarness,
) -> anyhow::Result<PlanningStage> {
    let a = reconciliation::prepare(store, code, key, execution, cancel.clone())?;
    let lifecycle = LifecycleStore::new(store);
    let dir = &a.directory;
    std::fs::create_dir_all(store.resolve(Path::new(dir))?)?;
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .read(true)
        .create(true)
        .truncate(false)
        .open(store.resolve(Path::new(&format!("{dir}/reconciliation.lock")))?)?;
    lock.lock()?;
    let feature = lifecycle.load_feature(&a.qa.feature)?;
    let prior = lifecycle.load_spec_revision(&a.qa.feature)?;
    let spec = product_spec::current_product_text(store)?;
    let hash = spec_binding_hash(Some(&spec)).map_err(anyhow::Error::msg)?;
    if let Some(revision) = &prior
        && revision.origin_events.contains(&a.origin)
    {
        return reconciliation::record(store, key, execution, &a, revision);
    }
    let history_sequence = prior.as_ref().map_or(0, |r| r.seq);
    let scope = serde_json::to_vec(&(
        1u16,
        execution,
        &a.origin,
        &a.report,
        &hash,
        history_sequence,
        feature.revision,
    ))?;
    let run = Uuid::new_v5(&execution, &scope);
    let attempt = crate::core::executable_workflow::usage::ProviderAttempt {
        definition: key,
        execution,
        operation: crate::core::executable_workflow::usage::ProviderOperation::Reconcile {
            node: a.node.clone(),
        },
    };
    let invocation = attempt.directory();
    let checkout = crate::core::implementation::workflow_qa_checkout(
        store,
        code,
        execution,
        &a.input.git_intent,
        &a.qa.head,
        cancel.clone(),
    )?;
    let qa_store = RuntimeQaStore::new(
        RuntimeQaStore::local_root_for_workspace(store.project_id).map_err(anyhow::Error::msg)?,
    );
    let qa = qa_store
        .load_current_run(&a.request.qa_run_id)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(qa.0 == a.request, "native QA request changed");
    let workspace = store.project_id.to_string();
    let review_ref = format!("review:{}", a.qa.review_evidence);
    let qa_ref = format!("qa:{}", a.request.qa_run_id);
    let spec_ref = format!("current-spec:{hash}");
    let evidence = [
        (
            format!("plan:{}", a.input.snapshot.uid),
            "approved-plan",
            a.input.approved_contract.clone(),
        ),
        (
            review_ref.clone(),
            "aggregate-review",
            serde_json::to_string(&a.qa)?,
        ),
        (
            qa_ref.clone(),
            "persisted-runtime-qa",
            serde_json::to_string(&qa)?,
        ),
        (spec_ref.clone(), "current-product-specification", spec),
    ]
    .into_iter()
    .map(|(id, source, content)| evidence_items(&id, &workspace, source, &content))
    .collect::<Result<Vec<_>, _>>()
    .map_err(anyhow::Error::msg)?
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let (request, context, _) = build_request(RequestInputs {
        task: &a.request.parent_task_uid,
        workspace_uid: workspace,
        snapshot: &a.input.snapshot,
        decision_refs: vec![a.origin.clone(), a.request.qa_run_id.clone()],
        verified_refs: vec![review_ref, qa_ref, spec_ref],
        evidence_manifest: evidence,
        repository: checkout.path().into(),
        cancel: cancel.clone(),
        spec_sha256: hash.clone(),
    })
    .map_err(anyhow::Error::msg)?;
    let manifest = request
        .prompt_manifest
        .clone()
        .ok_or_else(|| anyhow::anyhow!("missing SpecReconciler manifest"))?;
    let claim = serde_json::to_vec(&(
        run,
        &manifest,
        format!("{:x}", Sha256::digest(request.prompt_body.as_bytes())),
        &a.report,
        &hash,
    ))?;
    let response = match store.atomic_create(format!("{invocation}/claim.json"), &claim) {
        Ok(()) => crate::app::root::executable_workflow::provider::invoke_prepared(
            store, harness, request, &attempt,
        )?,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                store.read(format!("{invocation}/claim.json"))? == claim,
                "specification reconciliation claim changed"
            );
            let saved = store.read(format!("{invocation}/response.txt")).map_err(|error| {
                anyhow::anyhow!("Cannot recover the SpecReconciler response. Inspect the existing invocation before retrying: {error}")
            })?;
            anyhow::ensure!(
                saved.len() <= 1024 * 1024,
                "saved reconciliation response exceeds limit"
            );
            String::from_utf8(saved)?
        }
        Err(error) => return Err(error.into()),
    };
    let RoleOutputV1::SpecDelta(proposal) =
        crate::harness::prompt_catalog::validate_output_with_manifest(
            &manifest, &response, &context,
        )
        .map_err(anyhow::Error::msg)?
    else {
        anyhow::bail!("SpecReconciler returned an unexpected schema")
    };
    validate_delta(&proposal, &context.required_requirements).map_err(anyhow::Error::msg)?;
    let current = reconciliation::prepare(store, code, key, execution, cancel.clone())?;
    anyhow::ensure!(
        !cancel.load(Ordering::Acquire)
            && current.origin == a.origin
            && current.report == a.report
            && product_spec::current_product_hash(store)? == hash
            && lifecycle.load_feature(&a.qa.feature)?.revision == feature.revision,
        "workflow, approved feature or product specification changed during reconciliation"
    );
    let deltas = map_deltas(
        &proposal,
        &[],
        &a.origin,
        false,
        &lifecycle,
        &a.qa.feature,
        store,
    )
    .map_err(anyhow::Error::msg)?;
    reconciliation::invocation::bind(store, &a, run, &hash, &claim, &response, &deltas)?;
    let empty = deltas.is_empty();
    let draft = SpecRevisionDraftV1 {
        content_hash: hash,
        source_revision: feature.revision,
        produced_by_run_id: Some(run.to_string()),
        origin_events: vec![a.origin.clone()],
        decision_refs: feature.decision_refs,
        delta_approval_refs: vec![],
        approved_target_hash: prior.and_then(|r| r.approved_target_hash).or_else(|| Some(a.qa.plan.clone())),
        implementation_head_sha: Some(a.qa.head.clone()),
        reconciliation_status: if empty {
            SpecReconciliationStatusV1::Synchronized
        } else {
            SpecReconciliationStatusV1::NeedsHumanDecision
        },
        no_change_reason: empty.then(|| "SpecReconciler compared the approved plan and current product specification with the reviewed integration and its passing independent QA evidence. No requirement delta was proposed.".into()),
        outcome_reason: (!empty).then(|| "Review the requirement deltas recorded for the integrated workflow revision.".into()),
        deltas,
    };
    let revision = lifecycle.append_spec_revision(&a.qa.feature, history_sequence, draft)?;
    reconciliation::record(store, key, execution, &a, &revision)
}
