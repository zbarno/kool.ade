use super::*;
pub(super) fn dispatch(envelope: &EnvelopeV1) -> Result<(Kind, Value), ExecutionError> {
    let request: PreCommandFailureRequest = decode(&envelope.payload)?;
    require_execution_id(envelope, &request.handle.execution_id)?;
    request
        .workspace
        .validate()
        .map_err(|_| super::super::incompatible("pre-command failure workspace is invalid"))?;
    crate::execution::contract::validate_identifier(&request.authorization_generation)
        .map_err(|_| super::super::incompatible("pre-command authorization is invalid"))?;
    if request.workspace.task_id != request.handle.task_id {
        return Err(super::super::incompatible(
            "pre-command failure scope is invalid",
        ));
    }
    let record = crate::persistence::execution_records::load_for_pre_command_failure(
        &request.handle.task_id,
        &request.handle.execution_id,
    )
    .map_err(|_| super::super::incompatible("worker execution evidence is unavailable"))?
    .ok_or_else(|| super::super::incompatible("worker execution evidence is missing"))?;
    use crate::execution::contract::EventPageRequestV1;
    let cursor = crate::persistence::execution_records::journal_cursor(
        &request.handle.task_id,
        &request.handle.execution_id,
    )
    .map_err(|_| super::super::incompatible("worker failure event evidence is unavailable"))?;
    if cursor != record.event_cursor || cursor > 256 {
        return Err(super::super::incompatible(
            "worker failure event evidence is truncated or changed",
        ));
    }
    let events = crate::persistence::execution_records::load_events(
        &request.handle.task_id,
        &request.handle.execution_id,
        EventPageRequestV1 {
            after_sequence: 0,
            max_events: 256,
        },
    )
    .map_err(|_| super::super::incompatible("worker failure event evidence is unavailable"))?;
    if events.len() as u64 != cursor {
        return Err(super::super::incompatible(
            "worker failure event evidence is truncated or changed",
        ));
    }
    let proof = crate::execution::remote::protocol::from_worker_evidence(
        &record,
        &events,
        &request.handle,
        &request.authorization_generation,
        &request.workspace,
    )
    .map_err(|_| super::super::incompatible("worker pre-command evidence is incompatible"))?;
    proof
        .validate_for(
            &request.handle,
            &request.authorization_generation,
            &request.workspace,
        )
        .map_err(|_| super::super::incompatible("worker pre-command evidence is incompatible"))?;
    json_value(proof).map(|value| (Kind::Acknowledge, value))
}
