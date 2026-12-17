use crate::harness::{AiHarness, PlanningRequest};

mod unavailable;
pub(super) use unavailable::UnavailableHarness;

mod contained_lane;
mod contained_worker;
mod implementation_qa;
mod routed;
pub(super) use contained_worker::ContainedWorkerHarness;
pub(super) use implementation_qa::ImplementationQaHarness;

pub(super) struct RoutedHarness {
    pub(super) inner: Box<dyn AiHarness>,
    pub(super) harness_id: String,
    pub(super) model: Option<String>,
    pub(super) provenance: std::sync::RwLock<crate::harness::HarnessRouteProvenance>,
    /// Trusted project/task assignment snapshots captured during app route
    /// selection. They stay fixed for this assignment and are revalidated
    /// against current provider settings and proof before refreshed dispatch.
    pub(super) project_routes:
        std::collections::BTreeMap<String, crate::persistence::harness_settings::WorkRoute>,
    pub(super) task_routes:
        std::collections::BTreeMap<String, crate::persistence::harness_settings::WorkRoute>,
    /// Production constructors revalidate the captured source against current settings.
    pub(super) validate_current_route: bool,
}

impl RoutedHarness {
    pub(super) fn provenance(&self) -> crate::harness::HarnessRouteProvenance {
        self.provenance
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(super) fn replace_provenance(&self, provenance: crate::harness::HarnessRouteProvenance) {
        *self
            .provenance
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = provenance;
    }
}

impl AiHarness for RoutedHarness {
    fn capability_refresh_binding(&self) -> Option<crate::harness::CapabilityRefreshBindingV1> {
        let provenance = self.provenance();
        Some(crate::harness::CapabilityRefreshBindingV1 {
            provider_id: provenance.provider_id.clone(),
            role: provenance.role,
            work_category: provenance.work_category.clone()?,
            selected_model: provenance.selected_model.clone()?,
            requested_model: provenance.requested_model.clone(),
            observed_at_unix_ms: crate::persistence::harness_settings::current_unix_ms(),
        })
    }

    fn capability_refresh_binding_for_category(
        &self,
        category: &str,
    ) -> Option<crate::harness::CapabilityRefreshBindingV1> {
        (self.provenance().work_category.as_deref() == Some(category))
            .then(|| self.capability_refresh_binding())
            .flatten()
    }

    fn capability_refresh_proof(&self) -> Option<crate::harness::CapabilityRefreshProofV1> {
        self.provenance().capability_refresh_proof()
    }

    fn capability_refresh_proof_for_category(
        &self,
        category: &str,
    ) -> Option<crate::harness::CapabilityRefreshProofV1> {
        (self.provenance().work_category.as_deref() == Some(category))
            .then(|| self.capability_refresh_proof())
            .flatten()
    }

    fn supports_context_retrieval(&self) -> bool {
        self.inner.supports_context_retrieval()
    }

    fn route_provenance(
        &self,
        _request: &PlanningRequest,
    ) -> Option<crate::harness::HarnessRouteProvenance> {
        Some(self.provenance())
    }
    fn label(&self) -> String {
        format!(
            "{} / {}",
            self.inner.label(),
            self.model.as_deref().map(str::to_owned).unwrap_or_else(|| {
                format!("CLI default (model not reported for {})", self.harness_id)
            })
        )
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        self.inner.check_available()
    }

    fn execute(
        &self,
        request: &PlanningRequest,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        let started = std::time::Instant::now();
        self.ensure_mediated_implementation(request)?;
        let dispatch = Self::request_with_remaining_timeout(request, started)?;
        self.inner
            .execute_with_model(&dispatch, self.model.as_deref())
            .map_err(|error| self.normalize_failure(request, error))
    }

    fn execute_with_model(
        &self,
        request: &PlanningRequest,
        model: Option<&str>,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        let started = std::time::Instant::now();
        self.ensure_mediated_implementation(request)?;
        let dispatch = Self::request_with_remaining_timeout(request, started)?;
        self.inner
            .execute_with_model(&dispatch, model.or(self.model.as_deref()))
            .map_err(|error| self.normalize_failure(request, error))
    }

    fn execute_review(
        &self,
        request: &PlanningRequest,
        identity: &crate::harness::ReviewExecutionIdentity,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        let mut request = request.clone();
        request.review_identity = Some(identity.clone());
        let started = std::time::Instant::now();
        crate::harness::require_application_implementation_boundary(&self.harness_id, &request)?;
        self.validate_capability_evidence_since(&request, started)?;
        request = Self::request_with_remaining_timeout(&request, started)?;
        self.inner
            .execute_with_model(&request, self.model.as_deref())
            .map_err(|error| self.normalize_failure(&request, error))
    }

    fn plan_retrieval(
        &self,
        request: &PlanningRequest,
    ) -> Result<Option<crate::harness::RetrievalPlan>, crate::error::AppError> {
        let started = std::time::Instant::now();
        if let Some(reason) = crate::harness::execution_security::profile_block_reason(
            &self.harness_id,
            request.mode.profile(),
        ) {
            return Err(crate::error::AppError::Other(reason.into()));
        }
        self.validate_capability_evidence_since(request, started)?;
        let dispatch = Self::request_with_remaining_timeout(request, started)?;
        self.inner
            .plan_retrieval_with_model(&dispatch, self.model.as_deref())
            .map_err(|error| self.normalize_failure(request, error))
    }
}
