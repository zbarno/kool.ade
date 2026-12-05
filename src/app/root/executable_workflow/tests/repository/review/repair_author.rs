//! Exercise repair across the provider, rootless DSL compiler, controller contract
//! and private definition store. A validator test alone cannot prove the next
//! provider call sees the diagnostic before activation. Adds one local compiler
//! invocation to the existing native Feature fixture, with synthetic author output.
use super::*;

pub(super) struct OmitQaOnce {
    pub calls: Arc<AtomicUsize>,
    pub store: crate::artifacts::planning_store::PlanningStore,
    pub key: DefinitionKey,
}

impl AiHarness for OmitQaOnce {
    fn label(&self) -> String {
        "fixture implementation workflow author".into()
    }
    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }
    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        let mut outcome = Author(self.calls.clone()).execute(request)?;
        match self.calls.load(Ordering::SeqCst) {
            1 => {
                let mut reply: serde_json::Value =
                    serde_json::from_str(&outcome.final_text).unwrap();
                let source = reply["source"].as_str().unwrap();
                let (before_qa, rest) = source.split_once("qa = w.activity(").unwrap();
                let (_, after_qa) = rest.split_once("reconciliation = w.activity(").unwrap();
                let invalid = format!("{before_qa}reconciliation = w.activity({after_qa}")
                    .replace("qa.output(", "review.output(")
                    .replace("depends_on=[qa]", "depends_on=[review]");
                assert!(!invalid.contains("qa.execute_required"));
                reply["source"] = invalid.into();
                outcome.final_text = reply.to_string();
            }
            2 => {
                assert!(request.prompt_body.contains("missing_required_qa"));
                assert!(
                    request
                        .prompt_body
                        .contains("Add the qa.execute_required activity")
                );
                assert!(matches!(StoredDefinition::load(&self.store, self.key),
                    Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::NotFound));
            }
            _ => panic!("unexpected implementation author retry"),
        }
        Ok(outcome)
    }
}
