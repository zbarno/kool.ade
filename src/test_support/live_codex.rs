//! An opted-in live provider test can use the production sign-in path only
//! for its own disposable app home and the exact authorized workspace.
use crate::execution::contract::WorkspaceRef;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

static ASSIGNMENT: Mutex<Option<(PathBuf, WorkspaceRef)>> = Mutex::new(None);

pub(crate) struct LiveCodexAssignment;

impl LiveCodexAssignment {
    pub(crate) fn acquire(workspace: WorkspaceRef) -> Self {
        assert_eq!(
            std::env::var("KOOLADE_TEST_LIVE_WORKFLOW_REPAIR").as_deref(),
            Ok("1")
        );
        workspace.validate().unwrap();
        let root = crate::persistence::temporary_root().unwrap();
        let mut assignment = ASSIGNMENT.lock().unwrap();
        assert!(assignment.is_none());
        *assignment = Some((root, workspace));
        Self
    }
}

impl Drop for LiveCodexAssignment {
    fn drop(&mut self) {
        *ASSIGNMENT.lock().unwrap() = None;
    }
}

pub(crate) fn permits(scratch: &Path, workspace: &WorkspaceRef) -> bool {
    ASSIGNMENT
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|(root, expected)| scratch.starts_with(root) && expected == workspace)
}
