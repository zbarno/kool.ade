use super::super::super::CodeReviewReceiptV1;
use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt};
use std::{path::Path, process::Command};

pub(super) fn acceptance_criteria(
    markers: &[String],
    command_hash: &str,
) -> Vec<serde_json::Value> {
    std::iter::once(serde_json::json!({
        "criterion": "AC-1",
        "evidence": format!("verified-test-report-0 changed-path=src/example.rs new-test=synthetic_test_0 new-test-command-sha256={command_hash}")
    }))
    .chain(markers.iter().enumerate().map(|(index, marker)| {
        serde_json::json!({
            "criterion": format!("Checklist item {}", index + 1),
            "evidence": format!("{marker} changed-path=src/example.rs new-test=synthetic_test_{index} new-test-command-sha256={command_hash}")
        })
    }))
    .collect()
}
pub(super) struct RestoreHome(pub(super) Option<std::ffi::OsString>);

impl Drop for RestoreHome {
    fn drop(&mut self) {
        match self.0.take() {
            Some(home) => unsafe { std::env::set_var("KOOLADE_HOME", home) },
            None => unsafe { std::env::remove_var("KOOLADE_HOME") },
        }
    }
}

pub(super) fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

pub(super) fn git_bytes(repo: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    output.stdout
}

pub(super) fn commit(repo: &Path, message: &str) {
    git(repo, &["add", "--all"]);
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Synthetic Author",
            "-c",
            "user.email=author@example.invalid",
            "commit",
            "--quiet",
            "-m",
            message,
        ])
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(output.status.success(), "synthetic git commit failed");
}

pub(super) fn gate(
    receipt: &CodeReviewReceiptV1,
    receipt_uid: &str,
    subject_sha256: &str,
) -> GateReceipt {
    GateReceipt {
        receipt_uid: receipt_uid.into(),
        subject_uid: "00000000-0000-4000-8000-000000000032".into(),
        subject_sha256: subject_sha256.into(),
        actor: GateActor::IndependentReviewer,
        decision: GateDecision::ChangesRequested,
        recorded_at_unix_ms: 10,
        evidence_refs: vec!["synthetic-review-evidence".into()],
        prompt_sha256: Some(receipt.prompt.identity_sha256()),
        prompt_manifest: Some(receipt.prompt.clone()),
        reviewer_run_id: Some(receipt.reviewer_run_id.clone()),
        author_run_id: Some(receipt.author_run_id.clone()),
        reviewer_session_id: Some(receipt.reviewer_session_id.clone()),
        author_session_id: Some(receipt.author_session_id.clone()),
    }
}
