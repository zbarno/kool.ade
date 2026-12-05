use super::*;

#[test]
fn persisted_uncertain_check_requires_reconciliation_before_a_verdict() {
    let mut record = serde_json::json!({
        "operation":"operation-1","subject":"input","head":"revision",
        "checks":[{"command":"cargo test","passed":null,"output_sha256":"output","detail":"worker disconnected"}],
        "preparation_error":null
    });
    let verdict = |value| serde_json::from_value::<Evidence>(value).unwrap().verdict();
    assert!(
        verdict(record.clone())
            .unwrap_err()
            .to_string()
            .contains("Reconcile operation operation-1")
    );
    for passed in [false, true] {
        record["checks"][0]["passed"] = passed.into();
        assert_eq!(verdict(record.clone()).unwrap(), passed);
    }
    record["checks"] = serde_json::json!([]);
    for reason in [serde_json::Value::Null, "workspace unavailable".into()] {
        record["preparation_error"] = reason;
        let evidence: Evidence = serde_json::from_value(record.clone()).unwrap();
        for output in ["failed_validation_ref", "unknown_validation_ref"] {
            let error = evidence.recorded_verdict(output).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("Reconcile operation operation-1")
            );
        }
        let error = evidence.recorded_verdict("validated_work_ref").unwrap_err();
        assert!(error.to_string().contains("differs from its evidence"));
    }
}
