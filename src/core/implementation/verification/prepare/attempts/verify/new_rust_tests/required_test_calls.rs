use super::*;

pub(super) fn rejection(
    repo: &Path,
    path: &str,
    name: &str,
    required: &[String],
) -> Option<String> {
    let evidence = evidence(repo, path, name, required);
    match evidence {
        Some(evidence) if evidence.missing_calls.is_empty() && evidence.has_assertion => None,
        Some(evidence) => Some(format!(
            "test `{name}` does not meet require-test-calls evidence: {}",
            details(&evidence)
        )),
        None => Some(format!(
            "cannot inspect the required call evidence in test `{name}`"
        )),
    }
}

pub(super) fn evidence(
    repo: &Path,
    path: &str,
    name: &str,
    required: &[String],
) -> Option<test_source::required_calls::Evidence> {
    if ensure_regular_no_symlink(repo, path).is_err() {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    use std::io::Read as _;
    let mut source = Vec::new();
    let read = options
        .open(repo.join(path))
        .and_then(|file| file.take(MAX_SOURCE_BYTES + 1).read_to_end(&mut source));
    if read.is_err() || source.len() as u64 > MAX_SOURCE_BYTES {
        return None;
    }
    let source = std::str::from_utf8(&source).ok()?;
    test_source::required_calls::inspect_source(source, name, required)
}

pub(super) fn ensure_regular_no_symlink(repo: &Path, relative: &str) -> anyhow::Result<()> {
    let mut current = repo.to_path_buf();
    for component in Path::new(relative).components() {
        let std::path::Component::Normal(component) = component else {
            anyhow::bail!("Rust source path contains an unsafe component");
        };
        current.push(component);
        let metadata = std::fs::symlink_metadata(&current)?;
        anyhow::ensure!(
            !metadata.file_type().is_symlink(),
            "Rust source path traverses a symlink"
        );
    }
    let metadata = std::fs::symlink_metadata(current)?;
    anyhow::ensure!(
        metadata.is_file(),
        "Cited Rust source is not a regular file"
    );
    Ok(())
}

pub(super) fn details(evidence: &test_source::required_calls::Evidence) -> String {
    let mut missing = Vec::new();
    if !evidence.missing_calls.is_empty() {
        missing.push(format!(
            "direct calls to {}",
            evidence.missing_calls.join(", ")
        ));
    }
    if !evidence.has_assertion {
        missing.push("an assertion macro".to_owned());
    }
    format!("missing {}", missing.join(" and "))
}
