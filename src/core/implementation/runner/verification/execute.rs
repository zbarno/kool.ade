use super::{
    CheckpointedOutput, Runner, VerificationInput, cargo_cache,
    result_failure::{classify_execution_error, classify_result_failure},
};
use crate::core::implementation::verification::checkpoint;
mod cache_lookup;
mod connect;
mod reuse_identity;
mod storage;
use cache_lookup::{CheckpointLookupInput, checkpoint_lookup};
#[cfg(test)]
use connect::retryable_prelaunch;
use connect::{connect_verification_session, prelaunch_failure};
use reuse_identity::checkpoint_reuse_identity;
use std::{path::Path, time::Duration};

impl Runner {
    pub(super) fn verify_once(
        &self,
        input: VerificationInput<'_>,
    ) -> anyhow::Result<CheckpointedOutput> {
        let VerificationInput {
            cwd,
            command,
            workspace,
            destination_sha,
            cache_context,
            checkpoint: checkpoint_input,
        } = input;
        let receipt_dir = checkpoint_input.map(|context| context.receipt_dir);
        let task_context = checkpoint_input.map(|context| context.task_context);
        #[cfg(test)]
        if let Some(executor) = super::super::test_verification_executor() {
            return executor(cwd, command, workspace).map(|output| CheckpointedOutput {
                output,
                reused: false,
                execution_identity: None,
                input_revision: None,
            });
        }
        #[cfg(test)]
        if let Some(result) =
            super::super::scoped_test_verification_executor(cwd, command, workspace)
        {
            return result.map(|output| CheckpointedOutput {
                output,
                reused: false,
                execution_identity: None,
                input_revision: None,
            });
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
            connect_verification_session(self, workspace.clone(), cwd, profile, destination_sha)
                .map_err(prelaunch_failure)?;
        self.verify_in_session(
            session,
            VerificationRunInput {
                cwd,
                command,
                workspace,
                cache_context,
                receipt_dir,
                task_context,
                checkpoint_input,
                profile,
            },
        )
    }

    fn verify_in_session(
        &self,
        session: crate::execution::session::ExecutionSession,
        input: VerificationRunInput<'_>,
    ) -> anyhow::Result<CheckpointedOutput> {
        let VerificationRunInput {
            cwd,
            command,
            workspace,
            cache_context,
            receipt_dir,
            task_context,
            checkpoint_input,
            profile,
        } = input;
        let selected_cache = match cache_context {
            Some(crate::core::implementation::runner::CargoCacheContext::ApplicationGate {
                repository,
                state,
            }) if cargo_cache::is_reuse_command(command) => Some((repository, state, false)),
            Some(crate::core::implementation::runner::CargoCacheContext::ReportScratch {
                activity_root,
                state,
            }) if cargo_cache::is_report_reuse_command(command) => {
                Some((activity_root, state, true))
            }
            _ => None,
        };
        if let Some((repo, state, report_scratch)) = selected_cache {
            self.remaining().map_err(prelaunch_failure)?;
            cargo_cache::stage_selected(
                &session,
                repo,
                state,
                cwd,
                workspace,
                command,
                report_scratch,
            )
            .map_err(prelaunch_failure)?;
        }
        let session_identity = session.verification_checkpoint_identity(command).ok();
        let isolated_local_rust_gate = checkpoint_input.is_some_and(|input| !input.report_scratch)
            && checkpoint::cacheable_command(
                command,
                profile == crate::execution::docker::images::RuntimeProfile::Rust,
                false,
            );
        let reuse_identity = checkpoint_reuse_identity(&session, command, isolated_local_rust_gate);
        let input_revision = checkpoint_input
            .map(|input| checkpoint::workspace_revision(self, input.receipt_dir, cwd))
            .transpose()
            .map_err(prelaunch_failure)?;
        let checkpoint = if let Some(receipt_dir) = receipt_dir.filter(|_| {
            checkpoint::cacheable_command(
                command,
                profile == crate::execution::docker::images::RuntimeProfile::Rust,
                checkpoint_input.is_some_and(|input| input.report_scratch),
            )
        }) {
            session
                .verify_current_authorization()
                .map_err(prelaunch_failure)?;
            let identity = reuse_identity.clone();
            let cached = identity.as_deref().and_then(|identity| {
                checkpoint_lookup(CheckpointLookupInput {
                    receipt_dir,
                    cwd,
                    command,
                    reuse_identity: identity,
                    full_identity: session_identity.as_deref(),
                    runtime_config_source: self.runtime_config_source.as_deref(),
                    task_context: task_context.unwrap_or_default(),
                })
            });
            if let Some(receipt) = cached.as_ref().and_then(|lookup| lookup.receipt.as_ref()) {
                self.remaining().map_err(prelaunch_failure)?;
                session
                    .verify_current_authorization()
                    .map_err(prelaunch_failure)?;
                let current_reuse_identity =
                    checkpoint_reuse_identity(&session, command, isolated_local_rust_gate);
                let current_fingerprint = current_reuse_identity.as_ref().and_then(|current| {
                    checkpoint::fingerprint(
                        cwd,
                        command,
                        current,
                        self.runtime_config_source.as_deref(),
                        task_context.unwrap_or_default(),
                    )
                    .ok()
                });
                let legacy_matches = cached
                    .as_ref()
                    .and_then(|lookup| lookup.legacy_fingerprint.as_ref())
                    .is_none_or(|matched_fingerprint| {
                        let current_full_identity =
                            session.verification_checkpoint_identity(command).ok();
                        let current_full_fingerprint =
                            current_full_identity.as_ref().and_then(|current| {
                                checkpoint::fingerprint(
                                    cwd,
                                    command,
                                    current,
                                    self.runtime_config_source.as_deref(),
                                    task_context.unwrap_or_default(),
                                )
                                .ok()
                            });
                        current_full_identity.as_ref() == session_identity.as_ref()
                            && current_full_fingerprint.as_ref() == Some(matched_fingerprint)
                    });
                if current_reuse_identity.as_deref() == identity.as_deref()
                    && current_fingerprint.as_ref()
                        == cached.as_ref().map(|lookup| &lookup.fingerprint)
                    && legacy_matches
                {
                    return Ok(CheckpointedOutput {
                        output: receipt.output.clone(),
                        reused: true,
                        execution_identity: Some(receipt.execution_identity.clone()),
                        input_revision,
                    });
                }
            }
            identity.zip(cached).map(|(identity, lookup)| {
                (
                    receipt_dir,
                    lookup.fingerprint,
                    identity,
                    session_identity.clone(),
                )
            })
        } else {
            None
        };
        if checkpoint_input.is_some_and(|input| input.require_existing_checkpoint) {
            return Err(anyhow::Error::new(super::super::VerificationOutcomeUnknown));
        }
        let mut announced_capacity_wait = false;
        self.remaining().map_err(prelaunch_failure)?;
        let output = loop {
            let timeout = self
                .remaining()
                .map_err(prelaunch_failure)?
                .min(Duration::from_secs(1200));
            match session.run_tool_command(command, timeout) {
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
                Err(error) => return Err(classify_execution_error(error)),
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
            return Err(error);
        }
        if let Some(code) = output.result.unsuccessful_command_exit() {
            return Err(anyhow::Error::msg(
                super::super::VerificationCommandFailed {
                    code,
                    detail: format!("Docker verification command failed: {command}\n{text}"),
                },
            ));
        }
        anyhow::ensure!(
            output.result.exit_code == Some(0)
                && output.result.failure.is_none()
                && !output.result.timed_out
                && !output.result.cancelled,
            "Docker verification command failed: {command}\n{text}"
        );
        if let (Some(receipt_dir), Some(before_revision)) = (receipt_dir, input_revision.as_deref())
        {
            let after_revision = match checkpoint::workspace_revision(self, receipt_dir, cwd) {
                Ok(revision) => revision,
                Err(_) => {
                    return Err(anyhow::Error::new(super::super::VerificationOutcomeUnknown));
                }
            };
            anyhow::ensure!(
                after_revision == before_revision,
                super::super::VerificationReceiptStale
            );
        }
        if let Some((dir, fingerprint, identity, provenance_identity)) = checkpoint {
            self.remaining()?;
            session
                .verify_current_authorization()
                .map_err(classify_execution_error)?;
            let current_reuse_identity =
                checkpoint_reuse_identity(&session, command, isolated_local_rust_gate);
            if current_reuse_identity.as_ref() == Some(&identity) {
                let current_fingerprint = checkpoint::fingerprint(
                    cwd,
                    command,
                    &identity,
                    self.runtime_config_source.as_deref(),
                    task_context.unwrap_or_default(),
                )
                .ok();
                if current_fingerprint.as_ref() == Some(&fingerprint)
                    && let Some(provenance_identity) = provenance_identity
                {
                    checkpoint::save(
                        dir,
                        fingerprint,
                        provenance_identity,
                        crate::error::redact_secrets(&text),
                    )?;
                }
            }
        }
        Ok(CheckpointedOutput {
            output: text,
            reused: false,
            execution_identity: session_identity,
            input_revision,
        })
    }
}

struct VerificationRunInput<'a> {
    cwd: &'a Path,
    command: &'a str,
    workspace: &'a crate::execution::contract::WorkspaceRef,
    cache_context: Option<super::CargoCacheContext<'a>>,
    receipt_dir: Option<&'a Path>,
    task_context: Option<&'a str>,
    checkpoint_input: Option<super::super::CheckpointInput<'a>>,
    profile: crate::execution::docker::images::RuntimeProfile,
}

#[cfg(test)]
#[path = "execute_tests.rs"]
mod tests;
