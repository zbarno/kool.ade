use crate::execution::errors::{ExecutionError, ExecutionErrorKind};

const STAGE_OUT_ARCHIVE_LIMIT_FAILURE: &str =
    "Container workspace archive exceeded its synchronization limit";
const STAGE_OUT_DIAGNOSTIC: &str = "The workspace archive exceeded its synchronization size limit, so workspace changes were not synchronized. Inspect the actual assigned files before reapplying any needed edits, and run the test in a separate standalone call.\n\n";

pub(super) fn add_stage_out_diagnostic(stdout: String, failure: Option<&ExecutionError>) -> String {
    if failure.is_some_and(is_stage_out_archive_limit_failure) {
        format!("{STAGE_OUT_DIAGNOSTIC}{stdout}")
    } else {
        stdout
    }
}

pub(super) fn is_stage_out_archive_limit_failure(failure: &ExecutionError) -> bool {
    failure.kind == ExecutionErrorKind::ExecutionFailed
        && failure.message == STAGE_OUT_ARCHIVE_LIMIT_FAILURE
}

#[cfg(test)]
#[path = "stage_out_diagnostic/tests.rs"]
mod tests;
