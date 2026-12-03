//! A reviewed headless visual exemption is separate from the required service/API run.
use super::{Project, request};
use crate::{
    core::lifecycle::GateReceipt,
    project_runtime::{AppSurface, ProjectRuntimeStore},
    runtime_qa::{
        QaApplicability, QaApplicabilityAssessmentV1, QaApplicabilityProposalV1, RuntimeQaStore,
    },
};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use uuid::Uuid;

struct Subject {
    prepared: request::PreparedRequest,
    revision: u64,
    refs: Vec<String>,
    context: String,
    store: RuntimeQaStore,
}
fn current(project: &Project, task: Uuid, run: Option<&str>) -> Result<Subject> {
    let (_, _, expected) = request::workflow::current::recorded(project, task)?;
    ensure!(
        run.is_none_or(|run| run == expected.qa_run_id),
        "workflow QA run changed"
    );
    let (prepared, revision) = request::workflow::current::prepare(project, &expected)?;
    ensure!(
        prepared.target.app_surface == AppSurface::HeadlessService,
        "selected target is not a headless service"
    );
    let runtime = ProjectRuntimeStore::new(&prepared.planning_store);
    let manifest = runtime
        .load_manifest()?
        .ok_or_else(|| anyhow::anyhow!("missing runtime manifest"))?;
    let receipts = runtime.headless_service_test_receipts(
        &expected.parent_task_uid,
        &prepared.target,
        &expected.code_head_sha,
    )?;
    let mut refs = vec![
        format!("workflow-qa-request:{}", expected.qa_run_id),
        format!(
            "runtime-manifest:{:x}",
            Sha256::digest(serde_json::to_vec(&manifest)?)
        ),
        format!("reviewed-code:{}", expected.code_head_sha),
        format!("approved-spec:{}", expected.approved_spec_hash),
        format!("target:{}", prepared.target.target_id),
    ];
    refs.extend(
        receipts
            .iter()
            .map(|r| format!("runtime-receipt:{}", r.receipt_id)),
    );
    let context = serde_json::to_string(
        &serde_json::json!({"acceptance_criteria":expected.acceptance_criteria,"service_receipts":receipts}),
    )?;
    let store = RuntimeQaStore::new(
        RuntimeQaStore::local_root_for_workspace(project.state.planning_store.project_id)
            .map_err(anyhow::Error::msg)?,
    );
    Ok(Subject {
        prepared,
        revision,
        refs,
        context,
        store,
    })
}
fn from_ticket(project: &Project, ticket: &str) -> Result<Subject> {
    let (task, run) = ticket
        .strip_prefix("workflow-run/")
        .and_then(|s| s.split_once('/'))
        .ok_or_else(|| anyhow::anyhow!("invalid workflow reference"))?;
    current(project, Uuid::parse_str(task)?, Some(run))
}
pub(in crate::app::root) fn prepare(
    project: &Project,
    ticket: &str,
) -> Result<(
    QaApplicabilityAssessmentV1,
    u64,
    String,
    String,
    String,
    std::path::PathBuf,
)> {
    let s = from_ticket(project, ticket)?;
    let req = s.prepared.request;
    let assessment=QaApplicabilityAssessmentV1{ schema_version:1,task_uid:req.parent_task_uid,target_id:s.prepared.target.target_id,
        app_surface:AppSurface::HeadlessService,code_sha:req.code_head_sha,approved_spec_hash:req.approved_spec_hash,
        applicability:QaApplicability::NotApplicable,reason:"The selected service has no visual interface. Approved API scenarios require independent execution.".into(),
        evidence_refs:s.refs, reviewer_execution_id:Uuid::new_v4().to_string(),reviewer_session_id:Uuid::new_v4().to_string(),approved_by:Uuid::new_v4().to_string(),manager_session_id:Uuid::new_v4().to_string(),
        recorded_at_unix_ms:chrono::Utc::now().timestamp_millis().try_into()? };
    Ok((
        assessment,
        s.revision,
        project.state.planning_store.project_id.to_string(),
        req.feature_uid,
        s.context,
        s.prepared.task_clone,
    ))
}
impl Subject {
    fn validate(&self, p: &QaApplicabilityProposalV1) -> Result<()> {
        p.validate().map_err(anyhow::Error::msg)?;
        let a = &p.assessment;
        let r = &self.prepared.request;
        ensure!(
            p.task_revision == self.revision
                && a.task_uid == r.parent_task_uid
                && a.code_sha == r.code_head_sha
                && a.approved_spec_hash == r.approved_spec_hash
                && a.target_id == self.prepared.target.target_id
                && a.app_surface == AppSurface::HeadlessService
                && a.applicability == QaApplicability::NotApplicable
                && a.evidence_refs == self.refs
                && r.reviewer_is_independent(&a.reviewer_execution_id, &a.reviewer_session_id),
            "visual applicability evidence changed"
        );
        Ok(())
    }
}
pub(in crate::app::root) fn save_review(
    project: &Project,
    p: &QaApplicabilityProposalV1,
) -> Result<()> {
    let s = current(project, Uuid::parse_str(&p.assessment.task_uid)?, None)?;
    s.validate(p)?;
    s.store
        .save_applicability_proposal(p)
        .map_err(anyhow::Error::msg)?;
    Ok(())
}
pub(in crate::app::root) fn approve(
    project: &Project,
    ticket: &str,
    revision: u64,
    hash: &str,
) -> Result<()> {
    let s = from_ticket(project, ticket)?;
    ensure!(
        s.revision == revision,
        "visual applicability review has a stale revision"
    );
    let r = &s.prepared.request;
    let p = s
        .store
        .load_applicability_proposal(&r.parent_task_uid, hash)
        .map_err(anyhow::Error::msg)?;
    s.validate(&p)?;
    let receipt = crate::app::root::runtime_qa_applicability::approval::manager_receipt(
        &r.parent_task_uid,
        revision,
        &r.complete_diff_hash,
        &p,
        hash,
    )
    .map_err(anyhow::Error::msg)?;
    receipt.validate().map_err(anyhow::Error::msg)?;
    if let Some((existing, _)) = decision(&s.store, r)? {
        ensure!(
            existing == hash,
            "another visual applicability decision has been recorded"
        );
        return Ok(());
    }
    s.store
        .save_workflow_visual_decision(&r.qa_run_id, &(hash.to_owned(), receipt))
        .map_err(anyhow::Error::msg)
}
pub(in crate::app::root) fn decision(
    store: &RuntimeQaStore,
    r: &crate::runtime_qa::QaRunRequestV1,
) -> Result<Option<(String, GateReceipt)>> {
    let Some((hash, receipt)) = store
        .workflow_visual_decision(&r.qa_run_id)
        .map_err(anyhow::Error::msg)?
    else {
        return Ok(None);
    };
    receipt.validate().map_err(anyhow::Error::msg)?;
    let p = store
        .load_applicability_proposal(&r.parent_task_uid, &hash)
        .map_err(anyhow::Error::msg)?;
    let revision = r
        .workflow_subject
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing workflow QA subject"))?
        .manifest_revision;
    let mut expected = crate::app::root::runtime_qa_applicability::approval::manager_receipt(
        &r.parent_task_uid,
        revision,
        &r.complete_diff_hash,
        &p,
        &hash,
    )
    .map_err(anyhow::Error::msg)?;
    expected.recorded_at_unix_ms = receipt.recorded_at_unix_ms;
    ensure!(
        receipt == expected
            && p.task_revision == revision
            && r.target_id.as_ref() == Some(&p.assessment.target_id)
            && p.assessment.code_sha == r.code_head_sha
            && p.assessment.approved_spec_hash == r.approved_spec_hash
            && p.assessment.applicability == QaApplicability::NotApplicable
            && p.assessment
                .evidence_refs
                .contains(&format!("workflow-qa-request:{}", r.qa_run_id))
            && r.reviewer_is_independent(
                &p.assessment.reviewer_execution_id,
                &p.assessment.reviewer_session_id
            ),
        "invalid visual applicability decision"
    );
    Ok(Some((hash, receipt)))
}
