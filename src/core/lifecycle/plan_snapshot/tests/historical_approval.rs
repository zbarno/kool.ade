use super::*;

#[derive(Clone, Copy)]
pub(super) enum HistoricalPlanReview {
    V2,
    V4,
}

impl HistoricalPlanReview {
    fn label(self) -> &'static str {
        match self {
            Self::V2 => "v2",
            Self::V4 => "v4",
        }
    }
}

pub(super) fn use_historical_v4_plan_review(receipt: &mut crate::core::lifecycle::GateReceipt) {
    let manifest = crate::harness::prompt_catalog::PromptManifest {
        role_version: "plan_reviewer/v4".into(),
        system_template_sha256:
            "fcedaaefe16dfc0da744829637fa91547e991926da2bcc2a13e7a1676da2f4a9".into(),
        policy_template_sha256:
            "7d883b0198159f09d1f87d2f3ca4e3c09683d06617eb6082aa22e5147b4e871a".into(),
        user_template_sha256:
            "b7f6c4d93ac19a59431c846cff28ff0136b79ff89db307424c45085b7794294d".into(),
        output_schema_version: "ReviewVerdictV1".into(),
        privilege_profile:
            "read_only_assigned_repository; isolated_fresh_review_context; source_read_resilience_v1"
                .into(),
        confirmed_full_suite_gates: Vec::new(),
    };
    receipt.prompt_sha256 = Some(manifest.identity_sha256());
    receipt.prompt_manifest = Some(manifest);
}

fn use_historical_v2_plan_review(receipt: &mut crate::core::lifecycle::GateReceipt) {
    receipt.prompt_manifest = Some(crate::harness::prompt_catalog::PromptManifest {
        role_version: "plan_reviewer/v2".into(),
        system_template_sha256: "d72dfc0ee5938bb7725b8aa0e0ac56bcd9eee2533563f022f6a0023290a222c4"
            .into(),
        policy_template_sha256: "7d883b0198159f09d1f87d2f3ca4e3c09683d06617eb6082aa22e5147b4e871a"
            .into(),
        user_template_sha256: "528596028f461c30c4f0d8f985f03e03ae62944a55669824bb6b02c36da2b40b"
            .into(),
        output_schema_version: "ReviewVerdictV1".into(),
        privilege_profile: "read_only; isolated_fresh_review_context".into(),
        confirmed_full_suite_gates: Vec::new(),
    });
    receipt.prompt_sha256 =
        Some("55f5e15050afccb8ca5caf514ef70e2b177bac976503f8e1a26b3ff2fda26a92".into());
}

/// Exercises durable approval of an exact historical receipt across a store reopen.
pub(super) fn persist_approved_review_proof(
    snapshot: &PlanSnapshotV1,
    review: HistoricalPlanReview,
) -> crate::core::lifecycle::GateReceipt {
    use crate::artifacts::planning_store::{PlanningStore, StoreMode};
    use crate::core::lifecycle::GateDecision;

    let root = tempfile::tempdir().unwrap();
    crate::artifacts::product_bootstrap::bootstrap_product(
        root.path(),
        &format!("Historical Plan Review {} Fixture", review.label()),
    )
    .unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    super::persist_snapshot(&store, snapshot);
    super::persist_user_confirmation(&store, snapshot);

    // Keep the legacy v2 digest and the resilient v4 manifest as distinct persisted proofs.
    let mut receipt = super::plan_receipt(snapshot, GateDecision::Approved);
    match review {
        HistoricalPlanReview::V2 => use_historical_v2_plan_review(&mut receipt),
        HistoricalPlanReview::V4 => use_historical_v4_plan_review(&mut receipt),
    }
    let verdict = crate::harness::prompt_catalog::ReviewVerdictV1 {
        subject_hash: snapshot.content_hash.clone(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        pass: true,
        outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass),
        coverage: snapshot
            .requirements
            .iter()
            .map(|requirement| crate::harness::prompt_catalog::CoverageV1 {
                checklist_observation: None,
                requirement: requirement.stable_id.clone(),
                status: crate::harness::prompt_catalog::CoverageStatus::Pass,
                evidence: vec![format!("plan:{}", snapshot.uid)],
            })
            .collect(),
        findings: Vec::new(),
        untested: Vec::new(),
    };
    super::persist_review(&store, snapshot, &receipt, &verdict);

    let reopened = PlanningStore::new(store.project_id, root.path(), StoreMode::ManagedLocal);
    assert!(has_approved_review(&reopened, snapshot).unwrap());
    assert_eq!(
        plan_review_receipt(&reopened, snapshot).unwrap(),
        Some(receipt.clone()),
        "the exact historical receipt must survive store reopen"
    );
    receipt
}
