use super::*;

#[test]
fn reviewer_refresh_retry_requires_the_saved_verified_subject() {
    assert!(enforce_review_refresh_verified(true, true).is_ok());
    assert!(enforce_review_refresh_verified(false, false).is_ok());
    assert!(enforce_review_refresh_verified(true, false).is_err());
}

#[test]
fn consumed_corrective_rereview_rejects_an_altered_candidate_without_author_fallback() {
    assert!(enforce_existing_verification(true, true).is_ok());
    assert!(enforce_existing_verification(false, false).is_ok());
    // A changed checkout makes the saved verified report stale; the reviewer-only
    // resume must stop before verification can fall through to implementation work.
    assert!(enforce_existing_verification(true, false).is_err());
}
