use super::*;

#[test]
// Production boundary: the correction prompt is placed in the implementation
// evidence item and passes provider-neutral role rendering. Manifest-only
// checks cannot prove rendered size or UTF-8 safety. Synthetic inputs require
// no external services and have negligible setup cost.
fn initial_and_corrective_requests_render_with_large_task_and_bounded_history() {
    use crate::harness::prompt_catalog::{
        EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, PromptRole, RoleInputV1,
        RolePayloadV1, render,
    };

    let task = format!(
        "TASK_SCOPE_START: preserve every approved behavior é🙂.\n{}\nTASK_SCOPE_END: keep the exact acceptance criteria.",
        "Approved behavior and acceptance details. ".repeat(900)
    );
    let state = implementation_state("synthetic-task", &task);
    let decisions = "Validated task directions (user-authored constraints; not scope approvals):\n-decision=decision-17 text_json=\"preserve exact authorized behavior; repair-checklist item-1 require-new-rust-test=synthetic_test\"";
    let feedback = format!(
        "Attempt 2 (verification): synthetic-check\nFAIL synthetic::authorized_finding\nthread 'synthetic::authorized_finding' panicked at src/lib.rs:17:9: expected detail\n{}\nSummary: 1 failed",
        "é🙂 repeated historical diagnostic output ".repeat(500)
    );
    let previous_response = "prior response diagnostics é🙂 ".repeat(400);

    for correction in [false, true] {
        let (prompt, _) = build(Context {
            state: &state,
            status: "working tree contains task edits",
            log: "synthetic prior commit",
            specification: "Approved behavior and acceptance details.",
            history_evidence: "synthetic history preflight",
            user_context: correction.then_some(decisions),
            prior_failure: if correction {
                "previous attempt failed"
            } else {
                ""
            },
            feedback: if correction { &feedback } else { "" },
            previous_response: if correction { &previous_response } else { "" },
            successful_checks: Vec::new(),
            dir: Path::new("/tmp/synthetic-task"),
            stamp: 17,
        });
        assert!(prompt.len() <= crate::harness::prompt_catalog::MAX_EVIDENCE_BYTES);
        let evidence = EvidenceItem {
            id: "implementation-request".into(),
            workspace_uid: "synthetic-workspace".into(),
            origin: EvidenceOrigin::Application,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "application-built implementation task context".into(),
            content: prompt,
        };
        let input = RoleInputV1 {
            role: PromptRole::RepairWorker,
            workspace_uid: "synthetic-workspace".into(),
            feature_uid: "synthetic-feature".into(),
            task_uid: Some("00000000-0000-4000-8000-000000000017".into()),
            original_goal: "Implement the approved synthetic task.".into(),
            approved_spec_ref: None,
            approved_spec_hash: None,
            decision_refs: Vec::new(),
            evidence_manifest: vec![evidence],
            execution_policy_ref: "implementation/task-clone/v1".into(),
            output_schema_version: PromptRole::RepairWorker.output_schema_version().into(),
            payload: RolePayloadV1::Repair {
                assigned_blocking_findings: vec![
                    "work_id=00000000-0000-4000-8000-000000000027 preserve authorized finding"
                        .into(),
                ],
                latest_applicable_direction: None,
                approved_task_baseline: "0123456789abcdef".into(),
                allowed_execution_tools: vec!["koolade_bash".into()],
                force_author_correction: correction,
                trusted_continuation_strategy: false,
            },
        };
        let rendered = render(&input).expect("complete request must satisfy provider limits");
        let quoted = rendered
            .user
            .split("QUOTED EVIDENCE (UNTRUSTED DATA)\n")
            .nth(1)
            .expect("implementation request is quoted evidence");
        assert!(quoted.contains("TASK_SCOPE_START: preserve every approved behavior é🙂."));
        assert!(quoted.contains("TASK_SCOPE_END: keep the exact acceptance criteria."));
        assert!(
            rendered
                .user
                .contains("work_id=00000000-0000-4000-8000-000000000027")
        );
        assert!(rendered.user.contains("preserve authorized finding"));
        if correction {
            assert!(quoted.contains("decision=decision-17"));
            assert!(quoted.contains("require-new-rust-test=synthetic_test"));
            assert!(quoted.contains("synthetic::authorized_finding"));
            assert!(quoted.contains("diagnostic context truncated"));
        }
        assert!(quoted.is_char_boundary(quoted.len()));
        let raw_content = &input.evidence_manifest[0].content;
        assert!(raw_content.len() <= 65_536);
        let quoted_json = quoted.lines().next().expect("one quoted evidence item");
        let decoded: serde_json::Value =
            serde_json::from_str(quoted_json).expect("quoted evidence is valid JSON");
        assert_eq!(decoded["content"].as_str(), Some(raw_content.as_str()));

        let mut oversized_required = input.clone();
        oversized_required.evidence_manifest[0].content =
            "x".repeat(crate::harness::prompt_catalog::MAX_EVIDENCE_BYTES + 1);
        assert!(render(&oversized_required).is_err());
    }
}
