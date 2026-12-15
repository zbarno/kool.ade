use super::{Runner, verification_command};
use crate::core::implementation::repository_cache::RepositoryCache;
use crate::core::implementation::{Implementation, TaskRepositoryKind};
use std::{path::Path, time::Duration};

mod cargo_cache;
mod execute;
mod result_failure;

pub(in crate::core::implementation) struct CheckpointedOutput {
    pub(in crate::core::implementation) output: String,
    pub(in crate::core::implementation) reused: bool,
    pub(in crate::core::implementation) execution_identity: Option<String>,
    pub(in crate::core::implementation) input_revision: Option<String>,
}

#[derive(Clone)]
pub(in crate::core::implementation) struct VerificationInput<'a> {
    pub(in crate::core::implementation) cwd: &'a Path,
    pub(in crate::core::implementation) command: &'a str,
    pub(in crate::core::implementation) workspace: &'a crate::execution::contract::WorkspaceRef,
    pub(in crate::core::implementation) destination_sha: Option<String>,
    pub(in crate::core::implementation) cache_context: Option<CargoCacheContext<'a>>,
    pub(in crate::core::implementation) checkpoint: Option<CheckpointInput<'a>>,
}

#[derive(Clone, Copy)]
pub(in crate::core::implementation) enum CargoCacheContext<'a> {
    ApplicationGate {
        repository: Option<&'a Path>,
        state: &'a Implementation,
    },
    ReportScratch {
        activity_root: Option<&'a Path>,
        state: &'a Implementation,
    },
}

#[derive(Clone, Copy)]
pub(in crate::core::implementation) struct CheckpointInput<'a> {
    pub(in crate::core::implementation) receipt_dir: &'a Path,
    pub(in crate::core::implementation) task_context: &'a str,
    pub(in crate::core::implementation) require_existing_checkpoint: bool,
    pub(in crate::core::implementation) report_scratch: bool,
}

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
        cargo_cache::CargoCacheStage {
            session,
            repo: Some(repo),
            state,
            cwd,
            workspace,
            command: "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast",
            report_scratch: false,
        },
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
        self.verify_inner(VerificationInput {
            cwd,
            command,
            workspace,
            destination_sha,
            cache_context: Some(CargoCacheContext::ApplicationGate {
                repository: repo,
                state,
            }),
            checkpoint: None,
        })
        .map(|result| result.output)
    }

    pub(in crate::core::implementation) fn verify(
        &self,
        cwd: &Path,
        command: &str,
        workspace: &crate::execution::contract::WorkspaceRef,
        destination_sha: Option<String>,
    ) -> anyhow::Result<String> {
        self.verify_inner(VerificationInput {
            cwd,
            command,
            workspace,
            destination_sha,
            cache_context: None,
            checkpoint: None,
        })
        .map(|result| result.output)
    }

    pub(in crate::core::implementation) fn verify_checkpointed(
        &self,
        input: VerificationInput<'_>,
    ) -> anyhow::Result<CheckpointedOutput> {
        self.verify_inner(input)
    }

    fn verify_inner(&self, input: VerificationInput<'_>) -> anyhow::Result<CheckpointedOutput> {
        let VerificationInput {
            cwd,
            command,
            workspace,
            ..
        } = &input;
        verification_command::validate(command)
            .map_err(|error| anyhow::Error::new(super::VerificationPrelaunchFailure::new(error)))?;
        self.check_storage(cwd)
            .map_err(|error| anyhow::Error::new(super::VerificationPrelaunchFailure::new(error)))?;
        workspace.validate().map_err(|_| {
            anyhow::Error::new(super::VerificationPrelaunchFailure::new(
                "Verification workspace identity is invalid; refusing host execution",
            ))
        })?;
        match self.verify_once(input.clone()) {
            Ok(output) => Ok(output),
            Err(error) if is_nuget_audit_failure(&error) => {
                self.update(
                    "Refreshing public NuGet vulnerability data, then retrying verification…",
                );
                let timeout = self.remaining()?.min(Duration::from_secs(90));
                crate::harness::refresh_nuget_audit_cache(timeout).map_err(|refresh_error| {
                    anyhow::anyhow!("{error}\nKool.ad/e could not refresh the public NuGet audit cache: {refresh_error:#}")
                })?;
                self.verify_once(input).map_err(|retry_error| {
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
