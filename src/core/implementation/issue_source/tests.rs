use super::*;
use serde_json::json;

#[test]
fn only_issue_references_within_the_selected_origin_are_accepted() {
    let repository = "github.com/example/fixture";
    for good in [
        "2",
        "https://github.com/example/fixture/issues/2",
        "https://github.com/Example/Fixture/issues/2",
    ] {
        assert_eq!(issue_number(good, repository).unwrap(), 2);
    }
    for bad in [
        "0",
        "--help",
        "https://github.com/other/fixture/issues/2",
        "https://github.com/example/fixture/pull/2",
        "https://user@github.com/example/fixture/issues/2",
        "https://github.com/example/fixture/issues/2?x=1",
    ] {
        assert!(issue_number(bad, repository).is_err());
    }
}

#[test]
fn provider_result_preserves_source_bytes_and_rejects_scope_changes() {
    let repository = "github.com/example/fixture";
    let mut value = json!({"id":"I_fixture", "number":2, "url":"https://github.com/example/fixture/issues/2", "title":"Synthetic issue", "body":"Line one\nLine two", "updatedAt":"2026-12-05T21:00:00Z"});
    let parse = |value: &serde_json::Value| parse_issue(&value.to_string(), repository, 2);
    let original = parse(&value).unwrap();
    assert_eq!(original.issue.body, "Line one\nLine two");
    value["body"] = json!("Changed");
    assert_ne!(parse(&value).unwrap().source_digest, original.source_digest);
    value["body"] = json!("x".repeat(MAX_BODY_BYTES + 1));
    assert!(parse(&value).is_err());
    value["body"] = json!("");
    value["url"] = json!("https://github.com/example/other/issues/2");
    assert!(parse(&value).is_err());
}

#[test]
fn evidence_preserves_an_entire_snapshot_with_bounded_private_items() {
    let repository = "github.com/example/fixture";
    let body = "🌱\n".repeat(MAX_BODY_BYTES / 5);
    let response = json!({
        "id": "I_fixture", "number": 2,
        "url": "https://github.com/Example/Fixture/issues/2",
        "title": "Synthetic issue", "body": body,
        "updatedAt": "2026-12-05T21:00:00Z"
    });
    let source = parse_issue(&response.to_string(), repository, 2).unwrap();
    let evidence = source.evidence("fixture-workspace").unwrap();
    assert!(evidence.len() > 1);
    assert!(evidence.iter().all(|item| {
        item.content.len() <= 16 * 1024
            && item.confidentiality == EvidenceConfidentiality::WorkspacePrivate
            && item.workspace_uid == "fixture-workspace"
            && item.source.contains(&source.source_digest)
    }));
    let reassembled: String = evidence.into_iter().map(|item| item.content).collect();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&reassembled).unwrap(),
        response
    );
}

#[test]
fn evidence_rejects_modified_persisted_issue_data() {
    let repository = "github.com/example/fixture";
    let response = json!({
        "id": "I_fixture", "number": 2,
        "url": "https://github.com/example/fixture/issues/2",
        "title": "Synthetic issue", "body": "Original body",
        "updatedAt": "2026-12-05T21:00:00Z"
    });
    let mut source = parse_issue(&response.to_string(), repository, 2).unwrap();
    source.issue.body = "Modified body".into();
    assert!(source.evidence("fixture-workspace").is_err());
}
