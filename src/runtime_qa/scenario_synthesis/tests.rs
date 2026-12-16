use super::*;
use crate::runtime_qa::{QaDriverActionV1, QaPlatform, QaScenarioStepV1};
use sha2::Digest;
use std::time::{Duration, Instant};

#[path = "tests/contract.rs"]
mod contract;

fn request() -> crate::runtime_qa::QaRunRequestV1 {
    let uid = || uuid::Uuid::new_v4().hyphenated().to_string();
    let sha = || "a".repeat(64);
    crate::runtime_qa::QaRunRequestV1 {
        workflow_subject: None,
        schema_version: 1,
        mode: Default::default(),
        runtime_image_digest: Some(format!("sha256:{}", "a".repeat(64))),
        runtime_image_profile: None,
        qa_run_id: uid(),
        parent_task_uid: uid(),
        target_id: Some("fixture-target".into()),
        planning_item_uid: None,
        feature_uid: uid(),
        code_head_sha: "a".repeat(40),
        build_artifact_sha256: sha(),
        complete_diff_hash: sha(),
        review_subject_sha256: sha(),
        approved_spec_hash: sha(),
        requirement_ids: vec!["REQ-SYNTH-1".into()],
        acceptance_criteria: vec!["The approved landing page is visible".into()],
        relevant_platforms: vec![QaPlatform::Web],
        startup_recipe_ref: "recipe:approved-web".into(),
        startup_recipe_sha256: sha(),
        execution_session_id: uid(),
        driver_profile_version: "web-driver/v1".into(),
        test_data_fixture_ref: None,
        dependency_cache_refs: Vec::new(),
        bounded_limits: crate::runtime_qa::QaBoundedLimitsV1 {
            max_scenarios: 4,
            max_actions_per_scenario: 8,
            max_total_actions: 16,
            timeout_seconds: 60,
            max_evidence_bytes: 1024 * 1024,
            max_screenshots: 4,
        },
        author_run_id: uid(),
        author_session_id: uid(),
    }
}

#[test]
fn synthesis_role_v3_is_reserved_for_exact_linux_desktop_requests() {
    let mut desktop = request();
    desktop.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    assert_eq!(
        super::scenario_synthesis_role(&desktop),
        crate::harness::prompt_catalog::PromptRole::RuntimeQaScenarioSynthesizerV3
    );

    let mut web = request();
    web.relevant_platforms = vec![QaPlatform::Web];
    assert_eq!(
        super::scenario_synthesis_role(&web),
        crate::harness::prompt_catalog::PromptRole::RuntimeQaScenarioSynthesizer
    );

    let mut headless = request();
    headless.relevant_platforms = vec![QaPlatform::HeadlessService];
    assert_eq!(
        super::scenario_synthesis_role(&headless),
        crate::harness::prompt_catalog::PromptRole::RuntimeQaScenarioSynthesizer
    );

    let mut mixed = request();
    mixed.relevant_platforms = vec![QaPlatform::LinuxDesktop, QaPlatform::Web];
    assert_eq!(
        super::scenario_synthesis_role(&mixed),
        crate::harness::prompt_catalog::PromptRole::RuntimeQaScenarioSynthesizer
    );
}

#[test]
fn approved_requirement_context_revalidates_feature_and_plan_binding() {
    let request = request();
    let evidence = super::evidence::test_fixture()
        .with_approved_requirement_context(
            request.feature_uid.clone(),
            request.approved_spec_hash.clone(),
            "REQ-SYNTH-1: The page remains visible.".into(),
        )
        .unwrap();
    evidence.validate_for(&request).unwrap();

    let mut changed_feature = request.clone();
    changed_feature.feature_uid = "different-feature".into();
    assert!(evidence.validate_for(&changed_feature).is_err());

    let mut changed_plan = request;
    changed_plan.approved_spec_hash = "b".repeat(64);
    assert!(evidence.validate_for(&changed_plan).is_err());
}

#[test]
fn proposal_matching_accepts_only_legacy_absence_of_functional_test_data() {
    let request = request();
    let scenario_value: serde_json::Value = serde_json::from_str(&response_for(&request)).unwrap();
    let scenarios: Vec<crate::runtime_qa::QaScenarioV1> =
        serde_json::from_value(scenario_value["scenarios"].clone()).unwrap();
    let legacy_evidence = super::evidence::test_fixture();
    let receipt_evidence = crate::runtime_qa::QaFunctionalTestEvidenceV1 {
        task_uid: request.parent_task_uid.clone(),
        complete_diff_hash: request.complete_diff_hash.clone(),
        review_subject_sha256: request.review_subject_sha256.clone(),
        receipt: crate::project_runtime::RuntimeReceiptV1 {
            schema_version: 1,
            receipt_id: uuid::Uuid::new_v4().to_string(),
            operation: crate::project_runtime::RuntimeOperation::Test,
            task_id: request.parent_task_uid.clone(),
            target_id: request.target_id.clone().unwrap(),
            source_sha: request.code_head_sha.clone(),
            recipe_id: None,
            state: crate::project_runtime::RuntimeReceiptState::Passed,
            exit_code: Some(0),
            artifact_hashes: Default::default(),
            prepared_dependency_ids: vec![],
            log_reference: None,
            observed_at_unix_ms: 1,
        },
        approved_dependency_ids: vec![],
        execution_id: uuid::Uuid::new_v4().to_string(),
        approved_recipe_argv_sha256: "d".repeat(64),
        named_results: vec!["test unit::accepts ... ok".into()],
    };
    let current_with_receipt = legacy_evidence
        .clone()
        .with_functional_test_evidence(&request.code_head_sha, &[receipt_evidence])
        .unwrap();

    let mut legacy =
        crate::runtime_qa::QaScenarioProposalV1::new(&request, 6, scenarios.clone()).unwrap();
    legacy.source_evidence_sha256 = Some(legacy_evidence.sha256.clone());
    legacy.source_evidence = Some(legacy_evidence);
    assert!(
        legacy
            .validate_source_evidence(&current_with_receipt)
            .is_ok()
    );

    let newly_checked_empty = super::evidence::test_fixture()
        .with_functional_test_evidence(&request.code_head_sha, &[])
        .unwrap();
    let mut new_proposal =
        crate::runtime_qa::QaScenarioProposalV1::new(&request, 6, scenarios).unwrap();
    new_proposal.source_evidence_sha256 = Some(newly_checked_empty.sha256.clone());
    new_proposal.source_evidence = Some(newly_checked_empty);
    assert!(
        new_proposal
            .validate_source_evidence(&current_with_receipt)
            .is_err()
    );
}

fn response_for(request: &crate::runtime_qa::QaRunRequestV1) -> String {
    let scenario = crate::runtime_qa::QaScenarioV1 {
        schema_version: 1,
        id: uuid::Uuid::new_v4().hyphenated().to_string(),
        requirement_ids: request.requirement_ids.clone(),
        preconditions: vec![],
        steps: vec![QaScenarioStepV1 {
            driver_action: QaDriverActionV1::NavigateAllowedUrl {
                url: "http://qa-service/".into(),
            },
            expected_state: Some("landing page visible".into()),
            screenshot_checkpoint: true,
        }],
        expected_results: vec!["Approved landing page is visible".into()],
        negative_paths: vec![],
        visual_expectations: vec![],
        redaction_regions: vec![],
        priority: 1,
    };
    serde_json::json!({ "scenarios": [scenario] }).to_string()
}

/// Production boundary: app-owned synthesis worker -> prompt catalog -> typed model response -> scenario validator -> immutable runtime QA store.
/// Invariant: only a proposal for unchanged request, task revision, and receipt-verified artifact text is persisted with its exact prompt manifest; persistence alone creates no execution receipt.
/// A validator-only test cannot cover provider request mode/role binding, exact approved-criteria/build data in
/// the rendered prompt, artifact text inclusion, provenance persistence, or the worker's decode-to-store handoff. This does not invoke the Project persistence
/// wrapper: that requires a full reviewed lifecycle task, task document and verified clone, approved runtime
/// manifest/recipes/artifact allowlist, exact successful build receipt, and pinned image driver profile; building
/// that fixture here would duplicate the request-preparation integration setup. Freshness is covered at the store
/// boundary below. External dependencies: none; fake harness and temporary filesystem, low setup cost.
#[test]
fn synthesis_worker_validates_typed_response_and_persists_only_current_request() {
    let request = request();
    let task_revision = 6;
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    std::fs::create_dir_all(repo.join("dist")).unwrap();
    std::fs::create_dir_all(repo.join("build")).unwrap();
    let mut main_html = "<main>approved page</main>".to_owned();
    main_html.push_str(&"x".repeat(12 * 1024 - main_html.len()));
    std::fs::write(repo.join("dist/index.html"), main_html).unwrap();
    let mut artifact_paths = vec!["dist/index.html".to_owned()];
    let mut artifact_hashes = std::collections::BTreeMap::new();
    for index in 0..5 {
        let path = format!("build/artifact-{index}.txt");
        let content = "x".repeat(12 * 1024);
        std::fs::write(repo.join(&path), &content).unwrap();
        artifact_hashes.insert(
            path.clone(),
            format!("{:x}", sha2::Sha256::digest(content.as_bytes())),
        );
        artifact_paths.push(path);
    }
    artifact_hashes.insert(
        "dist/index.html".into(),
        format!(
            "{:x}",
            sha2::Sha256::digest(std::fs::read(repo.join("dist/index.html")).unwrap())
        ),
    );
    let source = super::evidence::QaScenarioSourceEvidenceV1::from_prepared(
        &repo,
        &artifact_paths,
        &artifact_hashes,
    )
    .unwrap();
    let test_evidence = crate::runtime_qa::QaFunctionalTestEvidenceV1 {
        task_uid: request.parent_task_uid.clone(),
        complete_diff_hash: request.complete_diff_hash.clone(),
        review_subject_sha256: request.review_subject_sha256.clone(),
        receipt: crate::project_runtime::RuntimeReceiptV1 {
            schema_version: 1,
            receipt_id: uuid::Uuid::new_v4().to_string(),
            operation: crate::project_runtime::RuntimeOperation::Test,
            task_id: request.parent_task_uid.clone(),
            target_id: request.target_id.clone().unwrap(),
            source_sha: request.code_head_sha.clone(),
            recipe_id: None,
            state: crate::project_runtime::RuntimeReceiptState::Passed,
            exit_code: Some(0),
            artifact_hashes: Default::default(),
            prepared_dependency_ids: vec![],
            log_reference: None,
            observed_at_unix_ms: 1,
        },
        approved_dependency_ids: vec![],
        execution_id: uuid::Uuid::new_v4().to_string(),
        approved_recipe_argv_sha256: "d".repeat(64),
        named_results: vec!["test unit::accepts ... ok".into()],
    };
    let expected_receipt_sha256 = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&test_evidence.receipt).unwrap())
    );
    let evidence = source
        .with_functional_test_evidence(&request.code_head_sha, &[test_evidence])
        .unwrap()
        .with_feedback(Some(
            "Open the fixture through the repository chooser".into(),
        ))
        .unwrap();
    let handle = ScenarioSynthesisHandle::start(
        request.clone(),
        task_revision,
        evidence.clone(),
        request.feature_uid.clone(),
        temp.path().to_owned(),
        Box::new(contract::FakeHarness {
            response: response_for(&request),
            expected_request: request.clone(),
            expect_functional_evidence: true,
            expected_receipt_sha256,
            expect_artifact_truncation: true,
        }),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let result = loop {
        if let Some(result) = handle.take_result() {
            break result;
        }
        assert!(Instant::now() < deadline, "synthesis worker did not finish");
        std::thread::sleep(Duration::from_millis(5));
    };
    let (snapshot, proposal) = result.unwrap();
    assert!(
        proposal
            .validate_source_evidence(&super::evidence::test_fixture())
            .is_err()
    );
    let store = crate::runtime_qa::RuntimeQaStore::new(temp.path().join("store"));
    let legacy_dir = temp.path().join("store").join(&request.qa_run_id);
    std::fs::create_dir_all(&legacy_dir).unwrap();
    std::fs::write(
        legacy_dir.join("scenario-proposal.json"),
        b"legacy proposal",
    )
    .unwrap();
    assert!(store.load_scenario_proposal(&request).is_err());
    persist_proposal_if_fresh(
        &store,
        &snapshot,
        &proposal,
        &evidence,
        &request,
        task_revision,
    )
    .unwrap();
    let persisted = store.load_scenario_proposal(&request).unwrap();
    assert_eq!(persisted, proposal);
    assert_eq!(persisted.source_evidence.as_ref(), Some(&evidence));
    assert!(persisted.prompt_manifest.is_some());
    let changed_evidence = super::evidence::test_fixture_with_content("<main>changed</main>");
    assert!(
        proposal
            .validate_source_evidence(&changed_evidence)
            .is_err()
    );
    assert!(store.load_approved_scenarios(&request).is_err());

    let mut changed = request.clone();
    changed.code_head_sha = "b".repeat(40);
    let rejected_store = crate::runtime_qa::RuntimeQaStore::new(temp.path().join("rejected"));
    assert!(
        persist_proposal_if_fresh(
            &rejected_store,
            &snapshot,
            &proposal,
            &evidence,
            &changed,
            task_revision
        )
        .is_err()
    );
    assert!(rejected_store.load_scenario_proposal(&request).is_err());
    assert!(!proposal_file_exists(temp.path(), &request.qa_run_id));
    assert!(
        persist_proposal_if_fresh(
            &rejected_store,
            &snapshot,
            &proposal,
            &evidence,
            &request,
            task_revision + 1
        )
        .is_err()
    );
    assert!(rejected_store.load_scenario_proposal(&request).is_err());
    assert!(!proposal_file_exists(temp.path(), &request.qa_run_id));
}

fn proposal_file_exists(root: &std::path::Path, qa_run_id: &str) -> bool {
    root.join("rejected")
        .join(qa_run_id)
        .join("scenario-proposal-v2.json")
        .exists()
}
