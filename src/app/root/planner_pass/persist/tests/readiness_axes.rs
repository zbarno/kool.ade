use super::*;

#[test]
fn assessed_axes_normalize_aliases_and_report_unknown_values() {
    let values = ["system-boundaries", "SystemBoundaries", "made-up-axis"].map(str::to_owned);
    let (axes, malformed) = normalize_assessed_axes(&values);
    assert_eq!(
        axes,
        vec![crate::core::planning::ReadinessAxis::SystemBoundaries]
    );
    assert_eq!(malformed, 1);
}

#[test]
fn malformed_axes_are_deduplicated_without_retaining_model_text() {
    let values = ["<control>\u{7}".to_owned(), "<control>\u{7}".to_owned()];
    let (axes, malformed_count) = normalize_assessed_axes(&values);
    assert!(axes.is_empty());
    assert_eq!(malformed_count, 1);
}

#[test]
fn readiness_diagnostics_preserve_maximum_model_notes_and_empty_ready_is_blocked() {
    let model_notes = (0..128)
        .map(|index| format!("model note {index}"))
        .collect::<Vec<_>>();
    let notes = readiness_blocker_notes(model_notes.clone(), 2, false, true);
    assert_eq!(&notes[..128], model_notes.as_slice());
    assert_eq!(
        notes[128],
        "Planner returned 2 unrecognized readiness axes; they were not counted as assessed."
    );
    assert_eq!(notes.len(), 129);

    let notes = readiness_blocker_notes(Vec::new(), 0, true, true);
    assert_eq!(
        notes,
        ["Planner reported ready without assessing any readiness axes or blockers."]
    );

    let feature_uid = uuid::Uuid::from_u128(1).to_string();
    let checklist = crate::core::planning::ReadinessChecklistV1 {
        feature_uid,
        plan_revision: 1,
        spec_revision: None,
        required_requirement_ids: Some(vec!["REQ-1".into()]),
        assessed_axes: Vec::new(),
        acceptance_tests: vec![crate::core::planning::AcceptanceTestTrace {
            requirement_id: "REQ-1".into(),
            test_ref: "tests/retention.rs".into(),
        }],
        evidence_refs: Vec::new(),
        unresolved_blocker_ids: Vec::new(),
        blocker_notes: notes,
        ready: false,
        stalled: false,
        no_progress_count: 0,
        progress_fingerprint: None,
        revision: 0,
    };
    assert!(matches!(
        crate::core::planning::assess_readiness(&[], &checklist, &["REQ-1".into()]),
        crate::core::planning::ReadinessResult::NeedsWork { unassessed, .. }
            if unassessed.len() == crate::core::planning::MATERIAL_AXES.len()
    ));
}
