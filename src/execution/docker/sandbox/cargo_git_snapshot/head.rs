use crate::execution::errors::ExecutionError;

use super::super::ValidatedWorkspace;

pub(super) struct ResolvedHead {
    pub(super) commit: String,
    pub(super) source: Vec<String>,
    pub(super) branch: Option<String>,
}

pub(super) fn resolve_head(workspace: &ValidatedWorkspace) -> Result<ResolvedHead, ExecutionError> {
    let head = read_git_file(workspace, &["HEAD"], 1024)?;
    let head =
        std::str::from_utf8(&head).map_err(|_| super::denied("Task clone Git HEAD is invalid"))?;
    let head = head.strip_suffix('\n').unwrap_or(head);
    if head.bytes().any(|byte| matches!(byte, b'\n' | b'\r')) {
        return Err(super::denied("Task clone Git HEAD is invalid"));
    }
    if valid_object_id(head) {
        return Ok(ResolvedHead {
            commit: head.to_ascii_lowercase(),
            source: vec!["HEAD".into()],
            branch: None,
        });
    }
    let reference = head
        .strip_prefix("ref: ")
        .ok_or_else(|| super::denied("Task clone Git HEAD is invalid"))?;
    let components = safe_ref_components(reference)?;
    match read_git_file(workspace, &components, 1024) {
        Ok(value) => Ok(ResolvedHead {
            commit: parse_object_id(&value)?,
            source: components
                .iter()
                .map(|component| (*component).into())
                .collect(),
            branch: reference.strip_prefix("refs/heads/").map(str::to_owned),
        }),
        Err(_) if !workspace.git_file_exists_pinned(&components)? => Ok(ResolvedHead {
            commit: read_packed_ref(workspace, reference)?,
            source: vec!["packed-refs".into()],
            branch: reference.strip_prefix("refs/heads/").map(str::to_owned),
        }),
        Err(_) => Err(super::denied("Task clone Git reference is unsafe")),
    }
}

fn read_packed_ref(
    workspace: &ValidatedWorkspace,
    reference: &str,
) -> Result<String, ExecutionError> {
    let bytes = read_git_file(workspace, &["packed-refs"], 8 * 1024 * 1024)?;
    for line in bytes.split(|byte| *byte == b'\n') {
        if line.first().is_none_or(|byte| matches!(byte, b'#' | b'^')) {
            continue;
        }
        let Some(separator) = line.iter().position(|byte| *byte == b' ') else {
            return Err(super::denied(
                "Task clone packed Git references are invalid",
            ));
        };
        let (object, name) = (&line[..separator], &line[separator + 1..]);
        if name == reference.as_bytes() {
            return parse_object_id(object);
        }
    }
    Err(super::denied(
        "Task clone Git HEAD reference is unavailable",
    ))
}

fn read_git_file(
    workspace: &ValidatedWorkspace,
    components: &[&str],
    limit: usize,
) -> Result<Vec<u8>, ExecutionError> {
    use std::io::Read;
    let file = workspace.open_git_file_pinned(components)?;
    let metadata = file
        .metadata()
        .map_err(|_| super::denied("Task clone Git metadata is unavailable"))?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(super::denied(
            "Task clone Git metadata is unsafe or too large",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| super::denied("Task clone Git metadata could not be read"))?;
    if bytes.len() > limit {
        return Err(super::denied(
            "Task clone Git metadata is unsafe or too large",
        ));
    }
    Ok(bytes)
}

fn safe_ref_components(reference: &str) -> Result<Vec<&str>, ExecutionError> {
    let components = reference.split('/').collect::<Vec<_>>();
    if components.len() < 3
        || components[0] != "refs"
        || components.iter().any(|part| {
            part.is_empty()
                || *part == "."
                || *part == ".."
                || part.starts_with('.')
                || part.ends_with('.')
                || part.ends_with(".lock")
                || part.contains("..")
                || part.contains("@{")
                || part.bytes().any(|byte| {
                    byte <= 0x20
                        || byte == 0x7f
                        || matches!(byte, b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
                })
        })
    {
        return Err(super::denied("Task clone Git HEAD reference is invalid"));
    }
    Ok(components)
}

fn parse_object_id(bytes: &[u8]) -> Result<String, ExecutionError> {
    let value = std::str::from_utf8(bytes)
        .map_err(|_| super::denied("Task clone Git object ID is invalid"))?;
    let value = value.strip_suffix('\n').unwrap_or(value);
    if !valid_object_id(value) {
        return Err(super::denied("Task clone Git object ID is invalid"));
    }
    Ok(value.to_ascii_lowercase())
}

fn valid_object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
