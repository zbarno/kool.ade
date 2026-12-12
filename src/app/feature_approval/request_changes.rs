use super::super::{KooladeApp, Screen};

impl KooladeApp {
    pub(crate) fn request_feature_changes(
        &mut self,
        feature_id: &str,
        candidate_hash: &str,
        purpose: crate::ui::FeatureChangePurpose,
    ) {
        let (work_key, findings) =
            match request_work_key(&self.screen, feature_id, candidate_hash, purpose) {
                Ok(key) => key,
                Err(error) => {
                    self.toasts.warning(error);
                    return;
                }
            };
        if purpose == crate::ui::FeatureChangePurpose::ReviewUnableRecovery {
            let request = format!(
                "[KOOLADE_REVIEW_UNABLE_RECOVERY feature={feature_id} snapshot_hash={candidate_hash}] The operator asked Man.ager to produce a genuinely revised candidate for this feature after independent review could not complete its bounded attempts. The exact currently confirmed feature snapshot is {candidate_hash}. ReviewUnable means the reviewer did not complete its checks; it supplies no findings. Do not invent, imply, or convert review limitations into findings. Inspect this feature's existing goals, requirements, acceptance criteria, and recorded review limitations through the normal feature-scoped planning workflow. Produce a substantively revised feature specification only where the source supports a meaningful improvement; preserve the original goal, avoid cosmetic edits, and explain the change. If no justified revision can be made from available evidence, ask the operator a focused question and do not fabricate a candidate. A revised document is a new candidate and remains unapproved: the application must compute fresh readiness, obtain explicit user confirmation for the exact new snapshot, and run a fresh independent review before any task creation. Do not change, clear, or retry the prior review history, reuse its approval, or bypass any gate. Context recorded for this recovery request: {findings:?}"
            );
            self.start_turn_for_work(
                &request,
                crate::core::workflow::TurnPurpose::Interview,
                Some(feature_id),
                Some(work_key),
            );
            return;
        }
        let Some(findings) = findings else {
            self.start_turn_for_work(
                &format!(
                    "The user requested changes to feature {feature_id}, candidate {candidate_hash}, before independent review. Ask what they want changed on this feature's planning card. Wait for their direction before revising it. Preserve the existing requirements and approval gates."
                ),
                crate::core::workflow::TurnPurpose::Interview,
                Some(feature_id),
                Some(work_key),
            );
            return;
        };
        let request = format!(
            "[KOOLADE_PLAN_REMEDIATION feature={feature_id} snapshot_hash={candidate_hash}] The user requested changes to the current plan candidate for {feature_id} (candidate hash {candidate_hash}). Full persisted independent-review outcome and required plan_remediation identity: {findings}. The Manager must account for every persisted finding exactly once and return typed plan_remediation decisions: RepairPlan for technical or clarity fixes, AskUser when product intent is unclear, PromoteFollowUp for distinct nonblocking scope with a matching follow_up_task offer, or ContestFinding with evidence_refs selected from the persisted reviewer evidence. Ask what specific change the user wants when required, and create the matching board question or follow-up task for those actions. Update the living feature specification only through the normal planning flow. Preserve the original goal and do not treat this candidate as approved; a changed candidate needs explicit confirmation and fresh independent review."
        );
        self.start_turn_for_work(
            &request,
            crate::core::workflow::TurnPurpose::PlanRemediation,
            None,
            Some(work_key),
        );
    }
}

fn request_work_key(
    screen: &Screen,
    feature_id: &str,
    candidate_hash: &str,
    purpose: crate::ui::FeatureChangePurpose,
) -> Result<(String, Option<String>), String> {
    let Screen::Connected(project) = screen else {
        return Err("Connect a project before requesting plan changes.".into());
    };
    if project.active_turn.is_some() {
        return Err("Wait for the current planning reply before requesting plan changes.".into());
    }
    let (_, markdown) = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature_id)
        .ok_or_else(|| format!("Cannot request changes: {feature_id} is no longer active."))?;
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .map_err(|error| format!("Cannot request changes: feature identity is invalid ({error})."))?
        .ok_or_else(|| format!("Cannot request changes: {feature_id} has no feature identity."))?;
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &project.state.planning_store,
        feature_id,
        &identity,
        markdown,
        &crate::core::workflow::feature_contract(markdown),
    )
    .map_err(|error| format!("Cannot request changes: current candidate is invalid ({error})."))?;
    if snapshot.content_hash != candidate_hash {
        return Err(
            "This plan candidate changed. Reopen its confirmation card before requesting changes."
                .into(),
        );
    }
    if purpose == crate::ui::FeatureChangePurpose::ReviewUnableRecovery {
        let exhausted = crate::core::lifecycle::plan_snapshot::review_retry_exhausted(
            &project.state.planning_store,
            &snapshot,
        )
        .map_err(|error| error.to_string())?;
        let confirmed = crate::core::lifecycle::plan_snapshot::has_current_user_confirmation(
            &project.state.planning_store,
            &snapshot,
        )
        .map_err(|error| error.to_string())?;
        if !exhausted || !confirmed {
            return Err("Plan revision recovery is available only after three ReviewUnable attempts on the currently confirmed snapshot.".into());
        }
    }
    let work_key = project
        .planning_work
        .iter()
        .find(|work| {
            work.kind == crate::core::planning_work::WorkKind::Feature
                && work.feature_id.as_deref() == Some(feature_id)
                && work.feature_uid.as_deref() == Some(identity.uid.as_str())
        })
        .map(|work| work.key.clone())
        .ok_or_else(|| {
            String::from(
                "Cannot route this request: the feature's original planning work is unavailable.",
            )
        })?;
    let review_record = crate::core::lifecycle::plan_snapshot::plan_review_verdict(
        &project.state.planning_store,
        &snapshot,
    )
    .map_err(|error| error.to_string())?
    .map(|verdict| {
        let receipt = crate::core::lifecycle::plan_snapshot::plan_review_receipt(
            &project.state.planning_store,
            &snapshot,
        )
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "persisted review verdict has no matching receipt".to_owned())?;
        serde_json::to_string(&serde_json::json!({
            "feature_uid": snapshot.feature_uid,
            "snapshot_uid": snapshot.uid,
            "snapshot_hash": snapshot.content_hash,
            "review_receipt_uid": receipt.receipt_uid,
            "verdict": verdict,
            "evidence_refs": receipt.evidence_refs,
            "subject_hash": receipt.subject_sha256,
        }))
        .map_err(|error| error.to_string())
    })
    .transpose()?;
    Ok((work_key, review_record))
}
