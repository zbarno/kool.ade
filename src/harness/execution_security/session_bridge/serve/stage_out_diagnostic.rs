use crate::execution::{contract::ExecutionResultV1, errors::ExecutionErrorKind};

const STAGE_OUT_ARCHIVE_LIMIT_FAILURE: &str =
    "Container workspace archive exceeded its synchronization limit";
const STAGE_OUT_DIAGNOSTIC: &str = "The workspace archive exceeded its synchronization size limit, so workspace changes were not synchronized. Inspect the actual assigned files before reapplying any needed edits, and run the test in a separate standalone call.\n\n";

pub(super) fn add_stage_out_diagnostic(stdout: String, result: &ExecutionResultV1) -> String {
    let is_stage_out_limit_failure = result.failure.as_ref().is_some_and(|failure| {
        failure.kind == ExecutionErrorKind::ExecutionFailed
            && failure.message == STAGE_OUT_ARCHIVE_LIMIT_FAILURE
    });

    if is_stage_out_limit_failure {
        format!("{STAGE_OUT_DIAGNOSTIC}{stdout}")
    } else {
        stdout
    }
}

#[cfg(test)]
#[path = "stage_out_diagnostic/tests.rs"]
mod tests;
