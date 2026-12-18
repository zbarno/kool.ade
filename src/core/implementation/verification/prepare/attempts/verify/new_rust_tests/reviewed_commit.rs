use super::*;

const MAX_REVIEWED_SOURCE_BYTES: u64 = 32 * 1024 * 1024;

pub(super) fn contains_test(
    repo: &Path,
    runner: &Runner,
    head: &str,
    name: &str,
) -> anyhow::Result<bool> {
    anyhow::ensure!(rust_identifier(name), "Invalid Rust test function name");
    let commit = runner.git_output_bounded(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{head}^{{commit}}"),
        ],
        128,
    )?;
    let commit = commit.trim();
    anyhow::ensure!(
        !commit.is_empty() && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Reviewed head did not resolve to a commit object"
    );

    let (paths, matched) = runner.git_grep_nul_records(
        repo,
        &[
            "grep",
            "-l",
            "-z",
            "-F",
            "--no-textconv",
            "--full-name",
            "-e",
            name,
            commit,
            "--",
            "src",
        ],
        MAX_DIFF_BYTES,
    )?;
    if !matched {
        return Ok(false);
    }
    anyhow::ensure!(
        !paths.is_empty(),
        "Git grep matched without returning paths"
    );

    let mut total_source_bytes = 0u64;
    let object_prefix = format!("{commit}:");
    for path in paths {
        let Some(path) = path.strip_prefix(&object_prefix) else {
            anyhow::bail!("Git grep returned a path without the exact reviewed commit prefix");
        };
        if !path.ends_with(".rs") {
            continue;
        }
        if !safe_rust_path(path) {
            anyhow::bail!("Git grep returned an unsafe reviewed source path");
        }
        let object = format!("{commit}:{path}");
        let source =
            runner.git_output_bounded(repo, &["cat-file", "blob", &object], MAX_SOURCE_BYTES)?;
        total_source_bytes = total_source_bytes.saturating_add(source.len() as u64);
        anyhow::ensure!(
            total_source_bytes <= MAX_REVIEWED_SOURCE_BYTES,
            "Reviewed Rust source exceeds the bounded new-test scan limit"
        );
        if test_source::has_test_function_declaration(&source, name) {
            return Ok(true);
        }
    }
    Ok(false)
}
