use crate::{
    core::lifecycle::{GateDecision, TaskPhase},
    execution::docker::images::{ImageLock, RuntimeProfile},
    project_runtime::{AppSurface, RuntimeOperation, RuntimeReceiptState},
    runtime_qa::{
        QaBoundedLimitsV1, QaDependencyCacheRefV1, QaPlatform, QaRunMode, QaRunRequestV1,
    },
};
use sha2::Digest;

use super::ReviewedTaskInputs;
use super::artifact::artifact_bundle_sha256;
use super::task_spec::{acceptance_criteria, hash_task_spec};

pub(super) fn from_reviewed_task(
    inputs: ReviewedTaskInputs<'_>,
    lock: &ImageLock,
) -> Result<QaRunRequestV1, String> {
    let ReviewedTaskInputs {
        task,
        request_task_revision,
        task_text,
        implementation,
        target,
        startup_recipe_sha256,
        build,
        artifact_paths,
        dependency_cache_refs,
    } = inputs;
    if task.phase != TaskPhase::AwaitingRuntimeQa
        || task.planning_item_uid.as_deref() != implementation.task_uid.as_deref()
        || implementation.verified_head.as_deref() != Some(build.source_sha.as_str())
        || task.reviewed_code_head_sha.as_deref() != Some(build.source_sha.as_str())
        || task.implementation_sha256.as_deref()
            != task
                .code_review
                .as_ref()
                .map(|review| review.subject_sha256.as_str())
        || task.code_review.as_ref().is_none_or(|review| {
            review.decision != GateDecision::Approved
                || review.subject_uid != task.task_uid
                || review.author_run_id.is_none()
                || review.author_session_id.is_none()
                || review.reviewer_run_id.is_none()
                || review.reviewer_session_id.is_none()
        })
    {
        return Err("runtime QA requires the exact approved lifecycle review and verified implementation head".into());
    }
    let spec_sha = task
        .task_spec_sha256
        .as_deref()
        .ok_or_else(|| "runtime QA task has no immutable task-specification hash".to_owned())?;
    if hash_task_spec(&task.approved_plan_sha256, task_text)? != spec_sha {
        return Err(
            "runtime QA task text differs from its immutable reviewed specification".into(),
        );
    }
    let criteria = acceptance_criteria(task_text)?;
    let review = task.code_review.as_ref().expect("validated above");
    let subject = ReviewedSubject {
        namespace: uuid::Uuid::parse_str(&task.task_uid)
            .map_err(|_| "runtime QA task identity is invalid")?,
        revision: request_task_revision,
        task: &task.task_uid,
        item: task
            .planning_item_uid
            .as_deref()
            .ok_or("runtime QA planning item is missing")?,
        feature: &task.feature_uid,
        head: task
            .reviewed_code_head_sha
            .as_deref()
            .expect("reviewed head validated above"),
        diff_hash: task
            .implementation_sha256
            .as_deref()
            .ok_or("reviewed hash missing")?,
        review_hash: task
            .reviewed_code_subject_sha256
            .as_deref()
            .ok_or("reviewed code subject hash is missing from lifecycle state")?,
        plan: &task.approved_plan_sha256,
        author_run: review.author_run_id.as_deref().expect("validated above"),
        author_session: review
            .author_session_id
            .as_deref()
            .expect("validated above"),
        requirement_ids: (1..=criteria.len())
            .map(|i| format!("criterion-{i}"))
            .collect(),
        criteria,
        workflow: None,
    };
    from_subject(
        subject,
        TargetEvidence {
            target,
            startup_recipe_sha256,
            build,
            artifact_paths,
            dependency_cache_refs,
        },
        lock,
    )
}

pub(super) struct ReviewedSubject<'a> {
    pub namespace: uuid::Uuid,
    pub revision: u64,
    pub task: &'a str,
    pub item: &'a str,
    pub feature: &'a str,
    pub head: &'a str,
    pub diff_hash: &'a str,
    pub review_hash: &'a str,
    pub plan: &'a str,
    pub author_run: &'a str,
    pub author_session: &'a str,
    pub requirement_ids: Vec<String>,
    pub criteria: Vec<String>,
    pub workflow: Option<Box<crate::runtime_qa::QaWorkflowSubjectV1>>,
}

pub(super) struct TargetEvidence<'a> {
    pub target: &'a crate::project_runtime::AppTargetV1,
    pub startup_recipe_sha256: &'a str,
    pub build: &'a crate::project_runtime::RuntimeReceiptV1,
    pub artifact_paths: &'a [String],
    pub dependency_cache_refs: &'a [(String, crate::execution::contract::DependencyCacheRefV1)],
}

pub(super) fn from_subject(
    subject: ReviewedSubject<'_>,
    evidence: TargetEvidence<'_>,
    lock: &ImageLock,
) -> Result<QaRunRequestV1, String> {
    let TargetEvidence {
        target,
        startup_recipe_sha256,
        build,
        artifact_paths,
        dependency_cache_refs,
    } = evidence;
    if target.owning_task_id != subject.item
        || target.start_recipe_ref.is_none()
        || !matches!(
            target.capability_state,
            crate::project_runtime::TargetCapabilityState::Ready
                | crate::project_runtime::TargetCapabilityState::ReadyButUntested
        )
        || build.task_id != target.owning_task_id
        || build.target_id != target.target_id
        || build.operation != RuntimeOperation::Build
        || build.state != RuntimeReceiptState::Passed
        || build.exit_code != Some(0)
        || build.source_sha != subject.head
        || build.recipe_id != target.build_recipe_ref
        || artifact_paths.is_empty()
        || build.artifact_hashes.len() != artifact_paths.len()
        || artifact_paths
            .iter()
            .any(|path| !build.artifact_hashes.contains_key(path))
    {
        return Err("runtime QA has no successful build receipt for this reviewed task, head, and approved target".into());
    }
    if startup_recipe_sha256.len() != 64
        || !startup_recipe_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("trusted runtime QA driver profile identity is invalid".into());
    }
    let artifact_sha256 = artifact_bundle_sha256(artifact_paths, &build.artifact_hashes)?;
    let platform = match target.app_surface {
        AppSurface::Web => QaPlatform::Web,
        AppSurface::LinuxDesktop => QaPlatform::LinuxDesktop,
        AppSurface::HeadlessService => QaPlatform::HeadlessService,
        _ => {
            return Err(
                "the approved application target has no supported runtime QA driver".into(),
            );
        }
    };
    let (profile, profile_key) = match platform {
        QaPlatform::Web | QaPlatform::HeadlessService => (RuntimeProfile::BrowserQa, "browser_qa"),
        QaPlatform::LinuxDesktop => (RuntimeProfile::DesktopQa, "desktop_qa"),
    };
    let image = lock
        .select(profile, "amd64")
        .map_err(|error| error.message)?;
    let driver_profile_version = image
        .tool_versions
        .get("driver")
        .filter(|version| !version.trim().is_empty())
        .ok_or_else(|| {
            format!("the approved {profile_key} image profile has no reviewed driver version")
        })?;
    let cache_refs = qa_dependency_cache_refs(dependency_cache_refs);
    let cache_identity = format!(
        "{:x}",
        sha2::Sha256::digest(
            serde_json::to_vec(&cache_refs)
                .map_err(|_| { "runtime QA dependency cache identity could not be encoded" })?
        )
    );
    let execution_key = format!(
        "runtime-qa-v3:{:?}:{}:{}:{}:{}:{}:{}:{}",
        QaRunMode::Production,
        profile_key,
        image.digest,
        subject.revision,
        build.source_sha,
        subject.diff_hash,
        target.target_id,
        cache_identity,
    );
    let request = QaRunRequestV1 {
        workflow_subject: subject.workflow,
        schema_version: 2,
        mode: QaRunMode::Production,
        runtime_image_digest: Some(image.digest),
        runtime_image_profile: Some(profile),
        qa_run_id: uuid::Uuid::new_v5(&subject.namespace, execution_key.as_bytes())
            .hyphenated()
            .to_string(),
        parent_task_uid: subject.task.to_owned(),
        target_id: Some(target.target_id.clone()),
        planning_item_uid: Some(subject.item.to_owned()),
        feature_uid: subject.feature.to_owned(),
        code_head_sha: subject.head.to_owned(),
        build_artifact_sha256: artifact_sha256,
        complete_diff_hash: subject.diff_hash.to_owned(),
        review_subject_sha256: subject.review_hash.to_owned(),
        approved_spec_hash: subject.plan.to_owned(),
        requirement_ids: subject.requirement_ids,
        acceptance_criteria: subject.criteria,
        relevant_platforms: vec![platform],
        startup_recipe_ref: target.start_recipe_ref.clone().expect("validated above"),
        startup_recipe_sha256: startup_recipe_sha256.to_owned(),
        execution_session_id: uuid::Uuid::new_v5(
            &subject.namespace,
            format!("{execution_key}:session").as_bytes(),
        )
        .hyphenated()
        .to_string(),
        driver_profile_version: driver_profile_version.clone(),
        test_data_fixture_ref: target.fixture_ref.clone(),
        dependency_cache_refs: cache_refs,
        bounded_limits: QaBoundedLimitsV1 {
            max_scenarios: 32,
            max_actions_per_scenario: 64,
            max_total_actions: 512,
            timeout_seconds: 900,
            max_evidence_bytes: 64 * 1024 * 1024,
            max_screenshots: 128,
        },
        author_run_id: subject.author_run.to_owned(),
        author_session_id: subject.author_session.to_owned(),
    };
    request.validate()?;
    request.verify_desktop_git_bundle_artifact(artifact_paths)?;
    Ok(request)
}

fn qa_dependency_cache_refs(
    dependency_cache_refs: &[(String, crate::execution::contract::DependencyCacheRefV1)],
) -> Vec<QaDependencyCacheRefV1> {
    dependency_cache_refs
        .iter()
        .map(
            |(dependency_request_id, cache_ref)| QaDependencyCacheRefV1 {
                dependency_request_id: dependency_request_id.clone(),
                cache_ref: cache_ref.clone(),
            },
        )
        .collect()
}

#[cfg(test)]
#[path = "validated/tests.rs"]
mod tests;
