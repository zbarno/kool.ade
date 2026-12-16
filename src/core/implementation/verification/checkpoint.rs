use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};
mod path_bytes;
mod receipt;
mod storage;
mod workspace;
use path_bytes::os_str_bytes;
pub(in crate::core::implementation) use receipt::save;
pub(in crate::core::implementation) use workspace::revision as workspace_revision;

pub(in crate::core::implementation) struct CheckpointReceipt {
    pub output: String,
    pub execution_identity: String,
}

pub(in crate::core::implementation) fn load_v4(
    dir: &Path,
    fingerprint: &str,
    expected_execution_identity: &str,
) -> Option<CheckpointReceipt> {
    receipt::load_v4(dir, fingerprint, expected_execution_identity).map(|receipt| {
        CheckpointReceipt {
            output: receipt.output,
            execution_identity: receipt.execution_identity,
        }
    })
}

pub(in crate::core::implementation) fn load_v2(
    dir: &Path,
    full_fingerprint: &str,
    full_execution_identity: &str,
) -> Option<CheckpointReceipt> {
    let identity: serde_json::Value = serde_json::from_str(full_execution_identity).ok()?;
    if !identity
        .as_object()
        .is_some_and(|object| object.contains_key("destination_sha"))
    {
        return None;
    }
    receipt::load_v2(dir, full_fingerprint).map(|output| CheckpointReceipt {
        output,
        execution_identity: full_execution_identity.to_owned(),
    })
}

const MAX_FINGERPRINT_BYTES: u64 = 256 * 1024 * 1024;
const MAX_FINGERPRINT_ENTRIES: usize = 100_000;

struct FingerprintBudget {
    remaining_bytes: u64,
    remaining_entries: usize,
}

pub(in crate::core::implementation) fn cacheable_command(
    command: &str,
    rust_profile: bool,
    report_scratch: bool,
) -> bool {
    if !rust_profile {
        return false;
    }
    if report_scratch {
        return crate::execution::docker::sandbox::is_report_offline_rust_command(command);
    }
    matches!(
        command,
        "cargo +1.98.1 fmt --all --check"
            | "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
            | "cargo +1.98.1 test --locked --doc"
            | "cargo +1.98.1 clippy --locked --all-targets -- -D warnings"
            | "cargo +1.98.1 nextest run --locked --offline --all-targets --no-fail-fast"
            | "cargo +1.98.1 test --locked --offline --doc"
            | "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings"
            | "cargo +1.98.1 clippy --locked --all-targets --offline -- -D warnings"
            | "cargo +1.98.1 check --locked --offline --tests"
    )
}

pub(in crate::core::implementation) fn task_context(
    state: &crate::core::implementation::Implementation,
) -> anyhow::Result<String> {
    let context = serialized_task_context(state)?;
    namespaced_task_context("application-gate", &context)
}

pub(in crate::core::implementation) fn report_task_context(
    state: &crate::core::implementation::Implementation,
) -> anyhow::Result<String> {
    let context = serialized_task_context(state)?;
    namespaced_task_context("report-scratch", &context)
}

fn namespaced_task_context(scope: &str, context: &str) -> anyhow::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "verification_scope": scope,
        "task_context": serde_json::from_str::<serde_json::Value>(context)?,
    }))
    .map_err(Into::into)
}

fn serialized_task_context(
    state: &crate::core::implementation::Implementation,
) -> anyhow::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "repository_id": &state.repository_id,
        "repository_identity": &state.repository_identity,
        "project_id": &state.project_id,
        "workspace_uid": &state.workspace_uid,
        "task_uid": &state.task_uid,
        "source_ref": &state.source_ref,
        "source_commit": &state.source_commit,
        "branch": &state.branch,
        "base": &state.base,
        "base_commit": &state.base_commit,
        "ticket_text": &state.ticket_text,
        "approved_specification": &state.approved_specification,
        "approved_product_context": &state.approved_product_context,
        "completed_dependency_context": &state.completed_dependency_context,
        "task_repository_kind": state.task_repository_kind,
    }))
    .map_err(Into::into)
}

pub(in crate::core::implementation) fn fingerprint(
    cwd: &Path,
    command: &str,
    session_identity: &str,
    runtime_config_source: Option<&Path>,
    task_context: &str,
) -> anyhow::Result<String> {
    let mut hash = Sha256::new();
    field(&mut hash, b"koolade-verification-checkpoint-v3");
    field(&mut hash, command.as_bytes());
    field(&mut hash, session_identity.as_bytes());
    field(&mut hash, task_context.as_bytes());
    field(&mut hash, b"candidate-tree-root");
    let mut budget = FingerprintBudget {
        remaining_bytes: MAX_FINGERPRINT_BYTES,
        remaining_entries: MAX_FINGERPRINT_ENTRIES,
    };
    hash_tree(cwd, cwd, &mut hash, &mut budget)?;
    field(&mut hash, b"approved-runtime-config-root");
    if let Some(source) = runtime_config_source {
        field(&mut hash, &os_str_bytes(source.as_os_str()));
    }
    let mut files = if runtime_config_source.is_some() || cwd.join(".git").exists() {
        crate::harness::runtime_config::files_with_source(cwd, runtime_config_source)?
    } else {
        Vec::new()
    };
    files.sort_by(|left, right| left.0.cmp(&right.0));
    for (relative, path) in files {
        field(&mut hash, b"runtime-config-file");
        field(&mut hash, relative.as_bytes());
        field(&mut hash, &os_str_bytes(path.as_os_str()));
        hash_file(&mut hash, &path, &mut budget)?;
    }
    Ok(lower_hex(&hash.finalize()))
}

fn hash_tree(
    root: &Path,
    path: &Path,
    hash: &mut Sha256,
    budget: &mut FingerprintBudget,
) -> anyhow::Result<()> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path)? {
        anyhow::ensure!(
            entries.len() < budget.remaining_entries,
            "Verification workspace exceeds the fingerprint entry limit"
        );
        entries.push(entry?);
    }
    budget.remaining_entries -= entries.len();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let child = entry.path();
        let relative = child.strip_prefix(root)?;
        field(hash, &os_str_bytes(relative.as_os_str()));
        let metadata = fs::symlink_metadata(&child)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            field(hash, &metadata.permissions().mode().to_be_bytes());
        }
        #[cfg(not(unix))]
        field(hash, &[u8::from(metadata.permissions().readonly())]);
        if metadata.file_type().is_symlink() {
            field(hash, b"symlink");
            field(hash, &os_str_bytes(fs::read_link(&child)?.as_os_str()));
        } else if metadata.is_dir() {
            field(hash, b"directory");
            hash_tree(root, &child, hash, budget)?;
        } else if metadata.is_file() {
            field(hash, b"file");
            hash_file(hash, &child, budget)?;
        } else {
            anyhow::bail!("Unsupported special file in verification workspace");
        }
    }
    Ok(())
}

fn hash_file(hash: &mut Sha256, path: &Path, budget: &mut FingerprintBudget) -> anyhow::Result<()> {
    let metadata = fs::metadata(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        field(hash, &metadata.permissions().mode().to_be_bytes());
    }
    #[cfg(not(unix))]
    field(hash, &[u8::from(metadata.permissions().readonly())]);
    let length = metadata.len();
    anyhow::ensure!(
        length <= budget.remaining_bytes,
        "Verification input exceeds the fingerprint byte limit"
    );
    budget.remaining_bytes -= length;
    field(hash, &length.to_be_bytes());
    let mut file = File::open(path)?;
    let mut remaining = length;
    let mut buffer = [0; 64 * 1024];
    while remaining > 0 {
        let read_limit = buffer.len().min(remaining as usize);
        let read = file.read(&mut buffer[..read_limit])?;
        anyhow::ensure!(read > 0, "Verification input changed while fingerprinting");
        hash.update(&buffer[..read]);
        remaining -= read as u64;
    }
    let mut extra = [0; 1];
    anyhow::ensure!(
        file.read(&mut extra)? == 0,
        "Verification input changed while fingerprinting"
    );
    Ok(())
}

fn field(hash: &mut Sha256, value: &[u8]) {
    hash.update((value.len() as u64).to_be_bytes());
    hash.update(value);
}

fn lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

#[cfg(test)]
mod tests;
