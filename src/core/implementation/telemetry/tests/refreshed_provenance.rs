use super::*;
use crate::harness::{AiHarness, HarnessOutcome, LiveProgress, PlanningRequest};
use std::{
    env,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

struct RestoreHome(Option<std::ffi::OsString>);

impl Drop for RestoreHome {
    fn drop(&mut self) {
        match self.0.take() {
            Some(value) => unsafe { env::set_var("KOOLADE_HOME", value) },
            None => unsafe { env::remove_var("KOOLADE_HOME") },
        }
    }
}

fn request(progress_tx: mpsc::Sender<LiveProgress>) -> PlanningRequest {
    PlanningRequest {
        investigation_authorization: None,
        prompt_manifest: None,
        mode: crate::harness::ExecutionMode::Implementation,
        task_id: None,
        execution_workspace: None,
        destination_sha: None,
        authorization_verifier: None,
        reasoning_level: "medium".into(),
        telemetry_phase: None,
        repo_root: env::temp_dir(),
        runtime_config_source: None,
        prompt_body: "synthetic task".into(),
        system_instructions: String::new(),
        timeout: Duration::from_secs(3),
        progress_tx,
        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    }
}

struct RefreshingRouteHarness(Arc<Mutex<crate::harness::HarnessRouteProvenance>>);

impl AiHarness for RefreshingRouteHarness {
    fn label(&self) -> String {
        "synthetic refreshed route".into()
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok("1.0.0".into())
    }

    fn route_provenance(
        &self,
        _: &PlanningRequest,
    ) -> Option<crate::harness::HarnessRouteProvenance> {
        Some(self.0.lock().unwrap().clone())
    }

    fn execute(&self, _: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        let mut provenance = self.0.lock().unwrap();
        provenance.capability_probe_id = Some("fresh-synthetic-probe".into());
        provenance.capability_generation = Some(8);
        Ok(HarnessOutcome {
            final_text: "completed".into(),
            envelope: None,
            stderr_tail: String::new(),
        })
    }
}

/// Production boundary: telemetry persists the route after provider dispatch.
/// Invariant: a proof refreshed during dispatch is the one recorded with the
/// provider invocation. Testing only the harness getter cannot prove the
/// persisted receipt uses the updated evidence. Dependencies: temporary local
/// telemetry storage; no external services. Setup cost: low.
#[test]
fn invocation_receipt_records_provenance_refreshed_during_dispatch() {
    let _lock = crate::test_support::lock_process_environment();
    let home = env::temp_dir().join(format!("koolade_impl_telemetry_{}", uuid::Uuid::new_v4()));
    let _restore = RestoreHome(env::var_os("KOOLADE_HOME"));
    unsafe { env::set_var("KOOLADE_HOME", &home) };
    let root = home.join("synthetic-repo");
    std::fs::create_dir_all(&root).unwrap();
    let route = Arc::new(Mutex::new(crate::harness::HarnessRouteProvenance {
        provider_id: "codex".into(),
        role: crate::execution::contract::HarnessRole::Implementer,
        work_category: Some("implementation".into()),
        selected_model: Some("synthetic-model".into()),
        requested_model: Some("synthetic-model".into()),
        capability_probe_id: Some("stale-synthetic-probe".into()),
        capability_generation: Some(7),
        authentication_mode: Some(
            crate::execution::contract::AuthenticationModeV1::ProviderProfile,
        ),
        profile_evidence_id: Some("synthetic-profile".into()),
        cli_version: Some("1.0.0".into()),
        capability_expires_at_unix_ms: Some(0),
    }));
    let harness = RefreshingRouteHarness(route);
    let capture = CaptureHarness::new(&harness, &root, &root, "synthetic task", None, None);
    let (progress, _updates) = mpsc::channel();

    assert!(capture.execute(&request(progress)).is_ok());
    let slug = crate::persistence::project_slug(&root.canonicalize().unwrap());
    let (records, skipped) = crate::persistence::telemetry::load(&slug);
    assert_eq!(skipped, 0);
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].capability_probe_id.as_deref(),
        Some("fresh-synthetic-probe")
    );
    assert_eq!(records[0].capability_generation, Some(8));
    assert_eq!(records[0].model.as_deref(), Some("synthetic-model"));
}
