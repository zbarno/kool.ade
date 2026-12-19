use super::*;

const MAX_COMPETING_SOURCE_BYTES: usize = 32 * 1024 * 1024;

pub(super) fn safe_rust_path(path: &str) -> bool {
    path.starts_with("src/") && safe_changed_rust_path(path)
}

fn safe_changed_rust_path(path: &str) -> bool {
    if !path.ends_with(".rs") || path.contains('\\') {
        return false;
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return false;
    }
    Path::new(path)
        .components()
        .all(|component| matches!(component, std::path::Component::Normal(_)))
}

pub(super) fn changed_rust_paths(
    repo: &Path,
    runner: &Runner,
    head: &str,
) -> anyhow::Result<BTreeSet<String>> {
    let tracked = runner.git_output_bounded(
        repo,
        &["diff", "--name-only", "-z", head, "--"],
        MAX_DIFF_BYTES,
    )?;
    let untracked = runner.git_output_bounded(
        repo,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        MAX_DIFF_BYTES,
    )?;
    Ok(tracked
        .split('\0')
        .chain(untracked.split('\0'))
        .filter(|path| !path.is_empty() && safe_changed_rust_path(path))
        .map(str::to_owned)
        .collect())
}

pub(super) fn exists(
    repo: &Path,
    changed: &BTreeSet<String>,
    cited_path: &str,
    test: &str,
) -> anyhow::Result<bool> {
    let mut total_source_bytes = 0usize;
    for path in changed.iter().filter(|path| path.as_str() != cited_path) {
        let Some(source) = changed_source(repo, path)? else {
            continue;
        };
        total_source_bytes = total_source_bytes.saturating_add(source.len());
        anyhow::ensure!(
            total_source_bytes <= MAX_COMPETING_SOURCE_BYTES,
            "Changed Rust sources exceed the bounded competing-test scan limit"
        );
        if test_source::has_test_function_declaration(&source, test) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn changed_source(repo: &Path, path: &str) -> anyhow::Result<Option<String>> {
    match std::fs::symlink_metadata(repo.join(path)) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    required_test_calls::ensure_regular_no_symlink(repo, path)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    use std::io::Read as _;
    let mut source = Vec::new();
    options
        .open(repo.join(path))?
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut source)?;
    anyhow::ensure!(
        source.len() as u64 <= MAX_SOURCE_BYTES,
        "Changed Rust source exceeds the bounded test scan limit"
    );
    Ok(Some(String::from_utf8(source)?))
}
