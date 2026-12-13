//! Resumable task generation with per-artifact validation and bounded repair.
//! Checkpoints and immutable attempt evidence are private runtime data, not tasks.
mod decompose;
mod generation;
pub(crate) mod prompt;
mod repair;
pub(super) mod response;
mod run;
pub(crate) use generation::generate as generate_with_outcomes;

pub fn generate(
    harness: &dyn crate::harness::AiHarness,
    request: &crate::harness::PlanningRequest,
    state: &crate::core::state::PlannerState,
    started: std::time::Instant,
) -> Result<generation::TaskGenerationOutcome, crate::error::AppError> {
    generation::generate(harness, request, state, started, &[])
}

#[cfg(test)]
mod tests;
