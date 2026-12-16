use super::*;

#[test]
fn summaries_are_isolated_by_state_root() {
    let first = std::env::temp_dir().join(format!("validation-cache-a-{}", uuid::Uuid::new_v4()));
    let second = std::env::temp_dir().join(format!("validation-cache-b-{}", uuid::Uuid::new_v4()));
    let task = uuid::Uuid::new_v4().hyphenated().to_string();
    let execution = uuid::Uuid::new_v4().hyphenated().to_string();
    let identity = b"same-file-identity";
    let digest = digest(identity);
    remember_terminal(
        &first,
        &task,
        &execution,
        &digest,
        TerminalRecordSummary {
            owner_instance_id: uuid::Uuid::new_v4().hyphenated().to_string(),
            updated_at_unix_ms: 42,
        },
    );
    assert!(terminal_summary(&first, &task, &execution, &digest).is_some());
    assert!(terminal_summary(&second, &task, &execution, &digest).is_none());
}
