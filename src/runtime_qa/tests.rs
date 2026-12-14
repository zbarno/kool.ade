use super::*;
use crate::execution::docker::images::ImageLock;

mod browser_driver;
#[path = "tests/contracts.rs"]
mod contract_tests;
#[path = "tests/dependency_cache_arch.rs"]
mod dependency_cache_arch;
mod evidence;
mod polyglot_recipe_path;
mod scenario_approval;
mod stack_matrix;
mod target;

fn request() -> QaRunRequestV1 {
    let uid = || uuid::Uuid::new_v4().hyphenated().to_string();
    let sha = || "a".repeat(64);
    QaRunRequestV1 {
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
        code_head_sha: sha(),
        build_artifact_sha256: sha(),
        complete_diff_hash: sha(),
        review_subject_sha256: sha(),
        approved_spec_hash: sha(),
        requirement_ids: vec!["REQ-1".into()],
        acceptance_criteria: vec!["The main view renders".into()],
        relevant_platforms: vec![QaPlatform::Web],
        startup_recipe_ref: "recipe:approved-web".into(),
        startup_recipe_sha256: "e".repeat(64),
        execution_session_id: uid(),
        driver_profile_version: "web-driver/v1".into(),
        test_data_fixture_ref: None,
        dependency_cache_refs: Vec::new(),
        bounded_limits: QaBoundedLimitsV1 {
            max_scenarios: 8,
            max_actions_per_scenario: 16,
            max_total_actions: 64,
            timeout_seconds: 120,
            max_evidence_bytes: 1024 * 1024,
            max_screenshots: 16,
        },
        author_run_id: uid(),
        author_session_id: uid(),
    }
}

fn scenario(request: &QaRunRequestV1) -> QaScenarioV1 {
    QaScenarioV1 {
        schema_version: 1,
        id: uuid::Uuid::new_v4().hyphenated().to_string(),
        requirement_ids: vec![request.requirement_ids[0].clone()],
        preconditions: vec![],
        steps: vec![QaScenarioStepV1 {
            driver_action: QaDriverActionV1::NavigateAllowedUrl {
                url: "http://qa-service/".into(),
            },
            expected_state: Some("home view visible".into()),
            screenshot_checkpoint: true,
        }],
        expected_results: vec!["Main view is visible".into()],
        negative_paths: vec![],
        visual_expectations: vec![],
        redaction_regions: vec![],
        priority: 1,
    }
}

#[test]
fn scenario_sets_must_cover_every_approved_requirement() {
    let mut request = request();
    request.requirement_ids.push("REQ-2".into());
    assert!(validate_scenario_set(&request, &[scenario(&request)]).is_err());
}

#[test]
fn empty_and_excess_scenario_sets_have_distinct_actionable_errors() {
    let request = request();
    assert_eq!(
        validate_scenario_set(&request, &[]).unwrap_err(),
        "runtime QA synthesis returned no scenarios"
    );
    let scenarios = (0..=request.bounded_limits.max_scenarios)
        .map(|_| scenario(&request))
        .collect::<Vec<_>>();
    assert_eq!(
        validate_scenario_set(&request, &scenarios).unwrap_err(),
        "runtime QA scenario count exceeds the request bounds"
    );
}

#[test]
fn invalid_assessment_cannot_claim_unsupported_without_evidence() {
    let request = request();
    let assessment = QaApplicabilityAssessmentV1 {
        schema_version: 1,
        task_uid: request.parent_task_uid,
        target_id: "service-api".into(),
        app_surface: crate::project_runtime::AppSurface::UnsupportedTarget,
        code_sha: request.code_head_sha,
        approved_spec_hash: request.approved_spec_hash,
        applicability: QaApplicability::Unsupported,
        reason: "No supported driver is available".into(),
        evidence_refs: vec![],
        reviewer_execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        reviewer_session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        approved_by: uuid::Uuid::new_v4().hyphenated().to_string(),
        manager_session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        recorded_at_unix_ms: 1,
    };
    assert!(assessment.validate().is_err());
}

#[test]
fn applicability_is_durable_exact_subject_bound_and_not_a_completed_run() {
    let request = request();
    let assessment = QaApplicabilityAssessmentV1 {
        schema_version: 1,
        task_uid: request.parent_task_uid.clone(),
        target_id: "service-api".into(),
        app_surface: crate::project_runtime::AppSurface::UnsupportedTarget,
        code_sha: request.code_head_sha.clone(),
        approved_spec_hash: request.approved_spec_hash.clone(),
        applicability: QaApplicability::Unsupported,
        reason: "No approved target recipe supports this application surface".into(),
        evidence_refs: vec![
            "target:service-api".into(),
            "capability-manifest:target-1".into(),
        ],
        reviewer_execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        reviewer_session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        approved_by: uuid::Uuid::new_v4().hyphenated().to_string(),
        manager_session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        recorded_at_unix_ms: 1,
    };
    let directory = tempfile::tempdir().unwrap();
    let store = RuntimeQaStore::new(directory.path());

    store.save_applicability(&request, &assessment).unwrap();
    assert_eq!(
        store.load_applicability(&request.qa_run_id).unwrap(),
        assessment
    );
    assert!(store.load_run(&request.qa_run_id).is_err());

    let mut stale = assessment;
    stale.code_sha = "b".repeat(64);
    assert!(store.save_applicability(&request, &stale).is_err());
}

fn desktop_probe() -> LinuxDesktopProbeV1 {
    let uid = || uuid::Uuid::new_v4().hyphenated().to_string();
    let qa_run_id = uid();
    LinuxDesktopProbeV1 {
        schema_version: 1,
        qa_run_id: qa_run_id.clone(),
        task_uid: uid(),
        image_digest: "a".repeat(64),
        artifact_sha256: "b".repeat(64),
        executable_sha256: "b".repeat(64),
        display_width: 1440,
        display_height: 900,
        dpi: 96,
        private_xvfb_ready: true,
        llvmpipe_ready: true,
        input_driver_ready: true,
        screenshot_capture_ready: true,
        isolated_home_ready: true,
        process_scope_ready: true,
        host_display_mounted: false,
        host_wayland_mounted: false,
        host_dbus_mounted: false,
        host_xauthority_mounted: false,
        host_input_mounted: false,
        host_gpu_mounted: false,
        host_audio_mounted: false,
        evidence_refs: vec![
            format!("qa-evidence/{qa_run_id}/image.json"),
            format!("qa-evidence/{qa_run_id}/display.json"),
            format!("qa-evidence/{qa_run_id}/isolation.json"),
        ],
        recorded_at_unix_ms: 1,
    }
}

#[test]
fn desktop_capability_fails_closed_without_private_display_and_rejects_host_access() {
    let mut probe = desktop_probe();
    probe.private_xvfb_ready = false;
    let LinuxDesktopCapabilityV1::Unsupported { missing, .. } = probe.assess().unwrap() else {
        panic!("desktop QA without a private display must be unavailable");
    };
    let lock = ImageLock::bundled().unwrap();
    assert!(missing.iter().any(|item| item == "private Xvfb display"));
    assert_eq!(
        missing
            .iter()
            .any(|item| item.contains("approved Linux desktop QA image")),
        !lock.profiles["desktop_qa"][0].runtime_enabled
    );

    probe.private_xvfb_ready = true;
    probe.host_display_mounted = true;
    assert!(
        probe
            .assess()
            .unwrap_err()
            .contains("cannot expose host display")
    );
}

#[test]
fn desktop_capability_fails_closed_without_llvmpipe_renderer() {
    let mut probe = desktop_probe();
    probe.llvmpipe_ready = false;

    assert!(matches!(
        probe.assess().unwrap(),
        LinuxDesktopCapabilityV1::Unsupported { missing, .. }
            if missing.iter().any(|item| item == "Mesa llvmpipe software renderer")
    ));
}

#[test]
fn desktop_actions_are_limited_to_current_windows_and_display_geometry() {
    let window_id = "window-1".to_owned();
    let session = LinuxDesktopSessionV1 {
        qa_run_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        display_width: 1024,
        display_height: 768,
        windows: vec![LinuxDesktopWindowV1 {
            window_id: window_id.clone(),
            x: 0,
            y: 0,
            width: 1024,
            height: 768,
        }],
    };
    assert!(
        session
            .validate_action(&QaDriverActionV1::Click {
                window_id: window_id.clone(),
                x: 1023,
                y: 767,
            })
            .is_ok()
    );
    assert!(
        session
            .validate_action(&QaDriverActionV1::Click {
                window_id,
                x: 1024,
                y: 400,
            })
            .is_err()
    );
    assert!(
        session
            .validate_action(&QaDriverActionV1::NavigateAllowedUrl {
                url: "http://qa-service/".into(),
            })
            .is_err()
    );
}
