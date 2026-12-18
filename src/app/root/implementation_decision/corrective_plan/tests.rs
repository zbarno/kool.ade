use super::{decision_text, validate_instructions};

#[test]
fn checklist_text_is_compatible_with_numbered_repair_checklist_tokens() {
    let items = vec![
        "Inspect the rejected diff".into(),
        "Fix the listed blockers".into(),
    ];
    assert_eq!(
        decision_text(&items),
        "repair-checklist item-1 Inspect the rejected diff item-2 Fix the listed blockers"
    );
    assert!(validate_instructions(&items).is_ok());
}

#[test]
fn corrective_plan_checklist_rejects_invalid_item_counts_and_text() {
    assert!(validate_instructions(&["only one".into()]).is_err());
    assert!(validate_instructions(&[" ".into(), "second".into()]).is_err());
    assert!(validate_instructions(&["x".repeat(2049), "second".into()]).is_err());
    assert!(validate_instructions(&["bad\0text".into(), "second".into()]).is_err());
    assert!(validate_instructions(&["Use item-1 exactly".into(), "second".into()]).is_err());
    assert!(validate_instructions(&["repair-checklist".into(), "second".into()]).is_err());
}
