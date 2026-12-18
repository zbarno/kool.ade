use super::*;

#[test]
fn reviewer_refresh_retry_requires_the_saved_verified_subject() {
    assert!(enforce_review_refresh_verified(true, true).is_ok());
    assert!(enforce_review_refresh_verified(false, false).is_ok());
    assert!(enforce_review_refresh_verified(true, false).is_err());
}

#[test]
fn qa_reviewer_recovery_never_falls_back_to_author_dispatch() {
    assert!(enforce_existing_verification(true, true).is_ok());
    assert!(enforce_existing_verification(false, false).is_ok());
    assert!(enforce_existing_verification(true, false).is_err());
}
