use super::{ExecutionRecordV1, record::is_canonical_uuid};
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use std::collections::BTreeSet;

/// Load immutable pre-command evidence only when the persisted record
/// explicitly contains the command-start boundary introduced by this schema.
pub(crate) fn load_for_pre_command_failure(
    task_id: &str,
    execution_id: &str,
) -> Result<Option<ExecutionRecordV1>, String> {
    load_for_pre_command_failure_at(&crate::persistence::state_root(), task_id, execution_id)
}

pub(crate) fn load_for_pre_command_failure_at(
    state_root: &std::path::Path,
    task_id: &str,
    execution_id: &str,
) -> Result<Option<ExecutionRecordV1>, String> {
    if !is_canonical_uuid(task_id) || !is_canonical_uuid(execution_id) {
        return Err("execution record lookup identity is invalid".into());
    }
    let Some(bytes) = super::store::read_record_bytes(super::store::record_path_at(
        state_root,
        task_id,
        execution_id,
    ))?
    else {
        return Ok(None);
    };
    validate_unique_keys_and_explicit_evidence(&bytes)?;
    let record: ExecutionRecordV1 =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    record.validate()?;
    if record.task_id != task_id || record.execution_id != execution_id {
        return Err("execution record path does not match its identity".into());
    }
    Ok(Some(record))
}

fn validate_unique_keys_and_explicit_evidence(bytes: &[u8]) -> Result<(), String> {
    struct TopLevelKeys;
    impl<'de> Visitor<'de> for TopLevelKeys {
        type Value = BTreeSet<String>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("an execution record object without duplicate keys")
        }

        fn visit_map<M>(self, mut map: M) -> Result<Self::Value, M::Error>
        where
            M: MapAccess<'de>,
        {
            let mut keys = BTreeSet::new();
            while let Some(key) = map.next_key::<String>()? {
                if !keys.insert(key.clone()) {
                    return Err(serde::de::Error::custom("duplicate execution record key"));
                }
                let _: IgnoredAny = map.next_value()?;
            }
            Ok(keys)
        }
    }
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let keys = deserializer
        .deserialize_map(TopLevelKeys)
        .map_err(|error| error.to_string())?;
    deserializer.end().map_err(|error| error.to_string())?;
    if !["command_started", "command_id", "output_bytes"]
        .iter()
        .all(|key| keys.contains(*key))
    {
        return Err("execution record lacks explicit command-start or output evidence".into());
    }
    Ok(())
}
