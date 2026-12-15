use std::{path::Path, process::Command, thread, time::Duration};

pub(super) fn durable_docker_usage(
    task_id: &str,
    execution_id: &str,
) -> crate::persistence::execution_records::DockerResourceUsageV1 {
    for _ in 0..20 {
        let record = crate::persistence::execution_records::load(task_id, execution_id)
            .expect("load durable Docker execution record")
            .expect("Docker execution record should exist");
        if record.docker_usage.sample_count > 0 {
            return record.docker_usage;
        }
        thread::sleep(Duration::from_millis(100));
    }
    crate::persistence::execution_records::load(task_id, execution_id)
        .expect("reload durable Docker execution record")
        .expect("Docker execution record should exist")
        .docker_usage
}

pub(super) fn git(cwd: &Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .args(args)
            .current_dir(cwd)
            .status()
            .unwrap()
            .success(),
        "git {args:?} failed"
    );
}

pub(super) fn git_output(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}
