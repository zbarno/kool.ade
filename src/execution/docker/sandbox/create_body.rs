use std::{collections::HashMap, path::Path};

use bollard::models::{ContainerCreateBody, HostConfig};

use super::super::{
    backend::PreparedDerivedImage,
    images::{ImageLock, SelectedImage},
};
use super::{
    EXECUTION_LABEL, LEASE_LABEL, OWNER_LABEL, POLICY_LABEL, PRIVATE_FILES_TARGET, SandboxIdentity,
    TASK_LABEL, ValidatedWorkspace, WORKSPACE_LABEL, WORKSPACE_TARGET, denied, now_unix_ms,
    private_files,
};
use crate::execution::{contract::ExecutionRequestV1, errors::ExecutionError};

mod staged_quality;
#[cfg(test)]
pub(crate) use staged_quality::create_body_with_private_files;
pub(crate) use staged_quality::{
    create_body_with_derived_approval, create_body_with_staged_quality_tools,
};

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
    stage_quality_tools: bool,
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
    let rust_implementation = request.mode
        == crate::execution::contract::ExecutionModeV1::Implementation
        && image.profile == super::super::images::RuntimeProfile::Rust;
    let staged_rust_target = rust_implementation
        && request.policy.approved_recipe_command().is_none()
        && request.policy.workspace_write_scope().is_none()
        && !request.private_files_attached
        && private_files_root.is_none()
        && uses_bounded_cargo_test_or_check(request);
    let temporary_bytes = request.resource_budget.temporary_disk_bytes / 5;
    let rust_mount_sizes = staged_rust_target
        .then(|| rust_implementation_mount_sizes(request.resource_budget.temporary_disk_bytes));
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
        tmpfs.insert(
            target.to_owned(),
            format!("rw,nosuid,nodev,noexec,size={size}"),
        );
    }
    let runtime_qa_bytes = rust_mount_sizes
        .as_ref()
        .map_or(temporary_bytes, |sizes| sizes[4]);
    tmpfs.insert(
        "/run/koolade-runtime-qa".into(),
        format!("rw,nosuid,nodev,exec,size={runtime_qa_bytes},uid=10001,gid=10001,mode=0700"),
    );
    let mut environment = super::environment::variables(request, image, staged_rust_target);
    if stage_quality_tools {
        environment.push(STAGED_QUALITY_PATH.into());
    }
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
            "mkdir -p /home/executor/.npm /home/executor/.cargo /home/executor/.cache/koolade/pip/wheels /home/executor/go && while :; do sleep 3600; done".into(),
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
                i64::try_from(request.resource_budget.memory_bytes)
                    .map_err(|_| denied("Memory limit is out of range"))?,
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

pub(crate) fn uses_bounded_cargo_test_or_check(request: &ExecutionRequestV1) -> bool {
    if !matches!(request.argv.as_slice(), [shell, flag] if shell == "sh" && flag == "-s") {
        return false;
    }
    uses_bounded_cargo_script(request.stdin.as_deref())
}

pub(crate) fn uses_bounded_cargo_script(script: Option<&str>) -> bool {
    let Some(script) = script else {
        return false;
    };
    for wrapper_prefix in [
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c '",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c '",
    ] {
        if let Some(command) = script
            .strip_prefix(wrapper_prefix)
            .and_then(|script| script.strip_suffix('\''))
        {
            return uses_bounded_cargo_command(command);
        }
    }
    uses_bounded_cargo_command(script)
}

fn uses_bounded_cargo_command(script: &str) -> bool {
    if script.is_empty()
        || script.lines().count() != 1
        || script.contains(['\n', '\r', '\0'])
        || script.contains([';', '|', '&', '>', '<', '$', '`', '\\', '"', '\'', '(', ')'])
    {
        return false;
    }
    let args = script.split_ascii_whitespace().collect::<Vec<_>>();
    if args.join(" ") != script {
        return false;
    }
    let mut index = 1;
    if args.first() != Some(&"cargo") {
        return false;
    }
    if args.get(index) == Some(&"+1.98.1") {
        index += 1;
    }
    let Some(&subcommand @ ("test" | "check")) = args.get(index) else {
        return false;
    };
    index += 1;
    if args.get(index) != Some(&"--locked") {
        return false;
    }
    index += 1;
    if args.get(index) == Some(&"--offline") {
        index += 1;
    }
    if subcommand == "check" && args[index..] == ["--tests"] {
        return true;
    }
    let mut saw_lib = false;
    let mut saw_filter = false;
    for arg in &args[index..] {
        if *arg == "--lib" && !saw_lib {
            saw_lib = true;
        } else if subcommand == "test" && saw_lib && !saw_filter && is_test_filter(arg) {
            saw_filter = true;
        } else {
            return false;
        }
    }
    true
}

fn is_test_filter(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':'))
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
