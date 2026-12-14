//! Versioned, evidence-backed contracts for independent runtime QA.

pub(crate) mod applicability_review;
mod browser_driver;
mod contracts;
pub(crate) mod desktop_git_fixture;
mod desktop_keyboard;
pub(super) mod diagnostic_redaction;
pub(crate) mod drivers;
mod gate;
pub(crate) mod orchestrator;
mod recipe_queue_handle;
pub(crate) mod scenario_synthesis;
pub(crate) const MAX_VERIFIED_DESKTOP_EXECUTABLE_BYTES: usize = 384 * 1024 * 1024;
mod store;
#[cfg(test)]
mod tests;
mod worker_handle;

#[cfg(test)]
pub(crate) use browser_driver::{
    build_browser_request, build_service_request, parse_browser_output,
};
pub use contracts::*;
pub use gate::approved_gate_receipt;
pub use orchestrator::{
    QaExecutionContext, QaReviewer, QaScenarioDriver, QaTargetAuthorization, RuntimeQaOrchestrator,
};
pub(crate) use recipe_queue_handle::RuntimeRecipeWorkerHandle;
pub use store::{QaPersistedRunV1, RuntimeQaStore};
pub(crate) use worker_handle::QaWorkerHandle;

/// App-owned line-independent protocol entrypoint for the pinned Linux
/// desktop QA driver image. This is exposed for its dedicated helper binary.
#[cfg(target_os = "linux")]
pub fn execute_linux_desktop_driver_request(bytes: &[u8]) -> Result<Vec<u8>, String> {
    drivers::desktop::execute_request_json(bytes)
}

/// Verify the private Xvfb display and screenshot path in the pinned image.
#[cfg(target_os = "linux")]
pub fn smoke_linux_desktop_driver() -> Result<(u16, u16, usize), String> {
    drivers::desktop::smoke_display()
}

/// Exercise real X11 keyboard/mouse interactions and seeded assertion failure.
#[cfg(target_os = "linux")]
pub fn smoke_linux_desktop_fixture() -> Result<serde_json::Value, String> {
    drivers::desktop::smoke_fixture()
}

/// Launch the synthetic X11 window as a child of the isolated smoke driver.
#[cfg(target_os = "linux")]
pub fn run_linux_desktop_fixture_window() -> Result<(), String> {
    drivers::desktop::run_fixture_window()
}

/// Launch the synthetic egui window as a child of the isolated smoke driver.
#[cfg(target_os = "linux")]
pub fn run_linux_desktop_egui_fixture_window() -> Result<(), String> {
    drivers::desktop::run_egui_fixture_window()
}
