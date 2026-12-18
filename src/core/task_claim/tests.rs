use super::{ClaimError, ClaimExecutionAttemptStatus, ClaimLease, ClaimLeaseHandle, ClaimRequest};
use crate::execution::session::AuthorizationGenerationVerifier;
use std::{fs, path::PathBuf, process::Command};

mod local_fence {
    use super::*;
    use std::path::Path;

    fn temp_state_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "koolade-task-fence-{name}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).expect("create private state root");
        root
    }

    fn request(root: &Path, project: uuid::Uuid, task: &str) -> ClaimRequest {
        ClaimRequest::new_at(root.to_path_buf(), project, task.into())
    }

    #[test]
    fn same_task_is_exclusive_between_processes_and_released_on_drop() {
        const ROOT_ENV: &str = "KOOLADE_TEST_TASK_FENCE_ROOT";
        const PROJECT_ENV: &str = "KOOLADE_TEST_TASK_FENCE_PROJECT";
        const TASK_ENV: &str = "KOOLADE_TEST_TASK_FENCE_TASK";
        if let (Ok(root), Ok(project), Ok(task)) = (
            std::env::var(ROOT_ENV),
            std::env::var(PROJECT_ENV),
            std::env::var(TASK_ENV),
        ) {
            let request = request(
                &PathBuf::from(root),
                uuid::Uuid::parse_str(&project).expect("project id"),
                &task,
            );
            assert!(matches!(request.acquire(), Err(ClaimError::AlreadyClaimed)));
            return;
        }

        let root = temp_state_root("process");
        let project = uuid::Uuid::new_v4();
        let task = "task-shared-between-processes";
        let first = request(&root, project, task)
            .acquire()
            .expect("first fence");
        let output = Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "core::task_claim::tests::local_fence::same_task_is_exclusive_between_processes_and_released_on_drop",
            ])
            .env(ROOT_ENV, &root)
            .env(PROJECT_ENV, project.to_string())
            .env(TASK_ENV, task)
            .output()
            .expect("start contender process");
        assert!(
            output.status.success(),
            "child did not observe task contention: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        drop(first);
        let second = request(&root, project, task)
            .acquire()
            .expect("fence is released when its owner exits scope");
        drop(second);
        fs::remove_dir_all(root).expect("remove temporary state");
    }

    #[test]
    fn distinct_project_and_task_keys_do_not_contend() {
        let root = temp_state_root("keys");
        let project = uuid::Uuid::new_v4();
        let same_project = request(&root, project, "task-a")
            .acquire()
            .expect("first task fence");
        let other_task = request(&root, project, "task-b")
            .acquire()
            .expect("different task fence");
        let other_project = request(&root, uuid::Uuid::new_v4(), "task-a")
            .acquire()
            .expect("different project fence");
        drop((same_project, other_task, other_project));
        fs::remove_dir_all(root).expect("remove temporary state");
    }

    #[test]
    fn liveness_probe_checks_the_os_lock_without_inferencing_from_file_presence() {
        let root = temp_state_root("liveness-probe");
        let project = uuid::Uuid::new_v4();
        let task = "task-probe";
        assert!(
            !crate::core::task_claim::is_claimed_by_another_process(&root, project, task).unwrap()
        );
        let lease = request(&root, project, task).acquire().expect("claim task");
        assert!(
            crate::core::task_claim::is_claimed_by_another_process(&root, project, task).unwrap()
        );
        drop(lease);
        assert!(
            !crate::core::task_claim::is_claimed_by_another_process(&root, project, task).unwrap()
        );
        fs::remove_dir_all(root).expect("remove temporary state");
    }

    #[test]
    fn replacing_the_lock_record_revokes_publication_verification() {
        let root = temp_state_root("replace");
        let lease =
            ClaimLease::acquire(&root, uuid::Uuid::new_v4(), "task-replaced").expect("task fence");
        fs::write(&lease.lock_path, "replacement token").expect("replace token");
        assert!(lease.verify().is_err());
        drop(lease);
        fs::remove_dir_all(root).expect("remove temporary state");
    }

    fn remote_dispatch() -> crate::execution::backend::ExecutionHandleV1 {
        crate::execution::backend::ExecutionHandleV1 {
            execution_id: uuid::Uuid::new_v4().to_string(),
            task_id: uuid::Uuid::new_v4().to_string(),
            target: crate::execution::contract::ExecutionTarget::remote(
                uuid::Uuid::new_v4().to_string(),
            ),
            request_sequence: 1,
        }
    }

    fn remote_workspace(
        dispatch: &crate::execution::backend::ExecutionHandleV1,
        project: uuid::Uuid,
    ) -> crate::execution::contract::WorkspaceRef {
        crate::execution::contract::WorkspaceRef {
            project_id: project.to_string(),
            task_id: dispatch.task_id.clone(),
            source_sha: "a".repeat(40),
        }
    }

    fn worker_fingerprint() -> &'static str {
        "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    }

    fn execution_request(
        dispatch: &crate::execution::backend::ExecutionHandleV1,
        workspace: &crate::execution::contract::WorkspaceRef,
        generation: &str,
    ) -> crate::execution::contract::ExecutionRequestV1 {
        use crate::execution::contract::{ExecutionModeV1, ResourceBudgetV1};
        let budget = ResourceBudgetV1 {
            cpu_millis: 1000,
            memory_bytes: 512 * 1024 * 1024,
            process_count: 16,
            temporary_disk_bytes: 64 * 1024 * 1024,
            output_bytes: 4096,
        };
        crate::execution::contract::ExecutionRequestV1 {
            schema_version: 1,
            execution_id: dispatch.execution_id.clone(),
            authorization_generation: generation.into(),
            project_id: workspace.project_id.clone(),
            task_id: dispatch.task_id.clone(),
            target: dispatch.target.clone(),
            controller_target_id: None,
            private_files_attached: false,
            workspace: workspace.clone(),
            destination_sha: None,
            mode: ExecutionModeV1::Implementation,
            image_digest: format!("sha256:{}", "b".repeat(64)),
            argv: vec!["git".into()],
            working_directory_relative: ".".into(),
            stdin: None,
            environment_allowlist: Default::default(),
            resource_budget: budget.clone(),
            deadline_unix_ms: u64::MAX,
            allowed_service_ports: Default::default(),
            broker_capability_ids: Default::default(),
            dependency_cache_refs: Vec::new(),
            cancellation_generation: 1,
            request_sequence: dispatch.request_sequence,
            policy: crate::execution::policy::ExecutionPolicyV1::for_mode(
                ExecutionModeV1::Implementation,
                budget,
                Default::default(),
            )
            .unwrap(),
        }
    }

    /// A dropped process fence cannot authorize duplicate remote work on restart.
    /// Uses two claims in a temporary directory and no configured remote worker.
    #[test]
    fn unresolved_remote_dispatch_survives_claim_reopen() {
        let root = temp_state_root("unresolved-remote");
        let project = uuid::Uuid::new_v4();
        let dispatch = remote_dispatch();
        let task = dispatch.task_id.clone();
        let handle = ClaimLeaseHandle::new(request(&root, project, &task).acquire().unwrap());
        let attempt = uuid::Uuid::new_v4().to_string();
        let scope = crate::persistence::telemetry::record::WorkflowChild {
            project,
            definition: crate::core::executable_workflow::DefinitionKey {
                task_intent: uuid::Uuid::new_v4(),
                phase: crate::core::executable_workflow::SourceFile::Implementation,
                version: std::num::NonZeroU32::MIN,
            },
            execution: uuid::Uuid::new_v4(),
            group: "implement_children".into(),
            child: uuid::Uuid::new_v4(),
            planning_uid: Some(task.clone()),
            attempt: uuid::Uuid::new_v4(),
        };
        handle.bind_workflow_child(scope.clone()).unwrap();
        assert_eq!(handle.unresolved_workflow_execution(&scope).unwrap(), None);
        handle
            .begin_remote_attempt(&attempt, &dispatch.target.target_id, worker_fingerprint())
            .unwrap();
        let generation = handle.generation();
        let workspace = remote_workspace(&dispatch, project);
        handle
            .mark_remote_attempt_started(
                &dispatch,
                &execution_request(&dispatch, &workspace, &generation),
                &workspace,
                &generation,
            )
            .unwrap();
        handle.finish_remote_attempt().unwrap();
        handle
            .mark_remote_attempt_started(
                &dispatch,
                &execution_request(&dispatch, &workspace, &generation),
                &workspace,
                &generation,
            )
            .unwrap();
        let other_dispatch = remote_dispatch();
        assert!(
            handle
                .mark_remote_attempt_started(
                    &other_dispatch,
                    &execution_request(&other_dispatch, &workspace, &generation),
                    &workspace,
                    &generation,
                )
                .is_err()
        );
        let file = fs::read_dir(root.join("task-fences"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .unwrap();
        let marker: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(marker["attempt_id"], attempt);
        assert_eq!(marker["worker_host_key_fingerprint"], worker_fingerprint());
        assert_eq!(marker["handle"], serde_json::to_value(&dispatch).unwrap());
        assert_eq!(
            handle.unresolved_workflow_execution(&scope).unwrap(),
            Some(uuid::Uuid::parse_str(&dispatch.execution_id).unwrap()),
        );
        let mut wrong_scope = scope.clone();
        wrong_scope.attempt = uuid::Uuid::new_v4();
        assert!(handle.unresolved_workflow_execution(&wrong_scope).is_err());
        drop(handle);
        let error = request(&root, project, &task).acquire().unwrap_err();
        assert!(error.to_string().contains("unresolved outcome"));
        assert!(error.to_string().contains(&dispatch.execution_id));
        fs::remove_dir_all(root).expect("remove temporary state");
    }

    #[test]
    fn settled_remote_dispatch_releases_the_claim_on_reopen() {
        let root = temp_state_root("settled-remote");
        let project = uuid::Uuid::new_v4();
        let dispatch = remote_dispatch();
        let task = dispatch.task_id.clone();
        let handle = ClaimLeaseHandle::new(request(&root, project, &task).acquire().unwrap());
        let attempt = uuid::Uuid::new_v4().to_string();
        handle
            .begin_remote_attempt(&attempt, &dispatch.target.target_id, worker_fingerprint())
            .unwrap();
        let generation = handle.generation();
        let workspace = remote_workspace(&dispatch, project);
        handle
            .mark_remote_attempt_started(
                &dispatch,
                &execution_request(&dispatch, &workspace, &generation),
                &workspace,
                &generation,
            )
            .unwrap();
        handle.finish_remote_attempt().unwrap();
        drop(handle);
        drop(request(&root, project, &task).acquire().unwrap());
        fs::remove_dir_all(root).expect("remove temporary state");
    }

    #[test]
    fn crash_before_durable_dispatch_marker_releases_an_unstarted_claim() {
        let root = temp_state_root("before-dispatch-marker");
        let project = uuid::Uuid::new_v4();
        let dispatch = remote_dispatch();
        let request = request(&root, project, &dispatch.task_id);
        let handle = ClaimLeaseHandle::new(request.acquire().unwrap());
        handle
            .begin_remote_attempt(
                &uuid::Uuid::new_v4().to_string(),
                &dispatch.target.target_id,
                worker_fingerprint(),
            )
            .unwrap();
        drop(handle);
        drop(
            request
                .acquire()
                .expect("no dispatch marker means no worker start"),
        );
        fs::remove_dir_all(root).expect("remove temporary state");
    }

    #[test]
    fn execution_authorization_generation_is_bound_to_the_local_fence() {
        let root = temp_state_root("authorization");
        let project = uuid::Uuid::new_v4();
        let dispatch = remote_dispatch();
        let handle = ClaimLeaseHandle::new(
            request(&root, project, &dispatch.task_id)
                .acquire()
                .expect("task fence"),
        );
        let initial = handle.generation();
        let attempt_id = uuid::Uuid::new_v4().hyphenated().to_string();
        let generation = handle
            .begin_remote_attempt(
                &attempt_id,
                &dispatch.target.target_id,
                worker_fingerprint(),
            )
            .expect("start execution attempt");
        assert_ne!(generation, initial);
        AuthorizationGenerationVerifier::verify(&handle, &generation)
            .expect("verify active attempt");
        let workspace = remote_workspace(&dispatch, project);
        handle
            .mark_remote_attempt_started(
                &dispatch,
                &execution_request(&dispatch, &workspace, &generation),
                &workspace,
                &generation,
            )
            .expect("mark started");
        assert_eq!(
            handle.execution_attempt_for_test().unwrap().status,
            ClaimExecutionAttemptStatus::Running
        );
        let replacement_id = uuid::Uuid::new_v4().hyphenated().to_string();
        let rejected = handle
            .begin_remote_attempt(&replacement_id, "replacement-worker", worker_fingerprint())
            .expect_err("reject replacement while the original attempt is running");
        assert!(rejected.message.contains("must be reconciled"));
        let original = handle.execution_attempt_for_test().unwrap();
        assert_eq!(original.attempt_id, attempt_id);
        assert_eq!(original.status, ClaimExecutionAttemptStatus::Running);
        AuthorizationGenerationVerifier::verify(&handle, &generation)
            .expect("the rejected replacement must preserve the original fence");
        handle
            .confirm_remote_attempt_lost()
            .expect("revoke lost attempt");
        assert!(AuthorizationGenerationVerifier::verify(&handle, &generation).is_err());
        let replacement = handle
            .begin_remote_attempt(&replacement_id, "replacement-worker", worker_fingerprint())
            .expect("start a replacement after confirmed loss");
        assert_ne!(replacement, generation);
        assert_eq!(
            handle.execution_attempt_for_test().unwrap().attempt_id,
            replacement_id
        );
        drop(handle);
        fs::remove_dir_all(root).expect("remove temporary state");
    }
}
