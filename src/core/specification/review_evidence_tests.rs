use super::*;

#[test]
fn selector_is_optional_exact_and_non_adopting() {
    let base = "# F1: Review evidence\n\n## Intent\n\nIntent.\n\n## Current Behavior\n\nCurrent.\n\n## Desired Behavior\n\nDesired.\n\n## Scope\n\nScope.\n\n## Affected Product Areas\n\n- planning\n\n## Requirements\n\n- REQ-001: Keep approved behavior.\n\n## Decisions and Assumptions\n\nNone.\n\n## Acceptance Criteria\n\n- AC-001: Behavior is observable.\n";
    let selected = format!("{base}\n## Review Evidence\n\nsealed-workspace-byte-integrity-v1\n");
    validate_feature("F1", &selected).unwrap();
    validate_unadopted_feature("F1", &selected).unwrap();

    for malformed in [
        format!("{base}\n## Review Evidence\n\nunknown-selector\n"),
        format!("{base}\n## Review Evidence\n\n**sealed-workspace-byte-integrity-v1**\n"),
        format!("{selected}<!-- additional text -->\n"),
        format!("{base}\n## Review Evidence\n\n```text\nsealed-workspace-byte-integrity-v1\n```\n"),
        format!("{selected}\n## Review Evidence\n\nsealed-workspace-byte-integrity-v1\n"),
    ] {
        assert!(validate_feature("F1", &malformed).is_err());
        assert!(validate_unadopted_feature("F1", &malformed).is_err());
    }
}
