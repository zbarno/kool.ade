use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CargoArtifactKeyV1 {
    pub project_id: String,
    pub task_id: String,
    pub mode: crate::execution::contract::ExecutionModeV1,
    pub image_digest: String,
    pub policy: crate::execution::policy::ExecutionPolicyV1,
    pub command: Vec<String>,
    pub working_directory_relative: String,
    pub environment_allowlist: std::collections::BTreeSet<String>,
    pub dependency_cache_refs: Vec<crate::execution::contract::DependencyCacheRefV1>,
    pub build_profile: String,
    pub source_sha256: String,
    pub cargo_inputs_sha256: String,
    #[serde(default)]
    pub staged_git_identity: Option<String>,
    #[serde(skip)]
    pub(super) nextest_dependency_source_sha256: Option<String>,
}

impl CargoArtifactKeyV1 {
    pub(super) fn for_request(
        request: &crate::execution::contract::ExecutionRequestV1,
        snapshot: &crate::execution::docker::sandbox::WorkspaceSnapshot,
    ) -> Option<Self> {
        use crate::execution::contract::ExecutionModeV1;
        if !matches!(
            request.mode,
            ExecutionModeV1::Implementation | ExecutionModeV1::Verification
        ) || request.target != crate::execution::contract::ExecutionTarget::local()
            || request.controller_target_id.is_some()
            || request.private_files_attached
            || !request.allowed_service_ports.is_empty()
            || !request.broker_capability_ids.is_empty()
            || request.policy.approved_recipe_command().is_some()
            || request.policy.workspace_write_scope().is_some()
            || request.argv != ["sh", "-s"]
            || !crate::execution::docker::sandbox::uses_bounded_rust_build(
                request.mode,
                &request.argv,
                request.stdin.as_deref(),
            )
        {
            return None;
        }
        if snapshot.cache_provenance_missing() {
            return None;
        }
        let entries = snapshot.record_entries();
        let (source_sha256, cargo_inputs_sha256) = workspace_fingerprints(&entries);
        let nextest_dependency_source_sha256 = nextest_dependency_source_sha256(request, &entries)
            .then(|| workspace_fingerprints(&without_generated_targets(&entries)).0);
        Some(Self {
            project_id: request.project_id.clone(),
            task_id: request.task_id.clone(),
            mode: request.mode,
            image_digest: request.image_digest.clone(),
            policy: request.policy.clone(),
            command: request.stdin.clone().into_iter().collect(),
            working_directory_relative: request.working_directory_relative.clone(),
            environment_allowlist: request.environment_allowlist.clone(),
            dependency_cache_refs: request.dependency_cache_refs.clone(),
            build_profile: format!(
                "dev-debug=0;test-debug=0;incremental={};schema=1",
                u8::from(crate::execution::docker::sandbox::incremental_profile(
                    request.mode,
                    request.resource_budget.memory_bytes
                ))
            ),
            source_sha256,
            cargo_inputs_sha256,
            staged_git_identity: snapshot.staged_git_identity().map(str::to_owned),
            nextest_dependency_source_sha256,
        })
    }

    pub(super) fn id(&self) -> anyhow::Result<String> {
        let mut stable = self.clone();
        if let Some(command) = stable.command.first_mut() {
            *command = normalize_test_filter(command);
        }
        Ok(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&stable)?)
        ))
    }

    pub(super) fn dependency_id(&self) -> anyhow::Result<String> {
        let mut dependency_key = self.clone();
        dependency_key.source_sha256.clear();
        dependency_key.id()
    }

    pub(super) fn exact_nextest_producer(&self) -> Option<Self> {
        use crate::execution::contract::ExecutionModeV1;
        const DOC_SUFFIX: &str = " test --locked --doc";
        if self.mode != ExecutionModeV1::Verification || self.command.len() != 1 {
            return None;
        }
        let command = &self.command[0];
        let toolchain = command.strip_prefix("cargo +")?.strip_suffix(DOC_SUFFIX)?;
        if !canonical_numeric_toolchain(toolchain) {
            return None;
        }
        let mut producer = self.clone();
        producer.command = vec![format!(
            "cargo +{toolchain} nextest run --locked --all-targets --no-fail-fast"
        )];
        Some(producer)
    }

    pub(super) fn focused_test_nextest_producer(&self) -> Option<Self> {
        let source = self.nextest_dependency_source_sha256.as_ref()?;
        if !is_exact_nextest(&self.command)
            || self.mode != crate::execution::contract::ExecutionModeV1::Verification
            || self.policy.approved_recipe_command().is_some()
            || self.policy.workspace_write_scope().is_some()
        {
            return None;
        }
        let mut producer = self.clone();
        producer.command = vec!["cargo test --locked --offline --lib focused_test".into()];
        producer.source_sha256 = source.clone();
        producer.nextest_dependency_source_sha256 = None;
        Some(producer)
    }
}

fn is_exact_nextest(command: &[String]) -> bool {
    command.len() == 1
        && command[0] == "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
}

fn nextest_dependency_source_sha256(
    request: &crate::execution::contract::ExecutionRequestV1,
    entries: &[crate::persistence::execution_records::ExecutionWorkspaceEntryV1],
) -> bool {
    use crate::execution::contract::ExecutionModeV1;
    if request.mode != ExecutionModeV1::Verification
        || request.working_directory_relative != "."
        || request.stdin.as_deref()
            != Some("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast")
        || has_nonempty_target_tree(entries)
        || entries.iter().any(|entry| {
            matches!(
                entry.relative_path.rsplit('/').next(),
                Some("rust-toolchain" | "rust-toolchain.toml")
            )
        })
    {
        return false;
    }
    let Ok(lock) = crate::execution::docker::images::ImageLock::bundled() else {
        return false;
    };
    lock.profiles.get("rust").is_some_and(|variants| {
        variants.iter().any(|variant| {
            variant.digest == request.image_digest
                && variant
                    .tool_versions
                    .get("rustc")
                    .is_some_and(|version| version == "1.98.1")
                && variant
                    .tool_versions
                    .get("cargo")
                    .is_some_and(|version| version == "1.98.1")
        })
    })
}

pub(super) fn without_generated_targets(
    entries: &[crate::persistence::execution_records::ExecutionWorkspaceEntryV1],
) -> Vec<crate::persistence::execution_records::ExecutionWorkspaceEntryV1> {
    if has_nonempty_target_tree(entries) {
        return entries.to_vec();
    }
    use crate::persistence::execution_records::ExecutionWorkspaceEntryKindV1 as Kind;
    let has_report = entries
        .iter()
        .any(|e| e.relative_path == "target/nextest/default/nextest.xml");
    entries
        .iter()
        .filter(|entry| {
            let generated_directory = matches!(
                entry.relative_path.as_str(),
                "target/debug" | "target/debug/examples"
            ) || (!has_report
                && matches!(
                    entry.relative_path.as_str(),
                    "target" | "target/nextest" | "target/nextest/default"
                ));
            !(entry.kind == Kind::Directory && generated_directory)
        })
        .cloned()
        .collect()
}

pub(super) fn has_nonempty_target_tree(
    entries: &[crate::persistence::execution_records::ExecutionWorkspaceEntryV1],
) -> bool {
    use crate::persistence::execution_records::ExecutionWorkspaceEntryKindV1 as Kind;
    let target_entries = entries.iter().filter(|entry| {
        entry.relative_path == "target" || entry.relative_path.starts_with("target/")
    });
    let target_entries = target_entries.collect::<Vec<_>>();
    if target_entries.is_empty() {
        return false;
    }
    let mut seen = std::collections::BTreeSet::new();
    for entry in target_entries {
        let expected_kind = match entry.relative_path.as_str() {
            "target"
            | "target/nextest"
            | "target/nextest/default"
            | "target/debug"
            | "target/debug/examples" => Kind::Directory,
            "target/nextest/default/nextest.xml" => Kind::File,
            _ => return true,
        };
        if entry.kind != expected_kind || !seen.insert(entry.relative_path.as_str()) {
            return true;
        }
    }
    entries
        .iter()
        .filter(|entry| {
            entry.relative_path == "target" || entry.relative_path.starts_with("target/")
        })
        .any(|entry| {
            entry
                .relative_path
                .rsplit_once('/')
                .is_some_and(|(parent, _)| !seen.contains(parent))
        })
}

pub(super) fn canonical_numeric_toolchain(toolchain: &str) -> bool {
    let mut parts = toolchain.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    let Some(patch) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && [major, minor, patch].into_iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'))
        })
}

fn normalize_test_filter(script: &str) -> String {
    let wrappers = [
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c '",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c '",
        "/bin/sh -c '",
    ];
    let (wrapper, command) = wrappers
        .iter()
        .find_map(|prefix| {
            script
                .strip_prefix(prefix)
                .and_then(|inner| inner.strip_suffix('\''))
                .map(|inner| (*prefix, inner))
        })
        .unwrap_or(("", script));
    let mut words = command.split_ascii_whitespace().collect::<Vec<_>>();
    let subcommand = if words.first() == Some(&"cargo")
        && words.get(1).is_some_and(|word| word.starts_with('+'))
    {
        2
    } else {
        1
    };
    let has_filter = (words.get(subcommand) == Some(&"test")
        || (words.get(subcommand) == Some(&"nextest")
            && words.get(subcommand + 1) == Some(&"run")))
        && words
            .windows(2)
            .any(|pair| pair[0] == "--lib" && pair[1] != "--");
    if has_filter
        && let Some(index) = words.iter().position(|word| *word == "--lib")
        && words
            .get(index + 1)
            .is_some_and(|filter| !filter.starts_with('-'))
    {
        words.remove(index + 1);
    }
    format!("{wrapper}{}", words.join(" "))
}

pub(super) fn workspace_fingerprints(
    entries: &[crate::persistence::execution_records::ExecutionWorkspaceEntryV1],
) -> (String, String) {
    let mut source = Sha256::new();
    let mut cargo = Sha256::new();
    for entry in entries {
        let path = &entry.relative_path;
        source.update((path.len() as u64).to_be_bytes());
        source.update(path.as_bytes());
        match entry.kind {
            crate::persistence::execution_records::ExecutionWorkspaceEntryKindV1::Directory => {
                source.update([0])
            }
            crate::persistence::execution_records::ExecutionWorkspaceEntryKindV1::File => {
                let sha256 = entry.sha256.as_deref().unwrap_or_default();
                source.update([1]);
                source.update(sha256.as_bytes());
                source.update(entry.size_bytes.to_be_bytes());
                source.update(entry.mode.to_be_bytes());
                let name = path.rsplit('/').next().unwrap_or(path);
                if name == "Cargo.toml"
                    || name == "Cargo.lock"
                    || name.starts_with("config")
                    || name == "rust-toolchain"
                    || name == "rust-toolchain.toml"
                {
                    cargo.update((path.len() as u64).to_be_bytes());
                    cargo.update(path.as_bytes());
                    cargo.update((sha256.len() as u64).to_be_bytes());
                    cargo.update(sha256.as_bytes());
                }
            }
        }
    }
    (
        format!("{:x}", source.finalize()),
        format!("{:x}", cargo.finalize()),
    )
}
