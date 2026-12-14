use super::*;

#[test]
fn request_and_scenario_are_bounded_and_cover_requirements() {
    let request = request();
    let scenario = scenario(&request);
    assert!(validate_scenario_set(&request, std::slice::from_ref(&scenario)).is_ok());

    let mut bad = scenario;
    bad.steps[0].driver_action = QaDriverActionV1::NavigateAllowedUrl {
        url: "https://outside.invalid/".into(),
    };
    assert!(bad.validate(&request).is_err());
}

#[test]
fn fixture_base_transition_requires_the_desktop_bundle_and_exact_commit_ids() {
    let mut request = request();
    let mut scenario = scenario(&request);
    let action = |from: &str| QaDriverActionV1::AdvanceFixtureBase {
        from_commit: from.into(),
        to_commit: "b".repeat(40),
    };
    scenario.steps[0].driver_action = action(&"a".repeat(40));
    request.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    assert!(scenario.validate(&request).is_err());
    request.test_data_fixture_ref = Some("git-bundle-v1:fixture.bundle".into());
    scenario.validate(&request).unwrap();
    for invalid in ["main".to_owned(), "b".repeat(40)] {
        scenario.steps[0].driver_action = action(&invalid);
        assert!(scenario.validate(&request).is_err());
    }
}

#[test]
fn empty_offline_repository_reference_is_desktop_only_and_keeps_bundle_validation() {
    let mut request = request();
    request.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    request.test_data_fixture_ref =
        Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE.into());
    assert!(request.validate().is_ok());
    assert_eq!(
        request.desktop_git_fixture().unwrap(),
        Some(crate::runtime_qa::desktop_git_fixture::DesktopGitFixture::EmptyOffline)
    );

    request.relevant_platforms = vec![QaPlatform::Web];
    assert!(request.validate().is_err());
    request.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    request.test_data_fixture_ref = Some("git-bundle-v1:dist/fixture.bundle".into());
    assert_eq!(
        request.desktop_git_fixture().unwrap(),
        Some(
            crate::runtime_qa::desktop_git_fixture::DesktopGitFixture::Bundle(
                "dist/fixture.bundle"
            )
        )
    );
}

#[test]
fn empty_fixture_request_preserves_reviewed_binding_and_uses_fresh_ids() {
    let mut original = request();
    original.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    let prepared = crate::runtime_qa::desktop_git_fixture::bind_empty_offline_request(
        &original,
        uuid::Uuid::new_v4().hyphenated().to_string(),
        uuid::Uuid::new_v4().hyphenated().to_string(),
    )
    .unwrap();
    assert_ne!(prepared.qa_run_id, original.qa_run_id);
    assert_ne!(prepared.execution_session_id, original.execution_session_id);
    assert_eq!(prepared.parent_task_uid, original.parent_task_uid);
    assert_eq!(prepared.target_id, original.target_id);
    assert_eq!(prepared.code_head_sha, original.code_head_sha);
    assert_eq!(
        prepared.review_subject_sha256,
        original.review_subject_sha256
    );
    assert_eq!(prepared.approved_spec_hash, original.approved_spec_hash);
    assert_eq!(prepared.requirement_ids, original.requirement_ids);
    assert_eq!(prepared.acceptance_criteria, original.acceptance_criteria);
    assert_eq!(prepared.author_run_id, original.author_run_id);
    assert_eq!(prepared.author_session_id, original.author_session_id);
    assert_eq!(original.test_data_fixture_ref, None);
    assert!(
        crate::runtime_qa::desktop_git_fixture::bind_empty_offline_request(
            &prepared,
            uuid::Uuid::new_v4().hyphenated().to_string(),
            uuid::Uuid::new_v4().hyphenated().to_string(),
        )
        .is_err()
    );

    let fresh_run = uuid::Uuid::new_v4().hyphenated().to_string();
    let fresh_session = uuid::Uuid::new_v4().hyphenated().to_string();
    for (run_id, session_id) in [
        (fresh_run.clone(), fresh_run.clone()),
        (original.qa_run_id.clone(), fresh_session.clone()),
        (fresh_run.clone(), original.execution_session_id.clone()),
        (original.execution_session_id.clone(), fresh_session.clone()),
        (fresh_run.clone(), original.qa_run_id.clone()),
        (original.qa_run_id.clone(), fresh_session.clone()),
        (
            original.execution_session_id.clone(),
            original.qa_run_id.clone(),
        ),
    ] {
        assert!(
            crate::runtime_qa::desktop_git_fixture::bind_empty_offline_request(
                &original, run_id, session_id
            )
            .is_err()
        );
    }
}

fn browser_binding() -> QaPreviewRelayBindingV1 {
    let uid = || uuid::Uuid::new_v4().hyphenated().to_string();
    QaPreviewRelayBindingV1 {
        schema_version: 1,
        qa_run_id: uid(),
        task_uid: uid(),
        task_execution_id: uid(),
        task_container_id: "a".repeat(64),
        relay_container_id: "b".repeat(64),
        relay_token: "0123456789abcdef".repeat(4),
        browser_container_id: Some("c".repeat(64)),
        task_network_id: "d".repeat(64),
        relay_browser_network_id: "e".repeat(64),
        target_preview_port: 3000,
        relay_port: 8080,
        preview_origin: "http://qa-preview:8080".into(),
        task_build_sha: "b".repeat(64),
        approved_spec_hash: "c".repeat(64),
        startup_recipe_id: "preview-start-v1".into(),
        startup_recipe_sha256: request().startup_recipe_sha256,
        internal_networks_only: true,
        published_ports: false,
        recorded_at_unix_ms: 1,
    }
}

#[test]
fn browser_preview_requests_are_locked_to_one_internal_task_relay_origin() {
    let binding = browser_binding();
    assert!(binding.validate().is_ok());
    assert!(
        binding
            .validate_request_url("http://qa-preview:8080/settings?tab=general")
            .is_ok()
    );
    assert!(
        binding
            .validate_request_url("ws://qa-preview:8080/live")
            .is_ok()
    );
    for blocked in [
        "http://qa-preview:8081/",
        "http://localhost:8080/",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1:8080/",
        "https://qa-preview:8080/",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "http://user@qa-preview:8080/",
    ] {
        assert!(binding.validate_request_url(blocked).is_err(), "{blocked}");
    }

    let mut escaped = binding;
    escaped.published_ports = true;
    assert!(escaped.validate().is_err());
    assert!(pinned_browser_qa_image("arm64").is_err());
    let lock = ImageLock::bundled().unwrap();
    let variant = &lock.profiles["browser_qa"][0];
    let selection = pinned_browser_qa_image("amd64");
    if variant.runtime_enabled {
        assert_eq!(selection.unwrap().reference, variant.reference);
    } else {
        assert!(selection.is_err());
    }
}

#[test]
fn desktop_paint_wait_needs_a_bounded_interval_and_a_visual_checkpoint() {
    let mut request = super::request();
    request.relevant_platforms = vec![crate::runtime_qa::QaPlatform::LinuxDesktop];
    let mut scenario = super::scenario(&request);
    let step = |milliseconds, screenshot_checkpoint, expected_state: Option<&str>| {
        crate::runtime_qa::QaScenarioStepV1 {
            driver_action: crate::runtime_qa::QaDriverActionV1::WaitForPaint {
                window_id: "active".into(),
                milliseconds,
            },
            expected_state: expected_state.map(str::to_owned),
            screenshot_checkpoint,
        }
    };
    scenario.steps = vec![step(1, true, None)];
    assert!(scenario.validate(&request).is_ok());
    for invalid in [
        step(0, true, None),
        step(10_001, true, None),
        step(1, false, None),
        step(1, true, Some("ready")),
    ] {
        scenario.steps = vec![invalid];
        assert!(scenario.validate(&request).is_err());
    }
    scenario.steps = vec![step(10_000, true, None)];
    assert!(scenario.validate(&request).is_ok());
    request.relevant_platforms = vec![crate::runtime_qa::QaPlatform::Web];
    assert!(scenario.validate(&request).is_err());
}
