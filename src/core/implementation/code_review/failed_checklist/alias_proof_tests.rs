use super::*;
use sha2::{Digest as _, Sha256};
use std::{path::Path, process::Command};

const MARKER: &str = "direction_item=00000000-0000-4000-8000-000000000021/1";

#[test]
fn duplicate_module_qualified_test_leaves_are_rejected() {
    let mut leaves = std::collections::BTreeSet::new();
    assert_eq!(
        insert_cited_leaf(&mut leaves, "crate::tests::shared_case").unwrap(),
        "shared_case"
    );
    assert!(insert_cited_leaf(&mut leaves, "other::tests::shared_case").is_err());
}

#[test]
fn alias_proof_reads_the_exact_reviewed_blob_and_rejects_missing_or_tampered_citations() {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "--quiet"]);
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Synthetic Author",
            "-c",
            "user.email=author@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "synthetic base",
        ],
    );
    let base = git(repo.path(), &["rev-parse", "HEAD"]);
    std::fs::create_dir_all(repo.path().join("src")).unwrap();
    let path = repo.path().join("src/reviewed.rs");
    let alias_source = r#"#[cfg(test)]
mod tests {
    #[test]
    fn target() { assert_eq!(2, 2); }
    #[test]
    fn alias_case() { target(); }
}
"#;
    std::fs::write(&path, alias_source).unwrap();
    git(repo.path(), &["add", "--all"]);
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Synthetic Author",
            "-c",
            "user.email=author@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "synthetic reviewed candidate",
        ],
    );
    let head = git(repo.path(), &["rev-parse", "HEAD"]);
    let command_hash = format!("{:x}", Sha256::digest(b"cargo test --lib"));
    let report = build_report("src/reviewed.rs", &command_hash, "tests::alias_case");
    let expected = [(MARKER.to_owned(), "synthetic-item".to_owned())]
        .into_iter()
        .collect();
    let mut receipt = crate::core::implementation::code_review::test_receipt();
    receipt.verdict.coverage = vec![crate::harness::prompt_catalog::CoverageV1 {
        checklist_observation: None,
        requirement: MARKER.into(),
        status: crate::harness::prompt_catalog::CoverageStatus::Fail,
        evidence: Vec::new(),
    }];
    let runner = crate::core::implementation::Runner {
        gh: String::new(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };

    let proofs = inspect_failed_aliases(AliasProofInput {
        repo: repo.path(),
        base: &base,
        head: &head,
        receipt: &receipt,
        expected: &expected,
        required_test_by_item: &std::collections::BTreeMap::new(),
        report: &report,
        runner: &runner,
    })
    .unwrap();
    assert_eq!(proofs.len(), 1);
    assert_eq!(proofs[0].changed_path, "src/reviewed.rs");
    assert_eq!(proofs[0].test_name, "alias_case");
    assert_eq!(
        proofs[0].source_blob_sha256,
        digest(alias_source.as_bytes())
    );

    assert!(
        inspect_failed_aliases(AliasProofInput {
            repo: repo.path(),
            base: &head,
            head: &head,
            receipt: &receipt,
            expected: &expected,
            required_test_by_item: &std::collections::BTreeMap::new(),
            report: &report,
            runner: &runner,
        })
        .is_err()
    );
    let required = [(1_u8, "different_required_test".to_owned())]
        .into_iter()
        .collect();
    assert!(
        inspect_failed_aliases(AliasProofInput {
            repo: repo.path(),
            base: &base,
            head: &head,
            receipt: &receipt,
            expected: &expected,
            required_test_by_item: &required,
            report: &report,
            runner: &runner,
        })
        .is_err()
    );

    let substantive = build_report("src/reviewed.rs", &command_hash, "alias_case");
    std::fs::write(
        &path,
        "#[cfg(test)] mod tests { #[test] fn alias_case() { assert_eq!(2, 2); } }",
    )
    .unwrap();
    assert!(
        inspect_failed_aliases(AliasProofInput {
            repo: repo.path(),
            base: &base,
            head: &head,
            receipt: &receipt,
            expected: &expected,
            required_test_by_item: &std::collections::BTreeMap::new(),
            report: &substantive,
            runner: &runner,
        })
        .is_ok()
    );

    let tampered_citation = build_report("src/other.rs", &command_hash, "alias_case");
    assert!(
        inspect_failed_aliases(AliasProofInput {
            repo: repo.path(),
            base: &base,
            head: &head,
            receipt: &receipt,
            expected: &expected,
            required_test_by_item: &std::collections::BTreeMap::new(),
            report: &tampered_citation,
            runner: &runner,
        })
        .is_err()
    );
}

fn build_report(path: &str, command_hash: &str, test_name: &str) -> String {
    serde_json::json!({
        "status": "complete",
        "blocker_disposition": "none",
        "summary": "synthetic evidence",
        "acceptance_criteria": [{
            "criterion": "Synthetic checklist item",
            "evidence": format!("{MARKER} changed-path={path} new-test={test_name} new-test-command-sha256={command_hash}")
        }],
        "verification": ["cargo test --lib"],
        "remaining": []
    })
    .to_string()
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}
