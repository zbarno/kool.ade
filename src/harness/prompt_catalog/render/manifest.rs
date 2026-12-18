use super::*;

/// Verify persisted prompt identities, including narrowly supported history.
/// Unknown versions, changed templates, or changed assigned privileges fail closed.
pub fn validate_prompt_manifest(manifest: &PromptManifest) -> Result<PromptRole, String> {
    let role = [
        PromptRole::Manager,
        PromptRole::ManagerV10,
        PromptRole::ManagerV9,
        PromptRole::WorkflowAuthor,
        PromptRole::WorkflowDraft,
        PromptRole::Planner,
        PromptRole::PlannerV7,
        PromptRole::PlannerV8,
        PromptRole::PlannerConversationV6,
        PromptRole::PlannerConversationV7,
        PromptRole::PlanReviewer,
        PromptRole::PlanReviewerV4Historical,
        PromptRole::PlanReviewerV2,
        PromptRole::Decomposer,
        PromptRole::Implementer,
        PromptRole::CodeReviewer,
        PromptRole::CodeReviewerV2,
        PromptRole::CodeReviewerV3,
        PromptRole::CodeReviewerV1,
        PromptRole::RuntimeQaReviewer,
        PromptRole::RuntimeQaReviewerV2,
        PromptRole::RuntimeQaReviewerV3,
        PromptRole::RuntimeQaScenarioSynthesizerV1,
        PromptRole::RuntimeQaScenarioSynthesizer,
        PromptRole::RuntimeQaScenarioSynthesizerV3,
        PromptRole::SpecReconciler,
        PromptRole::SpecReconcilerV2,
        PromptRole::RepairWorker,
        PromptRole::PrPreparer,
        PromptRole::BootstrapConversation,
    ]
    .into_iter()
    .find(|role| role.id() == manifest.role_version)
    .ok_or_else(|| format!("unknown prompt version {}", manifest.role_version))?;

    let assigned_resilient_review = matches!(
        role,
        PromptRole::PlanReviewer | PromptRole::PlanReviewerV4Historical
    ) && manifest.privilege_profile
        == ASSIGNED_PLAN_REVIEW_RESILIENT_PRIVILEGES;
    let expected_system_hash = if assigned_resilient_review {
        let value = format!(
            "{}\nASSIGNED REPOSITORY SOURCE GUIDANCE\n{}",
            role.system().trim_end(),
            ASSIGNED_PLAN_REVIEW_GUIDANCE
        );
        super::digest(&value)
    } else {
        super::digest(role.system())
    };

    if manifest.system_template_sha256 != expected_system_hash
        || manifest.policy_template_sha256 != super::digest(role.policy())
        || manifest.user_template_sha256 != super::digest(role.user())
        || manifest.output_schema_version != role.output_schema_version()
        || !(assigned_resilient_review
            || (role != PromptRole::PlanReviewerV4Historical
                && manifest.privilege_profile == role.privileges())
            || (role == PromptRole::Planner
                && manifest.privilege_profile == ASSIGNED_PLANNER_PRIVILEGES)
            || (role == PromptRole::PlannerV7
                && manifest.privilege_profile == ASSIGNED_PLANNER_V7_PRIVILEGES)
            || (role == PromptRole::PlannerV8
                && manifest.privilege_profile == ASSIGNED_PLANNER_V7_PRIVILEGES)
            || (role == PromptRole::PlanReviewer
                && manifest.privilege_profile == ASSIGNED_PLAN_REVIEW_PRIVILEGES))
    {
        return Err(format!(
            "prompt manifest does not match the current {} schema and templates",
            role.id()
        ));
    }
    Ok(role)
}
