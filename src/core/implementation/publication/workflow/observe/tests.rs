use super::*;
use serde_json::json;

#[test]
fn hosted_checks_bind_to_the_published_pr_and_exact_revisions() {
    let publication = PublishedWorkflowPr {
        repository: "github.com/example/fixture".into(),
        url: "https://github.com/example/fixture/pull/7".into(),
        number: 7,
        base: "a".repeat(40),
        head: "b".repeat(40),
        preview: "c".repeat(64),
        receipt: "synthetic-publication".into(),
    };
    let mut value = json!({
        "url": publication.url, "number": publication.number, "isCrossRepository": false,
        "headRefOid": publication.head, "baseRefOid": publication.base,
        "statusCheckRollup": [],
    });
    let digest = "d".repeat(64);
    let state = |value: &serde_json::Value| inspect(value, &publication, &digest).unwrap().state;
    assert_eq!(state(&value), WorkflowCheckState::Unknown);
    let check = |status, conclusion| json!({"__typename":"CheckRun", "status":status, "conclusion": conclusion});
    value["statusCheckRollup"] = json!([check("COMPLETED", "NEUTRAL")]);
    assert_eq!(state(&value), WorkflowCheckState::Unknown);
    value["statusCheckRollup"] = json!([check("COMPLETED", "SUCCESS"), check("IN_PROGRESS", "")]);
    assert_eq!(state(&value), WorkflowCheckState::Pending);
    value["statusCheckRollup"][1] = check("COMPLETED", "FAILURE");
    assert_eq!(state(&value), WorkflowCheckState::Failed);
    value["statusCheckRollup"][1] = check("COMPLETED", "SKIPPED");
    assert_eq!(state(&value), WorkflowCheckState::ReportedPassing);
    for key in [
        "headRefOid",
        "baseRefOid",
        "url",
        "number",
        "isCrossRepository",
    ] {
        let mut different = value.clone();
        different[key] = json!(null);
        assert!(inspect(&different, &publication, &digest).is_err());
    }
}
