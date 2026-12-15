use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::execution::{
    backend::{ExecutionBackend, ExecutionHandleV1, WorkspaceLeaseV1},
    contract::{ExecutionRequestV1, WorkspaceRef},
    docker::{
        backend::{DockerExecutionBackend, OwnedTaskWorkspaceResolver},
        engine::{DockerEndpoint, HostPlatform},
    },
};

#[path = "support/stdout.rs"]
mod stdout;
pub(super) use stdout::{wait_for_stdout, wait_for_stdout_with_task};
#[path = "support/requests.rs"]
mod requests;
pub(super) use requests::{request, verification_request_with_artifacts};

pub(super) const OPT_IN: &str = "KOOLADE_DOCKER_BACKEND_INTEGRATION";

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    home_root: PathBuf,
    _home: crate::test_support::KooladeHomeGuard,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "koolade-docker-backend-it-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        let git_init = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&root)
            .status()
            .expect("git must be available for the Docker backend fixture");
        assert!(
            git_init.success(),
            "initialize the Docker backend fixture repository"
        );
        // Operator-local approvals must live outside the fixture repository.
        // Keeping this state beneath `root` now correctly fails the production
        // guard that prevents local authorization from entering project Git.
        let home_root = std::env::temp_dir().join(format!(
            "koolade-docker-backend-home-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&home_root).unwrap();
        let home = crate::test_support::KooladeHomeGuard::set(&home_root);
        Self {
            root,
            home_root,
            _home: home,
        }
    }

    pub(super) fn task_clone(&self, workspace: &WorkspaceRef) -> PathBuf {
        let project = format!("{}-integration", workspace.project_id);
        let task = format!("task-{}", workspace.task_id);
        let path = self
            .home_root
            .join("projects")
            .join(project)
            .join("task-repositories")
            .join("integration")
            .join(task);
        fs::create_dir_all(path.join(".git")).unwrap();
        // Approved verification recipes are scoped to this directory. It must
        // exist in the authoritative host clone before Docker stages it in.
        fs::create_dir_all(path.join("evidence")).unwrap();
        path
    }

    pub(super) fn commit_task_clone(path: &std::path::Path) -> String {
        fs::write(
            path.join("runtime-fixture.txt"),
            "synthetic committed source\n",
        )
        .expect("write synthetic task source");
        let run_git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(path)
                .output()
                .expect("git must be available for the Docker backend fixture");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output
        };
        run_git(&["init", "--quiet", "--initial-branch=main"]);
        run_git(&["add", "--all"]);
        let commit = Command::new("git")
            .args([
                "-c",
                "user.name=Koolade Test Fixture",
                "-c",
                "user.email=koolade-test-fixture@users.noreply.github.com",
                "commit",
                "--quiet",
                "--message",
                "Create synthetic runtime fixture",
            ])
            .current_dir(path)
            .output()
            .expect("git must be available for the Docker backend fixture");
        assert!(
            commit.status.success(),
            "git commit failed: {}",
            String::from_utf8_lossy(&commit.stderr)
        );
        String::from_utf8(run_git(&["rev-parse", "HEAD"]).stdout)
            .expect("git SHA is UTF-8")
            .trim()
            .to_owned()
    }

    pub(super) fn projects_root(&self) -> PathBuf {
        self.home_root.join("projects")
    }

    pub(super) fn operational_state_root(&self) -> PathBuf {
        self.home_root.join("projects").join("integration-state")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(&self.home_root);
    }
}

pub(super) struct ContainerCleanup(String);

impl Drop for ContainerCleanup {
    fn drop(&mut self) {
        // This exact UUID-derived name is reserved by the test. The fallback also
        // cleans up if an assertion aborts before the backend release call.
        let _ = Command::new("docker")
            .args(["rm", "--force", &self.0])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

pub(super) fn workspace() -> WorkspaceRef {
    WorkspaceRef {
        project_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        task_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        source_sha: "a".repeat(40),
    }
}

pub(super) fn committed_workspace(fixture: &Fixture) -> (WorkspaceRef, PathBuf) {
    let mut workspace = workspace();
    let task_clone = fixture.task_clone(&workspace);
    workspace.source_sha = Fixture::commit_task_clone(&task_clone);
    (workspace, task_clone)
}

pub(super) fn backend(
    fixture: &Fixture,
    workspace: WorkspaceRef,
) -> (DockerExecutionBackend, PathBuf) {
    backend_with_owner(
        fixture,
        workspace,
        uuid::Uuid::new_v4().hyphenated().to_string(),
    )
}

pub(super) fn backend_with_owner(
    fixture: &Fixture,
    workspace: WorkspaceRef,
    owner_id: String,
) -> (DockerExecutionBackend, PathBuf) {
    backend_with_owner_and_recovery_scope(fixture, workspace, owner_id, None)
}

pub(super) fn backend_with_owner_and_recovery_scope(
    fixture: &Fixture,
    workspace: WorkspaceRef,
    owner_id: String,
    recovery_scope: Option<(WorkspaceRef, crate::execution::contract::ExecutionModeV1)>,
) -> (DockerExecutionBackend, PathBuf) {
    let clone = fixture.task_clone(&workspace);
    let projects = fixture.projects_root();
    let resolver = Arc::new(
        OwnedTaskWorkspaceResolver::new(&projects, workspace, &clone)
            .expect("synthetic task clone must be accepted"),
    );
    let endpoint = DockerEndpoint::from_process_environment(HostPlatform::Linux)
        .expect("opted-in test requires a supported local Docker Engine");
    let backend = DockerExecutionBackend::connect_with_authorization_and_recovery_scope(
        endpoint,
        resolver,
        owner_id,
        None,
        recovery_scope,
    )
    .expect("connect to local Docker Engine");
    (backend, clone)
}

pub(super) fn container_cleanup(request: &ExecutionRequestV1) -> ContainerCleanup {
    ContainerCleanup(format!("koolade-exec-{}", request.execution_id))
}

pub(super) async fn prepare_and_start(
    backend: &DockerExecutionBackend,
    request: &ExecutionRequestV1,
) -> (WorkspaceLeaseV1, ExecutionHandleV1) {
    let lease = backend
        .prepare_workspace(&request.workspace, &request.target)
        .await
        .expect("prepare task workspace");
    let handle = backend
        .start(&lease, request)
        .await
        .expect("start isolated container");
    (lease, handle)
}

pub(super) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) fn container_id(backend: &DockerExecutionBackend, handle: &ExecutionHandleV1) -> String {
    backend
        .executions
        .lock()
        .unwrap()
        .get(&handle.execution_id)
        .unwrap()
        .lock()
        .unwrap()
        .container_id
        .clone()
}

pub(super) fn native_docker_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => panic!("unsupported Docker integration-test architecture"),
    }
}
