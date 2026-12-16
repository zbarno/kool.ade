use super::Runner;
use crate::harness::ReviewExecutionIdentity;
use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) fn requirement_matrix(ticket: &str, task_uid: &str) -> Vec<String> {
    let mut in_acceptance_criteria = false;
    let mut criteria = Vec::new();
    let mut checked = Vec::new();
    for line in ticket.lines().map(str::trim) {
        if let Some(heading) = line.strip_prefix("## ") {
            in_acceptance_criteria = heading.trim().eq_ignore_ascii_case("acceptance criteria");
            continue;
        }
        let checkbox = line
            .strip_prefix("- [ ]")
            .or_else(|| line.strip_prefix("- [x]"))
            .or_else(|| line.strip_prefix("- [X]"));
        let bullet = checkbox.or_else(|| {
            in_acceptance_criteria
                .then(|| line.strip_prefix("- "))
                .flatten()
        });
        let Some(bullet) = bullet else { continue };
        let bullet = crate::core::context_build::clip(bullet.trim(), 1000);
        if bullet.is_empty() {
            continue;
        }
        if checkbox.is_some() && checked.len() < 64 {
            checked.push(bullet.clone());
        }
        if in_acceptance_criteria && criteria.len() < 64 {
            criteria.push(bullet);
        }
    }
    if !criteria.is_empty() {
        criteria
    } else if !checked.is_empty() {
        checked
    } else {
        vec![format!("approved-task-scope:{task_uid}")]
    }
}

pub(super) fn ensure_identity(
    identity: &ReviewExecutionIdentity,
    label: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        is_uuid(&identity.execution_id) && is_uuid(&identity.session_id),
        "{label} controller identity is invalid"
    );
    Ok(())
}
pub(super) fn is_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.hyphenated().to_string() == value)
}
pub(super) fn git_head(runner: &Runner, repo: &Path) -> anyhow::Result<String> {
    runner.git(repo, &["rev-parse", "HEAD"])
}
pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
