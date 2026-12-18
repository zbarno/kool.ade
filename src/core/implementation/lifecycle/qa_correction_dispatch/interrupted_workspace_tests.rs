use super::*;

#[test]
fn dirty_workspace_requires_preparing_resume_and_exact_receipt() {
    use ImplementationStatus as Status;

    assert!(resume_work_is_identified(
        true,
        Status::AwaitingApproval,
        false,
        false
    ));
    assert!(!resume_work_is_identified(
        false,
        Status::AwaitingApproval,
        true,
        true
    ));
    assert!(!resume_work_is_identified(
        false,
        Status::Blocked,
        true,
        true
    ));
    assert!(!resume_work_is_identified(
        false,
        Status::Interrupted,
        true,
        true
    ));
    assert!(!resume_work_is_identified(
        false,
        Status::Preparing,
        false,
        true
    ));
    assert!(!resume_work_is_identified(
        false,
        Status::Preparing,
        true,
        false
    ));
    assert!(resume_work_is_identified(
        false,
        Status::Preparing,
        true,
        true
    ));
}

#[test]
fn resume_marker_requires_durable_explicit_operator_intent() {
    let directory = tempfile::tempdir().expect("temporary state directory");
    let marker = "Resume accepted; the previous failure is preserved in 123-resume-context.txt.\nPrevious failure detail:\nrunner interrupted";
    assert!(!has_explicit_resume_marker(directory.path(), marker).expect("marker check"));

    std::fs::write(
        directory.path().join("123-resume-context.txt"),
        "previous failure",
    )
    .expect("resume context");
    assert!(!has_explicit_resume_marker(directory.path(), marker).expect("intent missing"));
    std::fs::write(
        directory.path().join("123-explicit-resume-intent"),
        b"operator-resume-v1",
    )
    .expect("explicit resume intent");
    assert!(has_explicit_resume_marker(directory.path(), marker).expect("marker check"));
    assert!(!has_explicit_resume_marker(
        directory.path(),
        "Resume accepted; the previous failure is preserved in 124-resume-context.txt.\nPrevious failure detail:\nrunner interrupted"
    )
    .expect("marker check"));
}
