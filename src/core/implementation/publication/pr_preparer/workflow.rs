//! Prepare the public description from native Feature evidence before asking for publication authority.
use super::*;
use crate::artifacts::planning_store::{PlanningStore, StoreError};
use crate::core::executable_workflow::feature::reconciliation::Assignment;
use sha2::{Digest, Sha256};

pub(crate) struct WorkflowProposalInput<'a> {
    pub assignment: &'a Assignment,
    pub branch: &'a str,
    pub repository: &'a Path,
    pub attempt: crate::core::executable_workflow::usage::ProviderAttempt,
    pub previously_prepared: bool,
    pub diff: String,
    pub commits: Vec<String>,
    pub files: Vec<String>,
    pub gates: String,
    pub verification: String,
}

pub(crate) fn prepare_workflow_proposal(
    store: &PlanningStore,
    input: WorkflowProposalInput<'_>,
    harness: &dyn AiHarness,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<String> {
    let a = input.assignment;
    let feature = LifecycleStore::new(store).load_feature(&a.qa.feature)?;
    let scope = request::bind_scope(request::ScopeInputs {
        task_uid: a.qa.task.to_string(),
        base_ref: format!("refs/heads/{}", a.input.git_intent.destination_ref),
        head_ref: format!("refs/heads/{}", input.branch),
        base: a.qa.source.clone(),
        head: a.qa.head.clone(),
        commits: input.commits,
        files: input.files,
        feature_plan: a.input.approved_contract.clone(),
        task_spec: serde_json::to_string(&a.input.snapshot.requirements)?,
        gate_evidence: input.gates,
        verified_report: input.verification,
        diff: input.diff,
    })?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + crate::core::turn::configured_turn_timeout(),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    let req = request::render_request(
        request::RequestSubject {
            workspace_uid: store.project_id.to_string(),
            feature: &feature,
            task_uid: &scope.expected.task_uid,
            repository: input.repository,
            reviewed_task_refs: vec![format!(
                "{}:plan={}:reviewed-head={}:reviewed-subject={}",
                a.qa.task, a.qa.plan, a.qa.head, a.qa.review_subject
            )],
            approved_subtasks: feature
                .task_uids
                .iter()
                .map(|uid| format!("{uid}:plan={}", a.qa.plan))
                .collect(),
        },
        &scope,
        &runner,
    )?;
    let dir = input.attempt.directory();
    let path = format!("{dir}/claim.json");
    let claim = serde_json::to_vec(&(
        &scope.scope_sha256,
        &req.manifest,
        format!("{:x}", Sha256::digest(req.request.prompt_body.as_bytes())),
    ))?;
    // A saved proposal or usage record cannot reauthorize a provider dispatch after claim loss.
    if !store.resolve(Path::new(&path))?.try_exists()? {
        let response = store.resolve(Path::new(&format!("{dir}/response.txt")))?;
        let usage = store.resolve(Path::new(&format!("{dir}/usage.json")))?;
        anyhow::ensure!(
            !input.previously_prepared && !response.try_exists()? && !usage.try_exists()?,
            "PR Preparer claim is missing for a prior invocation"
        );
    }
    let response = match store.atomic_create(&path, &claim) {
        Ok(()) => crate::harness::workflow_response::invoke_prepared(
            store,
            harness,
            req.request,
            &input.attempt,
        )?,
        Err(StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                store.read(&path)? == claim,
                "PR Preparer scope changed after dispatch"
            );
            let saved = store.read(format!("{dir}/response.txt")).map_err(|error| {
                anyhow::anyhow!("Cannot recover the previous PR Preparer response: {error}")
            })?;
            anyhow::ensure!(
                saved.len() <= 1024 * 1024,
                "saved PR Preparer response exceeds limit"
            );
            String::from_utf8(saved)?
        }
        Err(error) => return Err(error.into()),
    };
    runner.remaining()?;
    let receipt = validate_response(&scope, &req.manifest, &response)?;
    body::render(&receipt, &scope, None)
}
