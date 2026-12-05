use super::super::*;
use super::chunks;
use crate::core::lifecycle::{FeatureGoal, TaskPhase, TaskRecord};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub(in crate::core::implementation::publication::pr_preparer) fn collect_scope(
    state: &Implementation,
    dir: &Path,
    runner: &Runner,
    task: &TaskRecord,
    included: &[TaskRecord],
    feature: &FeatureGoal,
) -> anyhow::Result<ProposalScope> {
    let head = runner.git(&state.task_repository, &["rev-parse", "HEAD"])?;
    anyhow::ensure!(
        state.verified_head.as_deref() == Some(head.as_str()),
        "integrated head changed before PR preparation"
    );
    let branch = runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])?;
    anyhow::ensure!(
        branch == state.branch,
        "integrated branch changed before PR preparation"
    );
    let base = runner.git(
        &state.task_repository,
        &[
            "rev-parse",
            "--verify",
            &format!("{}^{{commit}}", state.base_commit),
        ],
    )?;
    anyhow::ensure!(base == state.base_commit, "PR base commit is not canonical");
    let crate::core::implementation::publication::git_scope::GitChanges {
        commits,
        files,
        diff,
    } = crate::core::implementation::publication::git_scope::collect(
        &state.task_repository,
        dir,
        &base,
        &head,
        runner,
    )?;
    let feature_plan = format!(
        "Intent:\n{}\n\nApproved draft:\n{}",
        feature.original_intent, feature.draft
    );
    let task_spec = format!(
        "Task:\n{}\n\nApproved task specification:\n{}",
        state.ticket_text,
        state
            .approved_specification
            .as_deref()
            .unwrap_or(&state.ticket_text)
    );
    let gate_evidence = serde_json::to_string(
        &included
            .iter()
            .map(|record| TaskGateEvidence {
                task_uid: &record.task_uid,
                revision: record.revision,
                phase: record.phase,
                approved_plan_sha256: &record.approved_plan_sha256,
                implementation_sha256: record.implementation_sha256.as_deref(),
                reviewed_code_head_sha: record.reviewed_code_head_sha.as_deref(),
                reviewed_code_subject_sha256: record.reviewed_code_subject_sha256.as_deref(),
                code_review: &record.code_review,
                runtime_qa: &record.runtime_qa,
                spec_reconciliation: &record.spec_reconciliation,
            })
            .collect::<Vec<_>>(),
    )?;
    let verified_report = fs::read_to_string(dir.join("verified-report.json"))?;
    anyhow::ensure!(
        !verified_report.trim().is_empty(),
        "PR Preparer requires the application-validated verification report"
    );

    let base_ref = format!("refs/heads/{}", state.base);
    let head_ref = format!("refs/heads/{}", state.branch);
    bind_scope(ScopeInputs {
        task_uid: task.task_uid.clone(),
        base_ref,
        head_ref,
        base,
        head,
        commits,
        files,
        feature_plan,
        task_spec,
        gate_evidence,
        verified_report,
        diff,
    })
}

pub(in crate::core::implementation::publication::pr_preparer) struct ScopeInputs {
    pub task_uid: String,
    pub base_ref: String,
    pub head_ref: String,
    pub base: String,
    pub head: String,
    pub commits: Vec<String>,
    pub files: Vec<String>,
    pub feature_plan: String,
    pub task_spec: String,
    pub gate_evidence: String,
    pub verified_report: String,
    pub diff: String,
}
pub(in crate::core::implementation::publication::pr_preparer) fn bind_scope(
    inputs: ScopeInputs,
) -> anyhow::Result<ProposalScope> {
    let ScopeInputs {
        task_uid,
        base_ref,
        head_ref,
        base,
        head,
        commits,
        files,
        feature_plan,
        task_spec,
        gate_evidence,
        verified_report,
        diff,
    } = inputs;
    let mut evidence_ids = Vec::new();
    extend_chunk_ids(&mut evidence_ids, "approved-feature-plan", &feature_plan);
    extend_chunk_ids(&mut evidence_ids, "approved-task-spec", &task_spec);
    extend_chunk_ids(&mut evidence_ids, "lifecycle-gates", &gate_evidence);
    extend_chunk_ids(&mut evidence_ids, "verified-test-report", &verified_report);
    extend_chunk_ids(&mut evidence_ids, "integrated-diff", &diff);
    let mut manifest_chunks = 1usize;
    let (scope_sha256, scope_manifest) = loop {
        let mut ids = evidence_ids.clone();
        ids.extend((0..manifest_chunks).map(|index| format!("pr-scope-manifest-{index}")));
        let expected = ExpectedProposal {
            task_uid: task_uid.clone(),
            base_ref: base_ref.clone(),
            head_ref: head_ref.clone(),
            commits: commits.clone(),
            files: files.clone(),
            evidence_ids: ids,
        };
        let hash_input = serde_json::to_vec(&(
            &expected,
            &base,
            &head,
            &feature_plan,
            &task_spec,
            &gate_evidence,
            &verified_report,
            &diff,
        ))?;
        let scope_sha256 = format!("{:x}", Sha256::digest(hash_input));
        let manifest = serde_json::json!({
            "task_uid": expected.task_uid,
            "base_ref": expected.base_ref,
            "head_ref": expected.head_ref,
            "commits": expected.commits,
            "files": expected.files,
            "evidence": expected.evidence_ids,
            "scope_sha256": scope_sha256,
        })
        .to_string();
        let actual_chunks = chunks(&manifest).count();
        if actual_chunks == manifest_chunks {
            break (scope_sha256, manifest);
        }
        manifest_chunks = actual_chunks;
    };
    evidence_ids.extend((0..manifest_chunks).map(|index| format!("pr-scope-manifest-{index}")));
    Ok(ProposalScope {
        expected: ExpectedProposal {
            task_uid: task_uid.clone(),
            base_ref,
            head_ref,
            commits,
            files,
            evidence_ids,
        },
        scope_sha256,
        feature_plan,
        task_spec,
        gate_evidence,
        verified_report,
        diff,
        scope_manifest,
    })
}
pub(in crate::core::implementation::publication::pr_preparer) fn validate_included_tasks(
    parent: &TaskRecord,
    tasks: &[TaskRecord],
) -> anyhow::Result<()> {
    anyhow::ensure!(
        tasks.iter().any(|task| task.task_uid == parent.task_uid)
            && tasks.len() == parent.subtask_uids.len() + 1,
        "PR preparation scope does not contain the parent and its full subtask set"
    );
    for child_uid in &parent.subtask_uids {
        let child = tasks
            .iter()
            .find(|task| task.task_uid == *child_uid)
            .ok_or_else(|| anyhow::anyhow!("PR preparation scope omits an approved subtask"))?;
        anyhow::ensure!(
            child.phase == TaskPhase::Done
                && child.parent_task_uid.as_deref() == Some(parent.task_uid.as_str())
                && child.feature_uid == parent.feature_uid,
            "PR preparation includes a subtask without completed parent ownership"
        );
    }
    Ok(())
}

fn extend_chunk_ids(ids: &mut Vec<String>, prefix: &str, content: &str) {
    ids.extend(
        chunks(content)
            .enumerate()
            .map(|(index, _)| format!("{prefix}-{index}")),
    );
}
