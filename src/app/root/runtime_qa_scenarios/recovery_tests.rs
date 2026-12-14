//! Boundary: the private Runtime QA run directory and worker lock used before a retry event.
//! This filesystem guard needs a real temporary store because lock contention and directory
//! entries are OS behavior; no Docker, desktop, SSH, network, or provider is involved. Setup is
//! a temporary directory plus a few files and is expected to be negligible.

use crate::app::root::tick::activity::runtime_qa::acquire_reportless_run_lock;
use crate::runtime_qa::RuntimeQaStore;

#[test]
fn reportless_retry_guard_locks_the_run_and_rejects_any_report_artifact_entry() {
    let temp = tempfile::tempdir().unwrap();
    let store = RuntimeQaStore::new(temp.path());
    let run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let run_dir = store.root().join(&run_id);

    let lock = acquire_reportless_run_lock(store.root(), &run_id).unwrap();
    assert!(acquire_reportless_run_lock(store.root(), &run_id).is_err());
    drop(lock);

    for artifact in ["result.json", "evidence.json"] {
        std::fs::create_dir_all(&run_dir).unwrap();
        // A directory is deliberately not readable as a valid report file, but its presence
        // must still block recovery just like malformed or unreadable report data.
        std::fs::create_dir(run_dir.join(artifact)).unwrap();
        assert!(acquire_reportless_run_lock(store.root(), &run_id).is_err());
        std::fs::remove_dir(run_dir.join(artifact)).unwrap();
    }
}
