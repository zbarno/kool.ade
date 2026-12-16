use std::fs;

pub(super) fn within_journal_limits(
    event_count: usize,
    current_bytes: u64,
    added_bytes: usize,
) -> bool {
    event_count <= super::MAX_JOURNAL_EVENTS
        && added_bytes <= super::MAX_EVENT_RECORD_BYTES
        && current_bytes.saturating_add(added_bytes as u64) <= super::MAX_JOURNAL_BYTES
}

pub(super) fn event_filename(sequence: u64) -> String {
    format!("{sequence:020}.json")
}

pub(super) fn parse_event_filename(value: &str) -> Result<u64, String> {
    let stem = value
        .strip_suffix(".json")
        .ok_or_else(|| "execution journal filename is invalid".to_owned())?;
    let sequence = stem
        .parse::<u64>()
        .map_err(|_| "execution journal filename is invalid".to_owned())?;
    if sequence == 0 || event_filename(sequence) != value {
        return Err("execution journal filename is invalid".into());
    }
    Ok(sequence)
}

pub(super) fn is_atomic_temp_name(value: &str) -> bool {
    let Some(value) = value.strip_prefix('.') else {
        return false;
    };
    let Some(value) = value.strip_suffix(".koolade.tmp") else {
        return false;
    };
    let Some((event_name, writer)) = value.rsplit_once('.') else {
        return false;
    };
    let Some((pid, sequence)) = writer.split_once('-') else {
        return false;
    };
    parse_event_filename(event_name).is_ok()
        && pid.bytes().all(|byte| byte.is_ascii_digit())
        && sequence.bytes().all(|byte| byte.is_ascii_digit())
}

pub(super) fn inspect_journal_entry(
    entry: &fs::DirEntry,
) -> Result<Option<(String, fs::Metadata)>, String> {
    let name = entry
        .file_name()
        .into_string()
        .map_err(|_| "execution journal filename is invalid")?;
    if is_atomic_temp_name(&name) {
        return Ok(None);
    }
    let metadata = fs::symlink_metadata(entry.path())
        .map_err(|_| "execution journal entry could not be inspected")?;
    Ok(Some((name, metadata)))
}
