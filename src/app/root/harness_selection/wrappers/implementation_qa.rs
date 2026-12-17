use crate::harness::{AiHarness, PlanningRequest};

pub(crate) struct ImplementationQaHarness {
    pub(crate) implementation: Box<dyn AiHarness>,
    pub(crate) qa: Box<dyn AiHarness>,
    pub(crate) repair: Option<Box<dyn AiHarness>>,
}

impl AiHarness for ImplementationQaHarness {
    fn capability_refresh_binding(&self) -> Option<crate::harness::CapabilityRefreshBindingV1> {
        self.implementation.capability_refresh_binding()
    }

    fn capability_refresh_proof(&self) -> Option<crate::harness::CapabilityRefreshProofV1> {
        self.implementation.capability_refresh_proof()
    }

    fn route_blocker(&self) -> Option<String> {
        self.implementation.route_blocker()
    }

    fn supports_context_retrieval(&self) -> bool {
        self.implementation.supports_context_retrieval()
    }

    fn route_provenance(
        &self,
        request: &PlanningRequest,
    ) -> Option<crate::harness::HarnessRouteProvenance> {
        if matches!(
            request.telemetry_phase.as_deref(),
            Some("qa_verification" | "independent_code_review")
        ) {
            self.qa.route_provenance(request)
        } else if request.telemetry_phase.as_deref() == Some("repair") {
            self.repair
                .as_deref()
                .unwrap_or(self.implementation.as_ref())
                .route_provenance(request)
        } else {
            self.implementation.route_provenance(request)
        }
    }
    fn label(&self) -> String {
        format!("{} · QA: {}", self.implementation.label(), self.qa.label())
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        let implementation = self.implementation.check_available()?;
        self.qa.check_available()?;
        if let Some(repair) = &self.repair {
            repair.check_available()?;
        }
        Ok(implementation)
    }

    fn execute(
        &self,
        request: &PlanningRequest,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        if matches!(
            request.telemetry_phase.as_deref(),
            Some("qa_verification" | "runtime_qa_scenario_synthesis" | "independent_code_review")
        ) {
            let mut read_only = request.clone();
            read_only.mode = crate::harness::ExecutionMode::ReadOnlyAnalysis;
            self.qa.execute(&read_only)
        } else if request.telemetry_phase.as_deref() == Some("repair") {
            self.repair
                .as_deref()
                .unwrap_or(self.implementation.as_ref())
                .execute(request)
        } else {
            self.implementation.execute(request)
        }
    }

    fn execute_with_model(
        &self,
        request: &PlanningRequest,
        model: Option<&str>,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        if matches!(
            request.telemetry_phase.as_deref(),
            Some("qa_verification" | "independent_code_review")
        ) {
            let mut read_only = request.clone();
            read_only.mode = crate::harness::ExecutionMode::ReadOnlyAnalysis;
            self.qa.execute_with_model(&read_only, model)
        } else if request.telemetry_phase.as_deref() == Some("repair") {
            self.repair
                .as_deref()
                .unwrap_or(self.implementation.as_ref())
                .execute_with_model(request, model)
        } else {
            self.implementation.execute_with_model(request, model)
        }
    }

    fn plan_retrieval(
        &self,
        request: &PlanningRequest,
    ) -> Result<Option<crate::harness::RetrievalPlan>, crate::error::AppError> {
        self.implementation.plan_retrieval(request)
    }

    fn plan_retrieval_with_model(
        &self,
        request: &PlanningRequest,
        model: Option<&str>,
    ) -> Result<Option<crate::harness::RetrievalPlan>, crate::error::AppError> {
        self.implementation
            .plan_retrieval_with_model(request, model)
    }

    fn execute_review(
        &self,
        request: &PlanningRequest,
        identity: &crate::harness::ReviewExecutionIdentity,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        if request.telemetry_phase.as_deref() != Some("independent_code_review")
            || request.prompt_manifest.as_ref().is_none_or(|manifest| {
                crate::harness::prompt_catalog::validate_prompt_manifest(manifest)
                    != Ok(crate::harness::prompt_catalog::PromptRole::CodeReviewer)
            })
        {
            return Err(crate::error::AppError::HarnessFailed {
                reason: "Code-review dispatch did not match the configured CodeReviewer role"
                    .into(),
                stderr_tail: String::new(),
            });
        }
        let mut review_request = request.clone();
        review_request.review_identity = Some(identity.clone());
        crate::harness::validate_review_invocation(&review_request)?;
        self.qa.execute_review(&review_request, identity)
    }

    fn capability_refresh_binding_for_category(
        &self,
        category: &str,
    ) -> Option<crate::harness::CapabilityRefreshBindingV1> {
        let selected = match category {
            crate::persistence::harness_settings::QA => self.qa.as_ref(),
            crate::persistence::harness_settings::IMPLEMENTATION => self.implementation.as_ref(),
            crate::persistence::harness_settings::REPAIR => self
                .repair
                .as_deref()
                .unwrap_or(self.implementation.as_ref()),
            _ => return None,
        };
        selected.capability_refresh_binding_for_category(category)
    }

    fn capability_refresh_proof_for_category(
        &self,
        category: &str,
    ) -> Option<crate::harness::CapabilityRefreshProofV1> {
        let selected = match category {
            crate::persistence::harness_settings::QA => self.qa.as_ref(),
            crate::persistence::harness_settings::IMPLEMENTATION => self.implementation.as_ref(),
            crate::persistence::harness_settings::REPAIR => self
                .repair
                .as_deref()
                .unwrap_or(self.implementation.as_ref()),
            _ => return None,
        };
        selected.capability_refresh_proof_for_category(category)
    }
}
