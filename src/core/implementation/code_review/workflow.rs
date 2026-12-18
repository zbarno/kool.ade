//! Build an independent CodeReviewer request for the complete validated workflow revision.
use super::*;
use crate::{
    artifacts::planning_store::PlanningStore,
    core::{executable_workflow::feature::ImplementationInput, lifecycle::LifecycleStore},
    harness::prompt_catalog::{PromptManifest, ReviewVerdictV1},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
pub(crate) struct AggregateReview {
    #[serde(skip)]
    pub diff_sha256: String,
    #[serde(skip)]
    pub authors: BTreeSet<(String, String)>,
    pub subject: String,
    pub head: String,
    pub validation: String,
    pub reviewer_run: String,
    pub reviewer_session: String,
    pub manifest: PromptManifest,
    pub verdict: ReviewVerdictV1,
}

impl AggregateReview {
    pub(crate) fn approved(&self) -> bool {
        receipt::is_approved_verdict(&self.verdict)
    }
}

pub(crate) struct AggregateContext<'a> {
    pub store: &'a PlanningStore,
    pub execution: uuid::Uuid,
    pub code: &'a Path,
    pub input: &'a ImplementationInput,
    pub head: &'a str,
    pub repair_authors: &'a BTreeSet<(String, String)>,
    pub heads: &'a BTreeMap<String, String>,
    pub report: &'a str,
    pub validation: &'a str,
    pub reviewer: &'a ReviewExecutionIdentity,
    pub attempt: crate::core::executable_workflow::usage::ProviderAttempt,
    pub harness: Option<&'a dyn AiHarness>,
    pub cancel: Arc<AtomicBool>,
}

pub(crate) fn review_aggregate(
    ctx: AggregateContext<'_>,
    saved: Option<&AggregateReview>,
) -> anyhow::Result<AggregateReview> {
    let AggregateContext {
        store,
        code,
        execution,
        input,
        head,
        heads,
        repair_authors,
        report,
        validation,
        reviewer,
        attempt,
        harness,
        cancel,
    } = ctx;
    let (workspace, _) = crate::core::implementation::prepare_workflow_clone(
        store,
        code,
        execution,
        &input.git_intent,
        cancel.clone(),
    )?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: Some(code.to_owned()),
        deadline: std::time::Instant::now() + crate::core::turn::configured_turn_timeout(),
        cancel: cancel.clone(),
        progress: mpsc::channel().0,
        authorization_verifier: None,
    };
    let base = &input.git_intent.source_sha;
    let scratch = super::super::integration::integrated_checkout(&workspace, head, base, &runner)?;
    let changes = format!("{base}...{head}");
    let patch = tempfile::NamedTempFile::new()?;
    runner.git_to_file_bounded(
        scratch.path(),
        &["diff", "--binary", &changes],
        patch.path(),
        super::super::MAX_REVIEW_DIFF_BYTES,
    )?;
    let diff = fs::read_to_string(patch.path())?;
    let paths = runner.git_nul_records(scratch.path(), &["diff", "--name-only", "-z", &changes])?;
    let requirements = input
        .snapshot
        .requirements
        .iter()
        .map(|r| format!("{}: {}", r.stable_id, r.text))
        .collect::<Vec<_>>();
    let mut authors = repair_authors.clone();
    let records = LifecycleStore::new(store);
    for (uid, expected) in heads {
        let task = records.load_task(uid)?;
        let planning = task
            .planning_item_uid
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing child identity"))?;
        let dir = super::super::state_paths::state_dir_by_task_uid(&store.root, planning)?
            .ok_or_else(|| anyhow::anyhow!("missing child execution"))?;
        let child = receipt::load_receipt(&dir, planning)?
            .ok_or_else(|| anyhow::anyhow!("missing child review receipt"))?;
        let child_base = super::super::integration::reviewed_child_base(
            &workspace, base, expected, &records, &task, &runner,
        )?;
        anyhow::ensure!(
            task.dependency_task_uids
                .iter()
                .all(|uid| heads.contains_key(uid)),
            "child review references a prerequisite outside this integration"
        );
        anyhow::ensure!(
            child.head_sha == *expected
                && task.approved_plan_sha256 == input.snapshot.content_hash
                && task.feature_uid == input.snapshot.feature_uid
                && task.reviewed_code_subject_sha256.as_deref() == Some(&child.subject_hash)
                && task.code_review.as_ref().is_some_and(|gate| {
                    gate.reviewer_run_id.as_deref() == Some(&child.reviewer_run_id)
                        && gate.decision == crate::core::lifecycle::GateDecision::Approved
                        && super::checklist_evidence::aggregate_receipt_matches(gate, &child)
                })
                && child.base_sha == child_base
                && task.reviewed_code_head_sha.as_ref() == Some(expected)
                && receipt::is_approved_verdict(&child.verdict),
            "child review no longer covers this integration"
        );
        authors.insert((child.author_run_id, child.author_session_id));
    }
    anyhow::ensure!(
        authors
            .iter()
            .all(|(run, session)| run != &reviewer.execution_id && session != &reviewer.session_id),
        "aggregate reviewer must be independent of every child author"
    );
    let (run, session) = authors
        .first()
        .ok_or_else(|| anyhow::anyhow!("missing child authors"))?;
    let primary = ReviewExecutionIdentity {
        execution_id: run.clone(),
        session_id: session.clone(),
        runtime_qa_screenshot_review: None,
    };
    let scope = serde_json::to_string(
        &serde_json::json!({"schema_version":1,"task":input.task_intent,"execution":execution,"plan":input.snapshot.content_hash,"base":base,"head":head,"validation":validation,"diff":digest(diff.as_bytes()),"affected_paths":paths,"requirements":requirements,"child_heads":heads,"authors":authors}),
    )?;
    let subject = digest(scope.as_bytes());
    let task = input.task_intent.to_string();
    let project = store.project_id.to_string();
    let (mut request, manifest, evidence_ids) = build_request(CodeReviewRequestInput {
        target: request::ReviewTarget {
            workspace_uid: Some(&project),
            task_uid: Some(&task),
            goal: &input.approved_contract,
            base,
            head,
            checkout: scratch.path(),
        },
        feature_uid: &input.snapshot.feature_uid,
        subject_hash: &subject,
        approved_plan_hash: &input.snapshot.content_hash,
        diff: &diff,
        spec: &input.approved_contract,
        report,
        app_verification: None,
        repair_checklist: None,
        checklist_test_bindings: None,
        approved_reference: None,
        review_policy_context: None,
        requirements: &requirements,
        subject_context: &scope,
        author: &primary,
        reviewer,
        arbitration: None,
    })?;
    request.cancel = cancel;
    let response = if let Some(prior) = saved {
        anyhow::ensure!(
            prior.manifest == manifest
                && prior.subject == subject
                && prior.head == head
                && prior.validation == validation
                && prior.reviewer_run == reviewer.execution_id
                && prior.reviewer_session == reviewer.session_id,
            "stored review does not match the independently reconstructed review request"
        );
        serde_json::to_string(&prior.verdict)?
    } else {
        let harness =
            harness.ok_or_else(|| anyhow::anyhow!("missing reviewer for new dispatch"))?;
        crate::harness::workflow_response::invoke_metered(
            store,
            harness,
            request,
            &attempt,
            |request| harness.execute_review(request, reviewer),
        )?
    };
    let verdict = super::verdict::check(
        &response,
        &subject,
        &evidence_ids,
        &requirements,
        &paths,
        super::verdict::ChecklistValidationContext {
            checklist_requirement_ids: None,
            has_application_verification: false,
            paths: &paths,
            diff_text: &diff,
            report_summary: validation,
            application_commands: &[],
            checklist_bindings: &[],
        },
    )?;
    Ok(AggregateReview {
        diff_sha256: digest(diff.as_bytes()),
        authors,
        subject,
        head: head.to_owned(),
        validation: validation.to_owned(),
        reviewer_run: reviewer.execution_id.clone(),
        reviewer_session: reviewer.session_id.clone(),
        manifest,
        verdict,
    })
}
