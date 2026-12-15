use super::{Runner, verification_command};
use crate::core::implementation::repository_cache::RepositoryCache;
use crate::core::implementation::{Implementation, TaskRepositoryKind};
use std::{path::Path, time::Duration};

mod cargo_cache;
mod result_failure;
use result_failure::{classify_execution_error, classify_result_failure};

#[cfg(test)]
pub(crate) use cargo_cache::CargoCacheSelection;

#[cfg(test)]
pub(crate) fn stage_selected_cargo_cache_for_test(
    session: &crate::execution::session::ExecutionSession,
    repo: &Path,
    state: &Implementation,
    cwd: &Path,
    workspace: &crate::execution::contract::WorkspaceRef,
    selection: CargoCacheSelection<'_>,
) -> anyhow::Result<()> {
    cargo_cache::stage_selected_with_selection(
        session,
        Some(repo),
        state,
        cwd,
        workspace,
        selection,
    )
}

impl Runner {
    pub(in crate::core::implementation) fn verify_with_dependency_cache(
        &self,
        repo: Option<&Path>,
        state: &Implementation,
        cwd: &Path,
        command: &str,
        workspace: &crate::execution::contract::WorkspaceRef,
        destination_sha: Option<String>,
    ) -> anyhow::Result<String> {
        self.verify_inner(
            cwd,
            command,
            workspace,
            destination_sha,
            Some((repo, state)),
        )
    }

    pub(in crate::core::implementation) fn check_storage(
        &self,
        _path: &Path,
    ) -> anyhow::Result<()> {
        #[cfg(unix)]
        {
            let existing = _path
                .ancestors()
                .find(|candidate| candidate.is_dir())
                .ok_or_else(|| {
                    anyhow::anyhow!("Cannot locate filesystem for {}", _path.display())
                })?;
            let output = self.command(existing, "df", &["-Pk", "."])?;
            let available = output
                .lines()
                .last()
                .and_then(|line| line.split_whitespace().nth(3))
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "Cannot determine available disk space for {}",
                        _path.display()
                    )
                })?;
            anyhow::ensure!(
                available >= 1024 * 1024,
                "Insufficient disk space at {}: {} MiB available; at least 1 GiB is required to start implementation or verification. Free rebuildable build caches, then Resume implementation. Existing work is preserved.",
                _path.display(),
                available / 1024
            );
        }
        Ok(())
    }

    pub(in crate::core::implementation) fn verify(
        &self,
        cwd: &Path,
        command: &str,
        workspace: &crate::execution::contract::WorkspaceRef,
        destination_sha: Option<String>,
    ) -> anyhow::Result<String> {
        self.verify_inner(cwd, command, workspace, destination_sha, None)
    }

    fn verify_inner(
        &self,
        cwd: &Path,
        command: &str,
        workspace: &crate::execution::contract::WorkspaceRef,
        destination_sha: Option<String>,
        cache_context: Option<(Option<&Path>, &Implementation)>,
    ) -> anyhow::Result<String> {
        verification_command::validate(command)?;
        self.check_storage(cwd)?;
        workspace.validate().map_err(|_| {
            anyhow::anyhow!("Verification workspace identity is invalid; refusing host execution")
        })?;
        match self.verify_once(
            cwd,
            command,
            workspace,
            destination_sha.clone(),
            cache_context,
        ) {
            Ok(output) => Ok(output),
            Err(error) if is_nuget_audit_failure(&error) => {
                self.update(
                    "Refreshing public NuGet vulnerability data, then retrying verification…",
                );
                let timeout = self.remaining()?.min(Duration::from_secs(90));
                crate::harness::refresh_nuget_audit_cache(timeout).map_err(|refresh_error| {
                    anyhow::anyhow!("{error}\nKool.ad/e could not refresh the public NuGet audit cache: {refresh_error:#}")
                })?;
                self.verify_once(cwd, command, workspace, destination_sha, cache_context).map_err(|retry_error| {
                    if is_nuget_audit_failure(&retry_error) {
                        anyhow::anyhow!("{retry_error}\nKool.ad/e refreshed the public NuGet audit cache and retried verification, but the feed error remains.")
                    } else {
                        retry_error
                    }
                })
            }
            Err(error) => Err(error),
        }
    }

    fn verify_once(
        &self,
        cwd: &Path,
        command: &str,
        workspace: &crate::execution::contract::WorkspaceRef,
        destination_sha: Option<String>,
        cache_context: Option<(Option<&Path>, &Implementation)>,
    ) -> anyhow::Result<String> {
        #[cfg(test)]
        if let Some(executor) = super::test_verification_executor() {
            return executor(cwd, command, workspace);
        }
        #[cfg(test)]
        if let Some(result) = super::scoped_test_verification_executor(cwd, command, workspace) {
            return result;
        }
        let profile = if cwd.join("Cargo.toml").is_file() {
            crate::execution::docker::images::RuntimeProfile::Rust
        } else if cwd.join("package.json").is_file() {
            crate::execution::docker::images::RuntimeProfile::Node
        } else if cwd.join("pyproject.toml").is_file() || cwd.join("requirements.txt").is_file() {
            crate::execution::docker::images::RuntimeProfile::Python
        } else if cwd.join("go.mod").is_file() {
            crate::execution::docker::images::RuntimeProfile::Go
        } else {
            crate::execution::docker::images::RuntimeProfile::General
        };
        let session =
            crate::execution::session::ExecutionSession::connect_local_with_destination_sha_and_authorization(
                workspace.clone(),
                cwd,
                crate::execution::contract::ExecutionModeV1::Verification,
                profile,
                crate::execution::contract::ResourceBudgetV1 {
                    cpu_millis: 4_000,
                    memory_bytes: 4 * 1024 * 1024 * 1024,
                    process_count: 256,
                    temporary_disk_bytes: 4 * 1024 * 1024 * 1024,
                    output_bytes: 8 * 1024 * 1024,
                },
                destination_sha,
                self.authorization_verifier.clone(),
            )
            .map_err(classify_execution_error)?;
        if cargo_cache::is_reuse_command(command)
            && let Some((repo, state)) = cache_context
        {
            self.remaining()?;
            cargo_cache::stage_selected(&session, repo, state, cwd, workspace)?;
        }
        let mut announced_capacity_wait = false;
        self.remaining()?;
        let output = loop {
            match session
                .run_tool_command(command, self.remaining()?.min(Duration::from_secs(1200)))
            {
                Ok(output) => break output,
                Err(error) if error.is_retryable_local_capacity_rejection() => {
                    if !announced_capacity_wait {
                        self.update(
                            "Waiting for local Docker CPU and memory capacity before verification…",
                        );
                        announced_capacity_wait = true;
                    }
                    std::thread::sleep(self.remaining()?.min(Duration::from_millis(250)));
                }
                Err(error) => {
                    return Err(classify_execution_error(error));
                }
            }
        };
        let mut text = output.stdout;
        if !output.stderr.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&output.stderr);
        }
        if let Some(error) = classify_result_failure(output.result.failure.as_ref()) {
            // A health disconnect reported in the completed result means the
            // verification command may already have run. Preserve its typed
            // uncertainty so the caller blocks without dispatching a repair.
            return Err(error);
        }
        if let Some(code) = output.result.unsuccessful_command_exit() {
            return Err(anyhow::Error::msg(super::VerificationCommandFailed {
                code,
                detail: format!("Docker verification command failed: {command}\n{text}"),
            }));
        }
        anyhow::ensure!(
            output.result.exit_code == Some(0)
                && output.result.failure.is_none()
                && !output.result.timed_out
                && !output.result.cancelled,
            "Docker verification command failed: {command}\n{text}"
        );
        Ok(text)
    }

    /// Resolve the selected destination branch at the point immediately before
    /// a verification execution is authorized. Never substitute the source SHA.
    pub(in crate::core::implementation) fn destination_sha_for(
        &self,
        state: &Implementation,
    ) -> anyhow::Result<Option<String>> {
        if state.task_repository_kind != TaskRepositoryKind::Clone {
            return Ok(None);
        }
        anyhow::ensure!(
            !state.base.is_empty(),
            "Selected destination branch is missing; execution provenance cannot be recorded"
        );
        let cache = RepositoryCache::from_saved_state(state, self)?;
        let destination = match cache.destination_head(&state.base, self)? {
            Some(destination) => destination,
            None if state.source_ref.as_deref() == Some(state.base.as_str()) => {
                let source_commit = state
                    .source_commit
                    .as_deref()
                    .filter(|sha| crate::execution::contract::is_valid_sha(sha))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "The selected destination branch is unavailable and its pinned source commit is invalid"
                        )
                    })?;
                let pinned = cache.pin_source(source_commit, self)?;
                let pinned_commit = cache.resolve_branch(&pinned, self)?;
                anyhow::ensure!(
                    pinned_commit == source_commit,
                    "Pinned same-branch destination provenance changed unexpectedly"
                );
                pinned_commit
            }
            None => {
                let repository_id = state.repository_id.as_deref().unwrap_or("unknown");
                return Err(super::super::initial_reconciliation::support::user_action(
                    format!(
                        "Selected destination branch '{}' in code repository '{}' is unavailable locally and on origin. Refresh the repository and select an existing destination branch.",
                        state.base, repository_id
                    ),
                ));
            }
        };
        anyhow::ensure!(
            crate::execution::contract::is_valid_sha(&destination),
            "Selected destination branch did not resolve to a valid commit"
        );
        Ok(Some(destination))
    }

    pub(in crate::core::implementation) fn workspace_ref_for(
        &self,
        state: &super::super::Implementation,
    ) -> anyhow::Result<crate::execution::contract::WorkspaceRef> {
        let project_id = state
            .workspace_uid
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Verification project identity is missing"))?;
        let task_id = state
            .task_uid
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Verification task identity is missing"))?;
        crate::execution::contract::validate_identifier(project_id)
            .map_err(|_| anyhow::anyhow!("Verification project identity is invalid"))?;
        crate::execution::contract::validate_identifier(task_id)
            .map_err(|_| anyhow::anyhow!("Verification task identity is invalid"))?;
        let source_sha = state
            .source_commit
            .as_deref()
            .filter(|sha| crate::execution::contract::is_valid_sha(sha))
            .or_else(|| {
                crate::execution::contract::is_valid_sha(&state.base_commit)
                    .then_some(state.base_commit.as_str())
            })
            .ok_or_else(|| anyhow::anyhow!("Saved verification source snapshot is missing"))?
            .to_owned();
        Ok(crate::execution::contract::WorkspaceRef {
            project_id: project_id.to_owned(),
            task_id: task_id.to_owned(),
            source_sha,
        })
    }

    #[cfg(test)]
    pub(in crate::core::implementation) fn verify_with_executor(
        &self,
        cwd: &Path,
        command: &str,
        execute: impl FnOnce(&str) -> anyhow::Result<String>,
    ) -> anyhow::Result<String> {
        verification_command::validate(command)?;
        self.check_storage(cwd)?;
        self.remaining()?;
        execute(command)
    }
}

fn is_nuget_audit_failure(error: &anyhow::Error) -> bool {
    error
        .to_string()
        .to_ascii_lowercase()
        .contains("error nu1900:")
}

#[cfg(test)]
mod tests {
    use super::is_nuget_audit_failure;

    #[test]
    fn refresh_retry_is_limited_to_fatal_nuget_audit_errors() {
        assert!(is_nuget_audit_failure(&anyhow::anyhow!(
            "dotnet build failed: error NU1900: audit feed unavailable"
        )));
        assert!(!is_nuget_audit_failure(&anyhow::anyhow!(
            "dotnet build failed: warning NU1900: audit feed unavailable"
        )));
        assert!(!is_nuget_audit_failure(&anyhow::anyhow!(
            "dotnet build failed: error CS0246: missing type"
        )));
    }
}
