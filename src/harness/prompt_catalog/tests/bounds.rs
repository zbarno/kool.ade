use super::*;

#[test]
fn oversized_role_payload_is_rejected_before_rendering() {
    let input = base(
        PromptRole::Manager,
        RolePayloadV1::Manager {
            board_event_cursor: "cursor".into(),
            work_graph: vec!["x".repeat(4097)],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    );
    assert!(render(&input).unwrap_err().contains("work_graph"));
}

#[test]
fn manager_payload_reports_the_invalid_cursor_field() {
    let input = base(
        PromptRole::Manager,
        RolePayloadV1::Manager {
            board_event_cursor: String::new(),
            work_graph: vec![],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    );
    assert!(render(&input).unwrap_err().contains("board_event_cursor"));
}

#[test]
fn evidence_metadata_counts_toward_the_total_quoted_evidence_limit() {
    let mut input = base(
        PromptRole::Manager,
        RolePayloadV1::Manager {
            board_event_cursor: "cursor".into(),
            work_graph: vec![],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    );
    input.evidence_manifest.clear();
    for index in 0..128 {
        input.evidence_manifest.push(EvidenceItem {
            id: format!("evidence-{index}"),
            workspace_uid: input.workspace_uid.clone(),
            origin: EvidenceOrigin::Repository,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: format!("{}.md", "s".repeat(1018)),
            content: "short evidence".into(),
        });
    }
    assert!(render(&input).unwrap_err().contains("64 KiB"));
}

#[test]
fn pr_preparer_keeps_every_near_limit_diff_chunk_in_the_rendered_prompt() {
    let mut input = base(
        PromptRole::PrPreparer,
        RolePayloadV1::Pr {
            reviewed_task_refs: vec![],
            approved_subtasks: vec![],
            base_ref: "refs/heads/main".into(),
            head_ref: "refs/heads/feature".into(),
        },
    );
    input.evidence_manifest.clear();
    let plan = "approved-feature-plan-content-".to_owned() + &"P".repeat(30 * 1024);
    let plan_chunks = plan
        .as_bytes()
        .chunks(8 * 1024)
        .map(|chunk| String::from_utf8(chunk.to_vec()).unwrap())
        .collect::<Vec<_>>();
    for (index, content) in plan_chunks.iter().enumerate() {
        input.evidence_manifest.push(EvidenceItem {
            id: format!("approved-feature-plan-{index}"),
            workspace_uid: input.workspace_uid.clone(),
            origin: EvidenceOrigin::User,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "user-approved feature plan".into(),
            content: content.clone(),
        });
    }
    let chunks = (0..8)
        .map(|index| char::from(b'A' + index as u8).to_string().repeat(8 * 1024))
        .collect::<Vec<_>>();
    for (index, content) in chunks.iter().enumerate() {
        input.evidence_manifest.push(EvidenceItem {
            id: format!("integrated-diff-{index}"),
            workspace_uid: input.workspace_uid.clone(),
            origin: EvidenceOrigin::Repository,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "complete immutable integrated Git diff".into(),
            content: content.clone(),
        });
    }

    let rendered = render(&input).unwrap();
    for chunk in plan_chunks {
        assert!(
            rendered.user.contains(&chunk),
            "rendered plan omitted a chunk"
        );
    }
    for chunk in chunks {
        assert!(
            rendered.user.contains(&chunk),
            "rendered diff omitted a chunk"
        );
    }
}

#[test]
fn current_code_reviewer_accepts_complete_evidence_over_64_kib() {
    let mut input = base(
        PromptRole::CodeReviewer,
        RolePayloadV1::Review {
            subject_revision: "base...head".into(),
            subject_hash: "a".repeat(64),
            author_run_id: "author-run".into(),
            reviewer_run_id: "reviewer-run".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
            requirements_matrix: vec![],
            explicit_exclusions: vec![],
        },
    );
    input.evidence_manifest.clear();
    for index in 0..10 {
        input.evidence_manifest.push(EvidenceItem {
            id: format!("diff-{index}"),
            workspace_uid: input.workspace_uid.clone(),
            origin: EvidenceOrigin::Repository,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "complete immutable git diff".into(),
            content: "D".repeat(8 * 1024),
        });
    }
    let rendered = render(&input).unwrap();
    assert_eq!(rendered.user.matches(&"D".repeat(8 * 1024)).count(), 10);
}

#[test]
fn expanded_evidence_limit_rejects_oversized_target_and_preserves_other_roles() {
    let mut reviewer = base(
        PromptRole::CodeReviewer,
        RolePayloadV1::Review {
            subject_revision: "base...head".into(),
            subject_hash: "a".repeat(64),
            author_run_id: "author-run".into(),
            reviewer_run_id: "reviewer-run".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
            requirements_matrix: vec![],
            explicit_exclusions: vec![],
        },
    );
    reviewer.evidence_manifest.clear();
    for index in 0..49 {
        reviewer.evidence_manifest.push(EvidenceItem {
            id: format!("evidence-{index}"),
            workspace_uid: reviewer.workspace_uid.clone(),
            origin: EvidenceOrigin::Repository,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "source".into(),
            content: "x".repeat(8 * 1024),
        });
    }
    assert!(render(&reviewer).is_err());

    let mut manager = base(
        PromptRole::Manager,
        RolePayloadV1::Manager {
            board_event_cursor: "cursor".into(),
            work_graph: vec![],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    );
    manager.evidence_manifest[0].content = "x".repeat(65 * 1024);
    assert!(
        render(&manager)
            .unwrap_err()
            .contains("per-item prompt limit")
    );
}

#[test]
fn implementer_and_repair_worker_allow_bounded_request_and_approved_reference_evidence() {
    for role in [PromptRole::Implementer, PromptRole::RepairWorker] {
        let payload = match role {
            PromptRole::Implementer => RolePayloadV1::Worker {
                assigned_task: "task".into(),
                assigned_subtasks: vec![],
                immutable_baseline: "approved baseline".into(),
                allowed_execution_tools: vec![],
                force_author_correction: false,
                trusted_continuation_strategy: false,
            },
            PromptRole::RepairWorker => RolePayloadV1::Repair {
                assigned_blocking_findings: vec!["finding".into()],
                latest_applicable_direction: None,
                approved_task_baseline: "approved baseline".into(),
                allowed_execution_tools: vec![],
                force_author_correction: false,
                trusted_continuation_strategy: false,
            },
            _ => unreachable!(),
        };
        let mut input = base(role, payload);
        input.evidence_manifest.clear();
        for (id, source, content) in [
            (
                "implementation-request",
                "application-built request",
                "R".repeat(50 * 1024),
            ),
            (
                "approved-product-reference",
                "exact approved product reference",
                "A".repeat(50 * 1024),
            ),
        ] {
            input.evidence_manifest.push(EvidenceItem {
                id: id.into(),
                workspace_uid: input.workspace_uid.clone(),
                origin: EvidenceOrigin::User,
                confidentiality: EvidenceConfidentiality::WorkspacePrivate,
                source: source.into(),
                content,
            });
        }
        let rendered = render(&input).unwrap();
        assert!(rendered.user.contains(&"R".repeat(50 * 1024)));
        assert!(rendered.user.contains(&"A".repeat(50 * 1024)));

        for evidence in &mut input.evidence_manifest {
            evidence.content = "x".repeat(64 * 1024);
        }
        assert!(render(&input).unwrap_err().contains("128 KiB"));
    }
}

#[test]
fn other_roles_keep_the_64_kib_aggregate_evidence_limit() {
    let mut input = base(
        PromptRole::Manager,
        RolePayloadV1::Manager {
            board_event_cursor: "cursor".into(),
            work_graph: vec![],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    );
    input.evidence_manifest.clear();
    for index in 0..2 {
        input.evidence_manifest.push(EvidenceItem {
            id: format!("evidence-{index}"),
            workspace_uid: input.workspace_uid.clone(),
            origin: EvidenceOrigin::Repository,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "source".into(),
            content: "x".repeat(33 * 1024),
        });
    }
    assert!(render(&input).unwrap_err().contains("64 KiB"));
}

#[test]
fn spec_reconciler_has_a_bounded_large_evidence_aggregate() {
    let mut input = base(
        PromptRole::SpecReconciler,
        RolePayloadV1::SpecSync {
            approved_requirements: vec!["REQ-1: preserve complete evidence".into()],
            verified_implementation_refs: vec!["review:synthetic".into()],
        },
    );
    input.evidence_manifest.clear();
    for index in 0..6 {
        input.evidence_manifest.push(EvidenceItem {
            id: format!("evidence-{index}"),
            workspace_uid: input.workspace_uid.clone(),
            origin: EvidenceOrigin::Application,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "complete reconciliation evidence".into(),
            content: char::from(b'A' + index as u8).to_string().repeat(60 * 1024),
        });
    }
    let rendered = render(&input).unwrap();
    for letter in ['A', 'B', 'C', 'D', 'E', 'F'] {
        assert!(
            rendered
                .user
                .contains(&letter.to_string().repeat(60 * 1024))
        );
    }

    input.evidence_manifest.push(EvidenceItem {
        id: "evidence-over-limit".into(),
        workspace_uid: input.workspace_uid.clone(),
        origin: EvidenceOrigin::Application,
        confidentiality: EvidenceConfidentiality::WorkspacePrivate,
        source: "complete reconciliation evidence".into(),
        content: "G".repeat(60 * 1024),
    });
    assert!(render(&input).unwrap_err().contains("384 KiB"));
}

#[test]
fn evidence_that_exceeds_rendered_budget_is_rejected_without_truncation() {
    let mut input = base(
        PromptRole::Manager,
        RolePayloadV1::Manager {
            board_event_cursor: "cursor".into(),
            work_graph: vec![],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    );
    input.evidence_manifest.clear();
    for index in 0..6 {
        input.evidence_manifest.push(EvidenceItem {
            id: format!("evidence-{index}"),
            workspace_uid: input.workspace_uid.clone(),
            origin: EvidenceOrigin::Repository,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "source.md".into(),
            content: "x".repeat(12 * 1024),
        });
    }
    assert!(render(&input).unwrap_err().contains("64 KiB"));
}
