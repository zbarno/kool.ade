use super::*;

fn binding_summary(
    coverage: crate::harness::prompt_catalog::CoverageV1,
) -> ManagerCodeReviewFindings {
    ManagerCodeReviewFindings {
        task_uid: "task".into(),
        subject_hash: "subject".into(),
        diff_hash: "diff".into(),
        head_sha: "head".into(),
        prompt_hash: "prompt".into(),
        reviewer_run_id: "review-run".into(),
        reviewer_session_id: "review-session".into(),
        author_run_id: "author-run".into(),
        author_session_id: "author-session".into(),
        pass: true,
        outcome: None,
        coverage: vec![coverage],
        untested: Vec::new(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        findings: Vec::new(),
    }
}

fn coverage() -> crate::harness::prompt_catalog::CoverageV1 {
    crate::harness::prompt_catalog::CoverageV1 {
        requirement: "req".into(),
        status: crate::harness::prompt_catalog::CoverageStatus::Pass,
        evidence: vec!["e".into()],
        checklist_observation: None,
    }
}

#[test]
fn receipt_binding_preserves_legacy_coverage_and_binds_every_coverage_field() {
    // Golden digest from the pre-observation CoverageV1 Debug representation.
    let legacy = binding_summary(coverage());
    assert_eq!(
        receipt_binding(&legacy),
        "b2106fa6ee2105443df003bd245ef7886a28b06ec67c05d8e60f389cb1837fe0"
    );

    let original = receipt_binding(&legacy);
    let mut changed_requirement = coverage();
    changed_requirement.requirement.push('!');
    assert_ne!(
        receipt_binding(&binding_summary(changed_requirement)),
        original
    );

    let mut changed_status = coverage();
    changed_status.status = crate::harness::prompt_catalog::CoverageStatus::Fail;
    assert_ne!(receipt_binding(&binding_summary(changed_status)), original);

    let mut changed_evidence = coverage();
    changed_evidence.evidence[0].push('!');
    assert_ne!(
        receipt_binding(&binding_summary(changed_evidence)),
        original
    );

    let observed = || crate::harness::prompt_catalog::ChecklistObservationV1 {
        file: "src/example.rs".into(),
        observation: "test appears".into(),
        command: "cargo test".into(),
    };
    let mut populated = coverage();
    populated.checklist_observation = Some(observed());
    let populated_binding = receipt_binding(&binding_summary(populated.clone()));
    for change in 0..3 {
        let mut altered = populated.clone();
        let observation = altered.checklist_observation.as_mut().unwrap();
        match change {
            0 => observation.file.push('!'),
            1 => observation.observation.push('!'),
            _ => observation.command.push('!'),
        }
        assert_ne!(
            receipt_binding(&binding_summary(altered)),
            populated_binding
        );
    }
}
