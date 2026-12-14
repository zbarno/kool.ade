//! Production boundary: this calls `integrate_reviewed_dependencies` with real
//! source, sibling, and assigned Git clones plus lifecycle and planning-board
//! records. It proves the clone receives only the reviewed head, replay leaves
//! later edits intact, and a stale reviewed head is rejected before workspace
//! mutation. A unit test cannot prove Git tree and receipt behavior. It uses
//! local Git only (no Docker or network); setup cost is moderate.
use self::fixture::Fixture;

#[path = "integration/fixture.rs"]
mod fixture;

#[test]
fn seeds_reviewed_sibling_and_replay_preserves_ongoing_edits() {
    let mut fixture = Fixture::new();
    fixture.integrate().unwrap();
    let seeded_head = fixture.git(&fixture.current_repo, &["rev-parse", "HEAD"]);
    assert!(
        fixture
            .git(
                &fixture.current_repo,
                &["show", "-s", "--format=%B", &seeded_head]
            )
            .contains(&format!("Koolade-Subtask-Head: {}", fixture.reviewed_head))
    );
    assert_eq!(
        fixture.git(&fixture.current_repo, &["show", "HEAD:src/sibling.rs"]),
        "reviewed sibling"
    );
    let ongoing = fixture.current_repo.join("src/ongoing.rs");
    std::fs::write(&ongoing, "ongoing edit\n").unwrap();
    let edited_head = fixture.git(&fixture.current_repo, &["rev-parse", "HEAD"]);
    fixture.integrate().unwrap();
    assert_eq!(
        fixture.git(&fixture.current_repo, &["rev-parse", "HEAD"]),
        edited_head
    );
    assert_eq!(std::fs::read_to_string(ongoing).unwrap(), "ongoing edit\n");
}

#[test]
fn stale_reviewed_dependency_head_is_rejected_without_workspace_change() {
    let mut fixture = Fixture::new();
    assert_eq!(
        fixture.git(&fixture.sibling_repo, &["symbolic-ref", "--short", "HEAD"]),
        fixture.sibling_branch
    );
    std::fs::write(fixture.sibling_repo.join("src/later.rs"), "later\n").unwrap();
    fixture.git(&fixture.sibling_repo, &["add", "."]);
    fixture.git(
        &fixture.sibling_repo,
        &["commit", "-qm", "later sibling change"],
    );
    assert_eq!(
        fixture.git(&fixture.sibling_repo, &["symbolic-ref", "--short", "HEAD"]),
        fixture.sibling_branch
    );
    let before = fixture.git(&fixture.current_repo, &["rev-parse", "HEAD"]);
    let before_status = fixture.git(&fixture.current_repo, &["status", "--porcelain"]);
    let error = fixture.integrate().unwrap_err();
    assert!(error.to_string().contains("reviewed head"));
    assert_eq!(
        fixture.git(&fixture.current_repo, &["rev-parse", "HEAD"]),
        before
    );
    assert_eq!(
        fixture.git(&fixture.current_repo, &["status", "--porcelain"]),
        before_status
    );
    assert!(!fixture.current_repo.join("src/sibling.rs").exists());
}
