use std::process::Command;
use std::time::Duration;

const REMOVAL_POLL_INTERVAL: Duration = Duration::from_millis(100);
const MAX_REMOVAL_POLLS: usize = 30;

impl super::SshdFixture {
    pub(in crate::harness::resource_bridge::tests::end_to_end::remote) fn cleanup_worker_containers_for_test(
        &self,
        expected_owner_id: &str,
    ) -> std::io::Result<()> {
        let owner_path = self.root.join("worker-state/executions/owner-instance-id");
        let recorded_owner = std::fs::read_to_string(owner_path)?;
        if recorded_owner.trim() != expected_owner_id {
            return Err(std::io::Error::other(
                "worker container cleanup owner does not match the fixture",
            ));
        }
        remove_owned_containers(expected_owner_id)
    }
}

impl Drop for super::SshdFixture {
    fn drop(&mut self) {
        if let Some(process_dir) = &self.worker_process_dir
            && let Some(state) = process_dir.parent()
            && let Ok(owner) = std::fs::read_to_string(state.join("executions/owner-instance-id"))
        {
            let _ = remove_owned_containers(owner.trim());
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) fn remove_owned_containers(owner_id: &str) -> std::io::Result<()> {
    let parsed = uuid::Uuid::parse_str(owner_id)
        .map_err(|_| std::io::Error::other("worker container owner ID is invalid"))?;
    if parsed.hyphenated().to_string() != owner_id {
        return Err(std::io::Error::other(
            "worker container owner ID is not canonical",
        ));
    }

    let filter = format!("label=com.koolade.owner={owner_id}");
    remove_owned_containers_with(
        &filter,
        list_owned_containers,
        remove_container,
        std::thread::sleep,
    )
}

fn remove_owned_containers_with(
    filter: &str,
    mut list: impl FnMut(&str) -> std::io::Result<Vec<String>>,
    mut remove: impl FnMut(&str) -> std::io::Result<std::process::Output>,
    mut sleep: impl FnMut(Duration),
) -> std::io::Result<()> {
    for id in list(filter)? {
        if !(12..=64).contains(&id.len()) || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(std::io::Error::other(
                "Docker returned an invalid container ID for the worker owner",
            ));
        }
        let output = remove(&id)?;
        if output.status.success() {
            continue;
        }

        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if is_removal_in_progress(&detail) {
            // Docker owns the in-flight removal. Poll only the owner-filtered
            // list; issuing another rm can fail after the container vanishes.
            wait_for_owner_absence(filter, &id, &mut list, &mut sleep)?;
        } else if is_missing_container(&detail, &id) {
            // The initial list and rm can race. Accept Docker's exact missing
            // container response only after the owner-filtered list confirms it.
            if !verify_owner_absence(filter, &id, &mut list)? {
                return Err(removal_error(&id, &detail));
            }
        } else {
            return Err(removal_error(&id, &detail));
        }
    }
    if !list(filter)?.is_empty() {
        return Err(std::io::Error::other(
            "worker-owned Docker containers remain after cleanup",
        ));
    }
    Ok(())
}

fn wait_for_owner_absence(
    filter: &str,
    id: &str,
    list: &mut impl FnMut(&str) -> std::io::Result<Vec<String>>,
    sleep: &mut impl FnMut(Duration),
) -> std::io::Result<()> {
    for _ in 0..MAX_REMOVAL_POLLS {
        if verify_owner_absence(filter, id, list)? {
            return Ok(());
        }
        sleep(REMOVAL_POLL_INTERVAL);
    }
    if verify_owner_absence(filter, id, list)? {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "Docker reported removal of worker-owned container {id} is already in progress; timed out after {MAX_REMOVAL_POLLS} polls ({} ms) waiting for it to disappear",
            MAX_REMOVAL_POLLS as u128 * REMOVAL_POLL_INTERVAL.as_millis()
        )))
    }
}

fn verify_owner_absence(
    filter: &str,
    id: &str,
    list: &mut impl FnMut(&str) -> std::io::Result<Vec<String>>,
) -> std::io::Result<bool> {
    Ok(!list(filter)?.iter().any(|owned_id| owned_id == id))
}

fn remove_container(id: &str) -> std::io::Result<std::process::Output> {
    Command::new("docker")
        .args(["container", "rm", "--force"])
        .arg(id)
        .output()
}

fn is_removal_in_progress(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("removal of container") && detail.contains("is already in progress")
}

fn is_missing_container(detail: &str, id: &str) -> bool {
    detail == format!("No such container: {id}")
        || detail == format!("Error response from daemon: No such container: {id}")
}

fn removal_error(id: &str, detail: &str) -> std::io::Error {
    std::io::Error::other(format!(
        "could not remove worker-owned Docker container {id}: {detail}"
    ))
}

fn list_owned_containers(filter: &str) -> std::io::Result<Vec<String>> {
    let output = Command::new("docker")
        .args(["container", "ls", "--all", "--quiet", "--filter"])
        .arg(filter)
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "could not list worker-owned Docker containers: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8(output.stdout)
        .map_err(std::io::Error::other)
        .map(|stdout| {
            stdout
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    const OWNER_FILTER: &str = "label=com.koolade.owner=fixture-owner";
    const CONTAINER_ID: &str = "abcdef012345";

    fn output(code: i32, stderr: &str) -> std::process::Output {
        std::process::Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn concurrent_removal_polls_until_owner_label_confirms_absence_without_retrying_rm() {
        let mut removals = 0;
        let mut lists = 0;
        let mut sleeps = 0;
        remove_owned_containers_with(
            OWNER_FILTER,
            |filter| {
                assert_eq!(filter, OWNER_FILTER);
                lists += 1;
                if lists <= 2 {
                    Ok(vec![CONTAINER_ID.to_owned()])
                } else {
                    Ok(Vec::new())
                }
            },
            |id| {
                assert_eq!(id, CONTAINER_ID);
                removals += 1;
                Ok(output(1, "Error response from daemon: removal of container abcdef012345 is already in progress"))
            },
            |delay| {
                assert_eq!(delay, REMOVAL_POLL_INTERVAL);
                sleeps += 1;
            },
        )
        .unwrap();

        assert_eq!(removals, 1);
        assert_eq!(lists, 4);
        assert_eq!(sleeps, 1);
    }

    #[test]
    fn persistent_concurrent_removal_is_bounded_and_reported() {
        let mut lists = 0;
        let mut delays = 0;
        let error = remove_owned_containers_with(
            OWNER_FILTER,
            |_| {
                lists += 1;
                Ok(vec![CONTAINER_ID.to_owned()])
            },
            |_| {
                Ok(output(
                    1,
                    "Error response from daemon: removal of container abcdef012345 is already in progress",
                ))
            },
            |delay| {
                assert_eq!(delay, REMOVAL_POLL_INTERVAL);
                delays += 1;
            },
        )
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            format!(
                "Docker reported removal of worker-owned container {CONTAINER_ID} is already in progress; timed out after {MAX_REMOVAL_POLLS} polls ({} ms) waiting for it to disappear",
                MAX_REMOVAL_POLLS as u128 * REMOVAL_POLL_INTERVAL.as_millis()
            )
        );
        assert_eq!(lists, 1 + MAX_REMOVAL_POLLS + 1);
        assert_eq!(delays, MAX_REMOVAL_POLLS);
    }

    #[test]
    fn unrelated_removal_error_is_not_retried() {
        let mut removals = 0;
        let error = remove_owned_containers_with(
            OWNER_FILTER,
            |_| Ok(vec![CONTAINER_ID.to_owned()]),
            |_| {
                removals += 1;
                Ok(output(1, "permission denied"))
            },
            |_| panic!("unrelated errors must not be retried"),
        )
        .unwrap_err();

        assert!(error.to_string().contains("permission denied"));
        assert_eq!(removals, 1);
    }

    #[test]
    fn initial_list_rm_race_requires_owner_filtered_absence() {
        let mut lists = 0;
        let mut removals = 0;
        remove_owned_containers_with(
            OWNER_FILTER,
            |_| {
                lists += 1;
                if lists == 1 {
                    Ok(vec![CONTAINER_ID.to_owned()])
                } else {
                    Ok(Vec::new())
                }
            },
            |id| {
                assert_eq!(id, CONTAINER_ID);
                removals += 1;
                Ok(output(
                    1,
                    "Error response from daemon: No such container: abcdef012345",
                ))
            },
            |_| panic!("missing container race must not wait"),
        )
        .unwrap();
        assert_eq!(lists, 3);
        assert_eq!(removals, 1);
    }
}
