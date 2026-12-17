use super::*;

#[test]
fn pr_preparer_rejects_a_diff_above_the_finite_complete_subject_limit() {
    let oversized = "x".repeat(crate::core::implementation::MAX_REVIEW_DIFF_BYTES as usize + 1);
    assert!(validate_diff_size(&oversized).is_err());
}

#[test]
fn pr_evidence_content_above_the_supported_aggregate_is_rejected() {
    let mut evidence = Vec::new();
    let mut total = 7;
    evidence.push(EvidenceItem {
        id: "existing".into(),
        workspace_uid: "workspace-1".into(),
        origin: EvidenceOrigin::Repository,
        confidentiality: EvidenceConfidentiality::WorkspacePrivate,
        source: "existing evidence".into(),
        content: "preserved".into(),
    });
    let evidence_before = evidence.clone();
    let result = add_chunks(
        &mut evidence,
        &mut total,
        "integrated-diff",
        "complete immutable integrated Git diff",
        EvidenceOrigin::Repository,
        "workspace-1",
        &"x".repeat(MAX_EVIDENCE_BYTES),
    );
    assert!(result.is_err());
    assert_eq!(total, 7);
    assert_eq!(evidence, evidence_before);
}

/// Production boundary: PR Preparer request construction and prompt rendering.
/// Invariant: all approved plan and integrated diff bytes survive chunking and JSON quoting,
/// and the emitted evidence IDs exactly match the application-frozen scope. This covers the
/// combined request path that isolated chunk or renderer unit tests cannot prove. It uses no
/// external services; setup is in-memory and negligible.
#[test]
fn production_request_preserves_large_plan_and_diff_as_quoted_json_evidence() {
    let mut plan = "approved plan: \"café\"\n".to_owned();
    for index in 0..3 {
        plan.push_str(&char::from(b'P' + index).to_string().repeat(10 * 1024));
    }
    let mut diff = String::new();
    for index in 0..61 {
        diff.push_str(&format!(
            "diff --git a/file-{index}.rs b/file-{index}.rs\n+++ b/file-{index}.rs\n+\"quoted\" \\\\ path naïve\n{}\n",
            char::from(b'A' + (index % 26) as u8).to_string().repeat(4_300)
        ));
    }
    assert!(diff.len() > 262_144 && diff.len() < 270_000);
    let scope = super::super::scope::bind_scope(super::super::scope::ScopeInputs {
        task_uid: "task-1".into(),
        base_ref: "refs/heads/main".into(),
        head_ref: "refs/heads/feature".into(),
        base: "base-sha".into(),
        head: "head-sha".into(),
        commits: vec!["head-sha".into()],
        files: vec!["src/main.rs".into()],
        feature_plan: plan.clone(),
        task_spec: "approved task specification".into(),
        gate_evidence: "[]".into(),
        verified_report: "verified report".into(),
        diff: diff.clone(),
    })
    .unwrap();
    let feature = FeatureGoal {
        schema_version: 1,
        feature_uid: "feature-1".into(),
        original_intent: "Prepare the approved feature".into(),
        draft: plan.clone(),
        scope: vec![],
        non_goals: vec![],
        revision: 1,
        phase: crate::core::lifecycle::FeaturePhase::ReadyToDecompose,
        approved_plan_sha256: None,
        plan_snapshot_uid: None,
        plan_snapshot_sha256: None,
        unresolved_questions: vec![],
        decision_refs: vec![],
        review_refs: vec![],
        readiness_evidence_refs: vec![],
        task_uids: vec![],
    };
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    let request = render_request(
        RequestSubject {
            workspace_uid: "workspace-1".into(),
            feature: &feature,
            task_uid: "task-1",
            repository: std::path::Path::new("."),
            reviewed_task_refs: vec![],
            approved_subtasks: vec![],
        },
        &scope,
        &runner,
    )
    .unwrap();
    let quoted = request
        .request
        .prompt_body
        .split("QUOTED EVIDENCE (UNTRUSTED DATA)\n")
        .nth(1)
        .unwrap();
    let records = quoted
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    let ids = records
        .iter()
        .map(|record| record["id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(ids, scope.expected.evidence_ids);
    let content_for = |prefix: &str| {
        records
            .iter()
            .filter(|record| record["id"].as_str().unwrap().starts_with(prefix))
            .map(|record| record["content"].as_str().unwrap())
            .collect::<String>()
    };
    assert_eq!(content_for("approved-feature-plan-"), plan);
    assert_eq!(content_for("integrated-diff-"), diff);
    let diff_chunks = records
        .iter()
        .filter(|record| {
            record["id"]
                .as_str()
                .unwrap()
                .starts_with("integrated-diff-")
        })
        .map(|record| record["content"].as_str().unwrap())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(
        diff_chunks.len(),
        ids.iter()
            .filter(|id| id.starts_with("integrated-diff-"))
            .count()
    );
    assert!(quoted.contains("\\\"quoted\\\""));
    assert!(quoted.contains("naïve"));
}
