use super::{LIVE_VERIFY_PROMPT, live_verification_args};

#[test]
fn live_verification_uses_the_configured_model() {
    let args = live_verification_args(std::path::Path::new("/codex"), Some("gpt-6-luna"));
    assert_eq!(
        args,
        [
            "/codex",
            "exec",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--ephemeral",
            "--model",
            "gpt-6-luna",
            LIVE_VERIFY_PROMPT,
        ]
    );
}

#[test]
fn live_verification_leaves_model_unset_without_an_override() {
    let args = live_verification_args(std::path::Path::new("/codex"), None);
    assert_eq!(
        args,
        [
            "/codex",
            "exec",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--ephemeral",
            LIVE_VERIFY_PROMPT,
        ]
    );
}
