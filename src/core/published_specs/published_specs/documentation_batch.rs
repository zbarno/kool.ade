use super::*;
use crate::core::published_specs::PublishedDocument;
use sha2::{Digest, Sha256};

fn commit_document_set(root: &Path, count: usize) -> Vec<String> {
    let roots = [
        "docs/koolade/product",
        "docs/koolade/features",
        "docs/koolade/architecture",
    ];
    let mut expected = Vec::with_capacity(count);
    for index in 0..count {
        let relative_path = format!("{}/{index:03}.md", roots[index % roots.len()]);
        let path = root.join(&relative_path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("# Document {index}\n\nBody {index}.\n")).unwrap();
        expected.push(relative_path);
    }
    git(root, &["add", "docs/koolade"]);
    git(root, &["commit", "--quiet", "-m", "Seed documentation set"]);
    expected.sort();
    expected
}

#[test]
fn batch_matches_real_git_single_document_reads_and_uses_constant_processes() {
    // This production-boundary fixture covers exact commit trees, object
    // framing, and regular-file modes. It needs only local Git and is low cost.
    let (temporary, reader) = repository();
    let expected_paths = commit_document_set(temporary.path(), 12);
    let pin = reader.pin().unwrap();
    let mut batch_launches = 0;
    let batch = reader
        .read_documentation_counted(&pin, &mut batch_launches)
        .unwrap();
    assert_eq!(
        batch_launches, 4,
        "ref check + pin check + tree listing + batch"
    );

    let expected = expected_paths
        .iter()
        .map(|path| reader.read(&pin, path).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(batch, expected);
}

#[test]
fn inherited_literal_pathspec_keeps_documentation_listing_nonempty() {
    const CHILD_MARKER: &str = "KOOLADE_LITERAL_PATHSPEC_TEST_CHILD";
    if std::env::var_os(CHILD_MARKER).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .arg("inherited_literal_pathspec_keeps_documentation_listing_nonempty")
            .env(CHILD_MARKER, "1")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child test failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let (temporary, reader) = repository();
    let expected = commit_document_set(temporary.path(), 3);
    let pin = reader.pin().unwrap();
    let documents = reader.read_documentation(&pin).unwrap();
    assert_eq!(
        documents
            .iter()
            .map(|document| document.path.as_str())
            .collect::<Vec<_>>(),
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert!(
        documents
            .iter()
            .all(|document| !document.content.is_empty())
    );
}

#[test]
fn listing_preserves_literal_document_names_and_tree_order() {
    let (temporary, reader) = repository();
    let _ = commit_document_set(temporary.path(), 2);
    let wildcard = temporary.path().join("docs/koolade/product/[literal].md");
    fs::write(&wildcard, "# Literal path\n").unwrap();
    git(
        temporary.path(),
        &["add", "docs/koolade/product/[literal].md"],
    );
    git(
        temporary.path(),
        &["commit", "--quiet", "-m", "Add literal path"],
    );
    fs::write(
        temporary.path().join("docs/koolade/product/AGENTS.md"),
        "Excluded navigation hints.\n",
    )
    .unwrap();
    git(temporary.path(), &["add", "docs/koolade/product/AGENTS.md"]);
    git(
        temporary.path(),
        &["commit", "--quiet", "-m", "Add navigation instructions"],
    );
    let documents = reader.read_documentation(&reader.pin().unwrap()).unwrap();
    assert_eq!(
        documents
            .iter()
            .map(|document| document.path.as_str())
            .collect::<Vec<_>>(),
        [
            "docs/koolade/features/001.md",
            "docs/koolade/product/000.md",
            "docs/koolade/product/[literal].md",
        ]
    );
}

#[test]
fn batch_rejects_invalid_utf8_documents_and_excessive_tree_entries() {
    let (temporary, reader) = repository();
    let invalid = temporary.path().join(SPEC_PATH);
    fs::create_dir_all(invalid.parent().unwrap()).unwrap();
    fs::write(&invalid, [0xff, 0xfe]).unwrap();
    git(temporary.path(), &["add", SPEC_PATH]);
    git(
        temporary.path(),
        &["commit", "--quiet", "-m", "Add invalid UTF-8 document"],
    );
    assert!(reader.read_documentation(&reader.pin().unwrap()).is_err());

    let (temporary, reader) = repository();
    let _ = commit_document_set(temporary.path(), 257);
    assert!(reader.read_documentation(&reader.pin().unwrap()).is_err());
}

#[test]
fn batch_rejects_aggregate_document_bytes_over_eight_megabytes() {
    let (temporary, reader) = repository();
    let root = temporary.path();
    let body = vec![b'x'; 1024 * 1024];
    for index in 0..9 {
        let path = root.join(format!("docs/koolade/product/large-{index}.md"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, &body).unwrap();
    }
    git(root, &["add", "docs/koolade"]);
    git(
        root,
        &["commit", "--quiet", "-m", "Seed bounded large documents"],
    );
    assert!(reader.read_documentation(&reader.pin().unwrap()).is_err());
}

#[test]
#[ignore = "measures local Git process and elapsed-time improvement; run explicitly when benchmarking"]
fn benchmark_64_document_reads() {
    // One temporary repository, local Git only; no Docker, SSH, or network.
    // Counts use per-call safe counters and the legacy public read path.
    let (temporary, reader) = repository();
    let _ = commit_document_set(temporary.path(), 64);
    let pin = reader.pin().unwrap();

    let start = std::time::Instant::now();
    let mut old_processes = 0;
    reader
        .validate_pin_counted(&pin, &mut || old_processes += 1)
        .unwrap();
    let listing = Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(temporary.path())
        .args([
            "ls-tree",
            "-rz",
            "--name-only",
            &pin.commit_sha,
            "--",
            "docs/koolade",
        ])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_NAMESPACE")
        .env_remove("GIT_CONFIG")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .output()
        .unwrap();
    old_processes += 1;
    assert!(listing.status.success());
    let paths = listing
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| std::str::from_utf8(path).unwrap())
        .filter(|path| {
            [
                "docs/koolade/product/",
                "docs/koolade/features/",
                "docs/koolade/architecture/",
            ]
            .iter()
            .any(|root| path.starts_with(root))
                && path.ends_with(".md")
                && !path.ends_with("/AGENTS.md")
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut old = Vec::new();
    for path in &paths {
        old.push(reader.read(&pin, path).unwrap());
        old_processes += 5;
    }
    let old_elapsed = start.elapsed();

    let start = std::time::Instant::now();
    let mut batch_processes = 0;
    let batch = reader
        .read_documentation_counted(&pin, &mut batch_processes)
        .unwrap();
    let batch_elapsed = start.elapsed();
    let digest = |documents: &[PublishedDocument]| {
        documents
            .iter()
            .map(|document| format!("{}:{}", document.path, document.content_sha256))
            .collect::<Vec<_>>()
    };
    let old_digest = digest(&old);
    let batch_digest = digest(&batch);
    assert_eq!(old_digest, batch_digest);
    assert_eq!(old_processes, 3 + paths.len() * 5);
    assert_eq!(batch_processes, 4);
    eprintln!(
        "64 documents: legacy={old_processes} processes/{old_elapsed:?}, batch={batch_processes} processes/{batch_elapsed:?}; digest={:x}",
        Sha256::digest(batch_digest.join("\n").as_bytes())
    );
}
