use std::{collections::HashMap, path::Path};

use bollard::models::{ContainerCreateBody, HostConfig};

use super::super::{
    backend::PreparedDerivedImage,
    images::{ImageLock, SelectedImage},
};
use super::bounded_cargo::uses_locked_rust_verification_doc;
use super::{
    EXECUTION_LABEL, LEASE_LABEL, OWNER_LABEL, POLICY_LABEL, PRIVATE_FILES_TARGET, SandboxIdentity,
    TASK_LABEL, ValidatedWorkspace, WORKSPACE_LABEL, WORKSPACE_TARGET, denied, now_unix_ms,
    private_files,
};
use crate::execution::{contract::ExecutionRequestV1, errors::ExecutionError};

mod fetch_tmpfs;
mod lib_test_swap;
mod staged_quality;
pub(crate) use staged_quality::create_body_with_derived_approval;
pub(crate) use staged_quality::create_body_with_local_verification_swap;
#[cfg(test)]
pub(crate) use staged_quality::create_body_with_private_files;
#[cfg(test)]
pub(crate) use staged_quality::create_body_with_staged_quality_tools;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LocalBuildOptions<'a> {
    pub(crate) stage_quality_tools: bool,
    pub(crate) local_swap: Option<(&'a crate::execution::contract::ResourceBudgetV1, u64)>,
}

const STAGED_QUALITY_PATH: &str = "PATH=/run/koolade-runtime-qa/quality-tools:/usr/local/cargo/bin:/usr/local/rustup/toolchains/1.98.1-x86_64-unknown-linux-gnu/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// Fixed Docker create body. There are deliberately no user-supplied mount, namespace, or security fields.
pub fn create_body(
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    identity: &SandboxIdentity,
    image: &SelectedImage,
) -> Result<ContainerCreateBody, ExecutionError> {
    create_body_with_derived_approval(request, workspace, identity, image, None)
}

pub(super) fn create_body_inner(
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    identity: &SandboxIdentity,
    image: &SelectedImage,
    derived_approval: Option<&PreparedDerivedImage>,
    private_files_root: Option<&Path>,
    local_build: LocalBuildOptions<'_>,
) -> Result<ContainerCreateBody, ExecutionError> {
    request
        .validate_at(now_unix_ms())
        .map_err(|_| denied("Execution request or policy is invalid"))?;
    identity.validate()?;
    workspace.revalidate()?;
    let approved = if let Some(approval) = derived_approval {
        approval.matches(image)
    } else {
        let lock = ImageLock::bundled()
            .map_err(|_| denied("Approved executor image manifest is invalid"))?;
        let architecture = image.platform.strip_prefix("linux/").unwrap_or_default();
        let approved = lock
            .select(image.profile, architecture)
            .map_err(|_| denied("Sandbox image profile is not approved"))?;
        approved == *image
    };
    if !approved || image.digest != request.image_digest {
        return Err(denied(
            "Sandbox image does not match the approved request digest",
        ));
    }
    let labels = HashMap::from([
        (OWNER_LABEL.into(), identity.owner_instance_id.clone()),
        (EXECUTION_LABEL.into(), request.execution_id.clone()),
        (TASK_LABEL.into(), request.task_id.clone()),
        (
            WORKSPACE_LABEL.into(),
            format!(
                "{}:{}",
                request.workspace.project_id, request.workspace.task_id
            ),
        ),
        (POLICY_LABEL.into(), identity.policy_version.clone()),
        (
            LEASE_LABEL.into(),
            identity.lease_expires_unix_ms.to_string(),
        ),
    ]);
    let mut mounts = if request.policy.workspace_write_scope().is_none() {
        vec![private_files::bind_mount(
            &workspace.git_metadata,
            "/workspace/.git",
            true,
            false,
        )?]
    } else {
        Vec::new()
    };
    if let Some(root) = private_files_root {
        private_files::validate_root(root)?;
        mounts.push(private_files::bind_mount(
            root,
            PRIVATE_FILES_TARGET,
            true,
            true,
        )?);
    }
    let bounded_rust_build = image.profile == super::super::images::RuntimeProfile::Rust
        && super::bounded_cargo::uses_bounded_rust_build(
            request.mode,
            &request.argv,
            request.stdin.as_deref(),
        );
    let staged_rust_target = bounded_rust_build
        && request.policy.approved_recipe_command().is_none()
        && request.policy.workspace_write_scope().is_none()
        && !request.private_files_attached
        && private_files_root.is_none();
    let swap_bytes =
        eligible_local_verification_swap(request, staged_rust_target, local_build.local_swap)?;
    let swap_bytes = swap_bytes.max(eligible_local_lib_test_swap(
        request,
        staged_rust_target,
        derived_approval.is_none(),
        local_build.local_swap,
    )?);
    let temporary_bytes = request.resource_budget.temporary_disk_bytes / 5;
    let staged_rust_nextest = staged_rust_target
        && request.mode == crate::execution::contract::ExecutionModeV1::Verification
        && request.argv == ["sh", "-s"]
        && request.resource_budget.temporary_disk_bytes == 8192 * 1024 * 1024
        && request
            .stdin
            .as_deref()
            .is_some_and(super::uses_locked_rust_verification_nextest);
    let staged_rust_doc = staged_rust_target
        && request.mode == crate::execution::contract::ExecutionModeV1::Verification
        && request.argv == ["sh", "-s"]
        && request
            .stdin
            .as_deref()
            .is_some_and(uses_locked_rust_verification_doc);
    let rust_fetch_tmpfs = private_files_root.is_none() && fetch_tmpfs::is_eligible(request, image);
    let nextest_mount_sizes = staged_rust_nextest.then(|| {
        rust_verification_nextest_mount_sizes(request.resource_budget.temporary_disk_bytes)
    });
    let rust_mount_sizes = nextest_mount_sizes
        .as_ref()
        .map(|sizes| [sizes[0], sizes[1], sizes[2], sizes[3], sizes[4]])
        .or_else(|| {
            rust_fetch_tmpfs
                .then(|| fetch_tmpfs::mount_sizes(request.resource_budget.temporary_disk_bytes))
        })
        .or_else(|| {
            staged_rust_target.then(|| {
                rust_implementation_mount_sizes(request.resource_budget.temporary_disk_bytes)
            })
        });
    let mut tmpfs = HashMap::new();
    // The staged snapshot is materialized after container start. Planning mode
    // is sealed before any user command runs, while the image rootfs and .git
    // mount remain read-only throughout setup.
    let workspace_mode = "1777";
    let workspace_access = "rw";
    let workspace_exec =
        if request.mode == crate::execution::contract::ExecutionModeV1::PlanningReadOnly {
            "noexec"
        } else {
            "exec"
        };
    let workspace_bytes = rust_mount_sizes
        .as_ref()
        .map_or(temporary_bytes, |sizes| sizes[0]);
    tmpfs.insert(
        WORKSPACE_TARGET.into(),
        format!("{workspace_access},{workspace_exec},nosuid,nodev,size={workspace_bytes},mode={workspace_mode}"),
    );
    for (index, target) in ["/tmp", "/run", "/home/executor"].into_iter().enumerate() {
        let size = rust_mount_sizes
            .as_ref()
            .map_or(temporary_bytes, |sizes| sizes[index + 1]);
        let ownership = if staged_rust_nextest && target == "/home/executor" {
            ",uid=10001,gid=10001,mode=0700"
        } else {
            ""
        };
        tmpfs.insert(
            target.to_owned(),
            format!("rw,nosuid,nodev,noexec,size={size}{ownership}"),
        );
    }
    let runtime_qa_bytes = rust_mount_sizes
        .as_ref()
        .map_or(temporary_bytes, |sizes| sizes[4]);
    tmpfs.insert(
        "/run/koolade-runtime-qa".into(),
        format!("rw,nosuid,nodev,exec,size={runtime_qa_bytes},uid=10001,gid=10001,mode=0700"),
    );
    if let (true, Some(sizes)) = (staged_rust_nextest, nextest_mount_sizes.as_ref()) {
        tmpfs.insert(
            "/t".into(),
            format!(
                "rw,nosuid,nodev,exec,size={},uid=10001,gid=10001,mode=0700",
                sizes[5]
            ),
        );
    }
    let mut environment = super::environment::variables(
        request,
        image,
        staged_rust_target,
        staged_rust_nextest,
        staged_rust_doc,
    );
    if super::uses_implementation_git_inspection(
        request.mode,
        &request.argv,
        request.stdin.as_deref(),
    ) {
        environment.extend([
            "GIT_OPTIONAL_LOCKS=0".into(),
            "GIT_CONFIG_NOSYSTEM=1".into(),
            "GIT_CONFIG_GLOBAL=/dev/null".into(),
            "GIT_NO_REPLACE_OBJECTS=1".into(),
            "GIT_NO_LAZY_FETCH=1".into(),
            "GIT_TERMINAL_PROMPT=0".into(),
            "GIT_PAGER=cat".into(),
        ]);
    }
    if local_build.stage_quality_tools {
        environment.push(STAGED_QUALITY_PATH.into());
    }
    let mut runtime_directories = vec![
        "/home/executor/.npm",
        "/home/executor/.cargo",
        "/home/executor/.cache/koolade/pip/wheels",
        "/home/executor/go",
    ];
    if staged_rust_target {
        runtime_directories.push("/run/koolade-runtime-qa/cargo-target");
    }
    let entrypoint_setup = format!(
        "mkdir -p {} && while :; do sleep 3600; done",
        runtime_directories.join(" ")
    );
    // `/workspace/.git` is protected by a nested read-only mount, never by command filtering.
    Ok(ContainerCreateBody {
        user: Some("10001:10001".into()),
        env: Some(environment),
        attach_stdin: Some(false),
        attach_stdout: Some(false),
        attach_stderr: Some(false),
        tty: Some(false),
        open_stdin: Some(false),
        stdin_once: Some(false),
        image: Some(image.reference.clone()),
        working_dir: Some(WORKSPACE_TARGET.into()),
        entrypoint: Some(vec![
            "/bin/sh".into(),
            "-c".into(),
            entrypoint_setup,
            format!("koolade-keeper-{}", request.execution_id),
        ]),
        labels: Some(labels),
        host_config: Some(HostConfig {
            privileged: Some(false),
            readonly_rootfs: Some(true),
            network_mode: Some("none".into()),
            ipc_mode: Some("private".into()),
            // Docker's default PID and user namespaces are isolated. Omit
            // explicit mode strings because rootless Engine rejects `private`.
            userns_mode: None,
            cap_drop: Some(vec!["ALL".into()]),
            cap_add: Some(Vec::new()),
            security_opt: Some(vec!["no-new-privileges:true".into()]),
            memory: Some(
                i64::try_from(request.resource_budget.memory_bytes)
                    .map_err(|_| denied("Memory limit is out of range"))?,
            ),
            memory_swap: Some(
                i64::try_from(
                    request
                        .resource_budget
                        .memory_bytes
                        .checked_add(swap_bytes)
                        .ok_or_else(|| denied("Memory plus swap limit is out of range"))?,
                )
                .map_err(|_| denied("Memory plus swap limit is out of range"))?,
            ),
            cpu_period: Some(100_000),
            cpu_quota: Some(i64::from(request.resource_budget.cpu_millis) * 100),
            pids_limit: Some(i64::from(request.resource_budget.process_count)),
            init: Some(true),
            auto_remove: Some(false),
            mounts: Some(mounts),
            tmpfs: Some(tmpfs),
            storage_opt: Some(HashMap::from([(
                "size".into(),
                format!("{}", request.resource_budget.temporary_disk_bytes),
            )])),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn eligible_local_verification_swap(
    request: &ExecutionRequestV1,
    staged_rust_target: bool,
    local_swap: Option<(&crate::execution::contract::ResourceBudgetV1, u64)>,
) -> Result<u64, ExecutionError> {
    let Some((configured_budget, swap_bytes)) = local_swap else {
        return Ok(0);
    };
    let default_policy = crate::execution::policy::ExecutionPolicyV1::for_mode(
        crate::execution::contract::ExecutionModeV1::Verification,
        request.resource_budget.clone(),
        Default::default(),
    )
    .map_err(|_| denied("Verification resource policy is invalid"))?
    .without_scoped_workspace_write();
    let total = request
        .resource_budget
        .memory_bytes
        .checked_add(swap_bytes)
        .ok_or_else(|| denied("Memory plus swap limit is out of range"))?;
    if !staged_rust_target
        || request.mode != crate::execution::contract::ExecutionModeV1::Verification
        || &request.resource_budget != configured_budget
        || request.policy != default_policy
        || !(1..=4096 * 1024 * 1024).contains(&swap_bytes)
        || total > 12_288 * 1024 * 1024
    {
        return Ok(0);
    }
    Ok(swap_bytes)
}

fn eligible_local_lib_test_swap(
    request: &ExecutionRequestV1,
    staged_rust_target: bool,
    no_derived_approval: bool,
    local_swap: Option<(&crate::execution::contract::ResourceBudgetV1, u64)>,
) -> Result<u64, ExecutionError> {
    let Some((configured_budget, swap_bytes)) = local_swap else {
        return Ok(0);
    };
    let default_policy = crate::execution::policy::ExecutionPolicyV1::for_mode(
        crate::execution::contract::ExecutionModeV1::Implementation,
        request.resource_budget.clone(),
        Default::default(),
    )
    .map_err(|_| denied("Implementation resource policy is invalid"))?
    .without_scoped_workspace_write();
    if !staged_rust_target
        || !no_derived_approval
        || request.mode != crate::execution::contract::ExecutionModeV1::Implementation
        || request.argv != ["sh", "-s"]
        || &request.resource_budget != configured_budget
        || request.policy != default_policy
        || !lib_test_swap::is_exact_lib_test(request.stdin.as_deref())
        || request.target != crate::execution::contract::ExecutionTarget::local()
        || request.controller_target_id.is_some()
        || !request.environment_allowlist.is_empty()
        || !request.allowed_service_ports.is_empty()
        || request.working_directory_relative != "."
        || !request.broker_capability_ids.is_empty()
        || request.dependency_cache_refs.len() > 1
        || request.dependency_cache_refs.iter().any(|cache_ref| {
            cache_ref.ecosystem != crate::execution::contract::DependencyCacheEcosystemV1::Cargo
        })
        || !(1..=4096 * 1024 * 1024).contains(&swap_bytes)
        || request
            .resource_budget
            .memory_bytes
            .checked_add(swap_bytes)
            .is_none_or(|total| total > 12_288 * 1024 * 1024)
    {
        return Ok(0);
    }
    Ok(swap_bytes)
}

fn rust_implementation_mount_sizes(budget: u64) -> [u64; 5] {
    const PAGE: u64 = 65_536;
    let pages = budget / PAGE;
    let runtime_qa = pages * 60 / 100;
    let home = pages * 20 / 100;
    let workspace = pages * 16 / 100;
    let remaining = pages - runtime_qa - home - workspace;
    let each_other = remaining / 2;
    let extra = remaining % 2;
    [
        workspace * PAGE,
        each_other * PAGE,
        (each_other + extra) * PAGE,
        home * PAGE,
        runtime_qa * PAGE,
    ]
}

fn rust_verification_nextest_mount_sizes(budget: u64) -> [u64; 6] {
    const PAGE: u64 = 65_536;
    let pages = budget / PAGE;
    let target = pages * 52 / 100;
    let workspace = pages * 4 / 100;
    let home = pages * 15 / 100;
    let run = pages / 100;
    let temp = pages / 100;
    let scratch = pages * 27 / 100;
    [workspace, temp, run, home, target, scratch].map(|mount_pages| mount_pages * PAGE)
}
