use super::*;
use std::{
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const CHILD_TEST: &str =
    "persistence::manager_activity::tests::concurrent::manager_retry_contention_child";

/// Production boundary: independent app processes must serialize validation
/// and append through the OS file lock. Validator tests cannot cover that lock
/// boundary. Uses only child test processes and a temporary local state root;
/// no external services, low setup cost.
#[test]
fn concurrent_duplicate_manager_sequences_append_exactly_once() {
    use fs2::FileExt;

    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let home = std::fs::canonicalize(home).unwrap();
    let mut environment = crate::test_support::ProcessEnvironmentGuard::new();
    let registration = crate::persistence::register_test_home(&home);
    environment.set("KOOLADE_HOME", &home);
    environment.set("KOOLADE_TEST_HOME_TOKEN", registration.token());
    let slug = format!("manager-concurrent-{}", uuid::Uuid::new_v4());
    let checkpoint = crate::domain::ManagerEventCheckpointV1::from_messages(
        &["concurrent event".into()],
        None,
        None,
        None,
    )
    .unwrap();
    let run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let start = crate::domain::ManagerRunEventV1 {
        run_id: run_id.clone(),
        sequence: 1,
        outcome: crate::domain::ManagerRunOutcomeV1::Started,
        checkpoint: Some(checkpoint.clone()),
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256.clone(),
        retry_after_unix_ms: None,
    };
    append_run_event(
        &slug,
        ChatMessage::new(crate::domain::ChatRole::System, "Started", None),
        start,
    )
    .unwrap();

    let history_path = path(&slug);
    let lock_path = history_path.parent().unwrap().join("manager-activity.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .unwrap();
    FileExt::lock_exclusive(&lock).unwrap();

    let mut children = (0..2)
        .map(|index| {
            let ready = directory.path().join(format!("child-{index}-ready"));
            let result = directory.path().join(format!("child-{index}-result"));
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args(["--ignored", "--exact", CHILD_TEST, "--nocapture"])
                .env("KOOLADE_HOME", &home)
                .env("KOOLADE_TEST_HOME_TOKEN", registration.token())
                .env("KOOLADE_MANAGER_CHILD_SLUG", &slug)
                .env("KOOLADE_MANAGER_CHILD_RUN_ID", &run_id)
                .env(
                    "KOOLADE_MANAGER_CHILD_CURSOR",
                    checkpoint.cursor.to_string(),
                )
                .env("KOOLADE_MANAGER_CHILD_DIGEST", &checkpoint.sha256)
                .env("KOOLADE_MANAGER_CHILD_READY", &ready)
                .env("KOOLADE_MANAGER_CHILD_RESULT", &result)
                .env("KOOLADE_MANAGER_CHILD_INDEX", index.to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            ManagedChild::new(command.spawn().unwrap())
        })
        .collect::<Vec<_>>();

    let children_ready = (0..2).all(|index| {
        wait_for_file(
            &directory.path().join(format!("child-{index}-ready")),
            &mut children,
            Duration::from_secs(5),
        )
    });
    let ready = children_ready
        && (0..2).all(|index| {
            std::fs::read_to_string(directory.path().join(format!("child-{index}-ready")))
                .is_ok_and(|root| root == crate::persistence::state_root().display().to_string())
        });
    let children_blocked_on_lock = ready
        && children
            .iter_mut()
            .all(|child| child.try_wait().unwrap().is_none());
    FileExt::unlock(&lock).unwrap();
    let statuses = children
        .iter_mut()
        .map(|child| child.wait_bounded(Duration::from_secs(5)))
        .collect::<Vec<_>>();

    assert!(
        ready,
        "both children must reach the append boundary with the parent's state root"
    );
    assert!(
        children_blocked_on_lock,
        "children should remain blocked while the parent holds the OS lock"
    );
    assert!(
        statuses
            .iter()
            .all(|status| status.as_ref().is_ok_and(|status| status.success())),
        "child process failed or timed out: {statuses:?}"
    );
    let results = (0..2)
        .map(|index| {
            std::fs::read_to_string(directory.path().join(format!("child-{index}-result"))).unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        results
            .iter()
            .filter(|result| result.as_str() == "appended")
            .count(),
        1
    );
    let loser = results
        .iter()
        .find(|result| result.starts_with("rejected:"))
        .expect("one contender must be rejected");
    assert!(
        loser.contains("sequence") || loser.contains("advance"),
        "loser must be rejected because its sequence is no longer valid: {loser}"
    );
    assert_eq!(
        results
            .iter()
            .filter(|result| result.starts_with("rejected:"))
            .count(),
        1
    );

    let messages = load(&slug);
    let events = messages
        .iter()
        .filter_map(|message| message.manager_run_event.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(
        messages.len(),
        2,
        "exactly one contender message is durable"
    );
    assert_eq!(events.len(), 2, "the durable run has exactly two events");
    assert_eq!(
        events
            .iter()
            .map(|event| event.sequence)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    events[1].validate_after(Some(events[0])).unwrap();

    let gap = crate::domain::ManagerRunEventV1 {
        run_id,
        sequence: 4,
        outcome: crate::domain::ManagerRunOutcomeV1::Retried,
        checkpoint: None,
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256,
        retry_after_unix_ms: None,
    };
    assert!(
        append_run_event(
            &slug,
            ChatMessage::new(crate::domain::ChatRole::System, "Gap", None),
            gap,
        )
        .is_err()
    );
    assert_eq!(
        load(&slug).len(),
        2,
        "rejected gap must not change durable count"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn manager_retry_contention_child() {
    let ready = std::env::var_os("KOOLADE_MANAGER_CHILD_READY").unwrap();
    let result_path = std::env::var_os("KOOLADE_MANAGER_CHILD_RESULT").unwrap();
    let ready = std::path::PathBuf::from(ready);
    let temporary_ready = ready.with_extension(format!("ready-{}", std::process::id()));
    std::fs::write(
        &temporary_ready,
        crate::persistence::state_root().display().to_string(),
    )
    .unwrap();
    std::fs::rename(temporary_ready, ready).unwrap();
    let event = crate::domain::ManagerRunEventV1 {
        run_id: std::env::var("KOOLADE_MANAGER_CHILD_RUN_ID").unwrap(),
        sequence: 2,
        outcome: crate::domain::ManagerRunOutcomeV1::Retried,
        checkpoint: None,
        checkpoint_cursor: std::env::var("KOOLADE_MANAGER_CHILD_CURSOR")
            .unwrap()
            .parse()
            .unwrap(),
        checkpoint_sha256: std::env::var("KOOLADE_MANAGER_CHILD_DIGEST").unwrap(),
        retry_after_unix_ms: None,
    };
    let index = std::env::var("KOOLADE_MANAGER_CHILD_INDEX").unwrap();
    let message = ChatMessage::new(
        crate::domain::ChatRole::System,
        format!("Retry contender {index}"),
        None,
    );
    let result = append_run_event(
        &std::env::var("KOOLADE_MANAGER_CHILD_SLUG").unwrap(),
        message,
        event,
    );
    let result = match result {
        Ok(()) => "appended".to_owned(),
        Err(error) => format!("rejected: {error}"),
    };
    std::fs::write(result_path, result.as_bytes()).unwrap();
}

struct ManagedChild(Child);

impl ManagedChild {
    fn new(child: Child) -> Self {
        Self(child)
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.0.try_wait()
    }

    fn wait_bounded(&mut self, timeout: Duration) -> std::io::Result<std::process::ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                let _ = self.0.kill();
                return self.0.wait();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn wait_for_file(path: &std::path::Path, children: &mut [ManagedChild], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if path.exists() {
            return true;
        }
        if children
            .iter_mut()
            .any(|child| child.try_wait().ok().flatten().is_some())
        {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    path.exists()
}
