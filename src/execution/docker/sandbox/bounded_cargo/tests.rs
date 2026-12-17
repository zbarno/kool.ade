use crate::execution::contract::ExecutionModeV1;

use super::uses_implementation_git_inspection as inspect;

#[test]
fn implementation_git_inspection_detection_is_narrow() {
    let shell = ["sh".to_owned(), "-s".to_owned()];
    assert!(inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("git status --short\ngit log -3\n")
    ));
    assert!(inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("pwd; git status --short\n")
    ));
    assert!(inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("echo ok && git -C /workspace diff HEAD~1\n")
    ));
    assert!(inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("git --no-pager log -3\n")
    ));
    assert!(inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("GIT_OPTIONAL_LOCKS=0 git --no-pager status --short\n")
    ));
    assert!(inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("env GIT_OPTIONAL_LOCKS=0 git --no-pager diff --cached\n")
    ));
    assert!(!inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("echo git status\n")
    ));
    assert!(!inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("cargo test\n")
    ));
    assert!(!inspect(
        ExecutionModeV1::Implementation,
        &shell,
        Some("git status --short && cargo test\n")
    ));
    assert!(!inspect(
        ExecutionModeV1::PlanningReadOnly,
        &shell,
        Some("git status\n")
    ));
    assert!(!inspect(
        ExecutionModeV1::Implementation,
        &["git".to_owned(), "status".to_owned()],
        None
    ));
}
