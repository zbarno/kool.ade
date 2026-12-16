use super::*;

use crate::error::AppError;
use std::sync::atomic::AtomicUsize;

#[path = "tests/cleanup_helpers.rs"]
mod cleanup_helpers;
#[path = "tests/fixture.rs"]
mod fixture;
#[path = "tests/providers.rs"]
mod providers;
#[path = "tests/sandbox.rs"]
mod sandbox;
use cleanup_helpers::*;
use fixture::*;
use providers::*;
use sandbox::*;

#[path = "tests/auto_mode_commit.rs"]
mod auto_mode_commit;
#[path = "tests/auto_mode_conflicts.rs"]
mod auto_mode_conflicts;
#[path = "tests/cleanup.rs"]
mod cleanup;
#[path = "tests/docker_lifecycle.rs"]
mod docker_lifecycle;
#[path = "tests/initial_reconciliation.rs"]
mod initial_reconciliation;
#[path = "tests/publication_checks.rs"]
mod publication_checks;
#[path = "tests/publication_lifecycle.rs"]
mod publication_lifecycle;
#[path = "tests/recovery_corrections.rs"]
mod recovery_corrections;
#[path = "tests/resume_and_pr.rs"]
mod resume_and_pr;
#[path = "tests/task_repositories.rs"]
mod task_repositories;
#[path = "tests/verification_harness.rs"]
mod verification_harness;
#[path = "tests/worker_context.rs"]
mod worker_context;

/// Exercise the normal run entry point on the graph's generated ticket. Only
/// the author/reviewer replies and the synthetic verification command are local fixtures.
#[cfg(target_os = "linux")]
pub(crate) fn run_generated_child(
    store: &crate::artifacts::planning_store::PlanningStore,
    code: &Path,
    ticket: &str,
) -> anyhow::Result<Implementation> {
    let _verification = install_verification_executor();
    let calls = Arc::new(AtomicUsize::new(0));
    let (progress, _receiver) = mpsc::channel();
    let state = run_with_planning_store_options(
        store,
        &store.root,
        code,
        ticket,
        RunOptions {
            harness: &Fixture {
                mode: "workflow_child",
                calls: calls.clone(),
            },
            cancel: Arc::new(AtomicBool::new(false)),
            progress,
            gh: "/unavailable-workflow-publication-fixture",
            publication_mode: PublicationMode::CreatePullRequest,
            require_independent_checks: true,
            user_context: None,
            latest_decision_uid: None,
            validated_direction: None,
            auto_publish_gate: None,
            claim_lease: None,
            computer_use: None,
        },
    )?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    Ok(state)
}

#[cfg(target_os = "linux")]
pub(crate) fn workflow_reviewer_fixture() -> Box<dyn AiHarness> {
    Box::new(Fixture {
        mode: "workflow_review",
        calls: Arc::new(AtomicUsize::new(0)),
    })
}
