use super::super::validation::validate_test_marker;

#[test]
fn test_binding_marker_must_appear_once_in_the_canonical_direction() {
    assert!(validate_test_marker(&super::direction_text()).is_ok());
    assert!(
        validate_test_marker(
            "repair-checklist item-1 require-new-rust-tests first item item-2 second item"
        )
        .is_ok()
    );
    assert!(
        validate_test_marker(
            "repair-checklist item-1 first item require-new-rust-tests item-2 second item"
        )
        .is_ok()
    );
    assert!(validate_test_marker("repair-checklist item-1 first item").is_err());
    assert!(validate_test_marker(
        "repair-checklist item-1 require-new-rust-tests first item item-2 second item require-new-rust-tests"
    )
    .is_err());
    assert!(
        validate_test_marker(
            "repair-checklist item-1 first item item-2 require-new-rust-tests second item"
        )
        .is_err()
    );
    assert!(
        validate_test_marker(
            "repair-checklist item-1 require-new-rust-tests-extra first item item-2 second item"
        )
        .is_err()
    );
}
