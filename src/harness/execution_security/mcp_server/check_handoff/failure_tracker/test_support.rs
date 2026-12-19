use super::Handoff;

pub(in super::super) fn focused_failure_snapshot(
    buffer: &Handoff,
) -> Vec<(String, u8, Option<[u8; 32]>)> {
    buffer
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .failures
        .iter()
        .map(|failure| {
            (
                failure.name.clone(),
                failure.failures,
                failure.diagnostic_strategy,
            )
        })
        .collect()
}
