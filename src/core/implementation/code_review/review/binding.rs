use super::*;

#[derive(Clone, Debug)]
pub(in crate::core::implementation) enum ReviewLifecycleBinding {
    LegacyAbsent {
        report_sha256: String,
    },
    Present {
        planning_item_uid: String,
        lifecycle_task_uid: String,
        revision: u64,
        authorization_sha256: String,
        report_sha256: String,
    },
}

impl ReviewLifecycleBinding {
    pub(super) fn capture(
        planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
        task: Option<&crate::core::lifecycle::TaskRecord>,
        planning_item_uid: &str,
        report: &[u8],
        checklist: Option<&evidence::ValidatedRepairChecklist>,
    ) -> anyhow::Result<Self> {
        let Some(task) = task else {
            return Ok(Self::LegacyAbsent {
                report_sha256: super::super::support::digest(report),
            });
        };
        anyhow::ensure!(
            task.planning_item_uid.as_deref() == Some(planning_item_uid),
            "review preparation lifecycle task belongs to a different planning item"
        );
        let store = planning_store
            .ok_or_else(|| anyhow::anyhow!("review lifecycle binding has no planning store"))?;
        Ok(Self::Present {
            planning_item_uid: planning_item_uid.to_owned(),
            lifecycle_task_uid: task.task_uid.clone(),
            revision: task.revision,
            authorization_sha256: authorization_sha256(
                task,
                checklist,
                consumed_decisions_sha256(store, task)?.as_deref(),
            )?,
            report_sha256: super::super::support::digest(report),
        })
    }

    pub(in crate::core::implementation::code_review) fn validate_current(
        &self,
        planning_store: &crate::artifacts::planning_store::PlanningStore,
        dir: &Path,
        state: &Implementation,
        receipt: &CodeReviewReceiptV1,
    ) -> anyhow::Result<Option<crate::core::lifecycle::TaskRecord>> {
        let planning_item_uid = state.task_uid.as_deref().ok_or_else(|| {
            anyhow::anyhow!("review lifecycle binding has no planning item identity")
        })?;
        let head = state
            .verified_head
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("review lifecycle binding has no verified task head"))?;
        let report = super::author_identity::load_bound_verified_report(
            dir,
            head,
            Some(&ReviewExecutionIdentity {
                execution_id: receipt.author_run_id.clone(),
                session_id: receipt.author_session_id.clone(),
                runtime_qa_screenshot_review: None,
            }),
        )?;
        let report_sha256 = super::super::support::digest(report.as_bytes());
        let store = crate::core::lifecycle::LifecycleStore::new(planning_store);
        let current = store.task_for_planning_item(planning_item_uid)?;
        let current_identity = current.as_ref().map(|task| {
            (
                task.task_uid.as_str(),
                task.planning_item_uid.as_deref(),
                task.revision,
            )
        });
        validate_identity_and_report(self, current_identity, &report_sha256)?;
        match self {
            Self::LegacyAbsent { .. } => Ok(None),
            Self::Present {
                authorization_sha256: expected_authorization,
                ..
            } => {
                let task = current.ok_or_else(|| {
                    anyhow::anyhow!("review lifecycle task disappeared after review preparation")
                })?;
                let checklist = evidence::consumed_repair_checklist(
                    Some(planning_store),
                    Some(&task),
                    Some(planning_item_uid),
                    &receipt.diff_hash,
                )?;
                anyhow::ensure!(
                    authorization_sha256(
                        &task,
                        checklist.as_ref(),
                        consumed_decisions_sha256(planning_store, &task)?.as_deref(),
                    )? == *expected_authorization,
                    "latest consumed corrective authorization or checklist bundle changed after review preparation"
                );
                Ok(Some(task))
            }
        }
    }
}

fn validate_identity_and_report(
    binding: &ReviewLifecycleBinding,
    current: Option<(&str, Option<&str>, u64)>,
    report_sha256: &str,
) -> anyhow::Result<()> {
    match binding {
        ReviewLifecycleBinding::LegacyAbsent {
            report_sha256: expected_report,
        } => {
            anyhow::ensure!(
                current.is_none() && report_sha256 == expected_report,
                "legacy review lifecycle or verified report changed after review preparation"
            );
            Ok(())
        }
        ReviewLifecycleBinding::Present {
            planning_item_uid,
            lifecycle_task_uid,
            revision,
            report_sha256: expected_report,
            ..
        } => {
            let (task_uid, current_planning_uid, current_revision) = current.ok_or_else(|| {
                anyhow::anyhow!("review lifecycle task disappeared after review preparation")
            })?;
            anyhow::ensure!(
                task_uid == lifecycle_task_uid
                    && current_planning_uid == Some(planning_item_uid.as_str())
                    && current_revision == *revision,
                "review lifecycle task identity or revision changed after review preparation"
            );
            anyhow::ensure!(
                report_sha256 == expected_report,
                "verified report changed after review preparation"
            );
            Ok(())
        }
    }
}

fn authorization_sha256(
    task: &crate::core::lifecycle::TaskRecord,
    checklist: Option<&evidence::ValidatedRepairChecklist>,
    consumed_decisions_sha256: Option<&str>,
) -> anyhow::Result<String> {
    let evidence = serde_json::to_vec(&(
        &task.consolidated_repair,
        &task.qa_correction_authorization,
        &task.reviewed_code_subject_sha256,
        &task.reviewed_code_head_sha,
        checklist.map(|checklist| checklist.text.as_str()),
        consumed_decisions_sha256,
    ))?;
    Ok(super::super::support::digest(&evidence))
}

fn consumed_decisions_sha256(
    store: &crate::artifacts::planning_store::PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
) -> anyhow::Result<Option<String>> {
    let Some(authorization) = task
        .consolidated_repair
        .as_ref()
        .filter(|authorization| authorization.consumed)
    else {
        return Ok(None);
    };
    let work = crate::core::planning_work::load(store)?;
    let mut roots = work.iter().filter(|item| {
        item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_uid.as_deref() == Some(item.uid.as_str())
            && item
                .task_decisions
                .iter()
                .any(|decision| decision.decision_uid == authorization.direction_decision_uid)
    });
    let Some(root) = roots.next() else {
        return Ok(None);
    };
    anyhow::ensure!(
        roots.next().is_none(),
        "consumed corrective direction has duplicate owning task intents"
    );
    let decisions = root
        .task_decisions
        .iter()
        .filter(|decision| decision.task_uid == task.task_uid)
        .collect::<Vec<_>>();
    Ok(Some(super::super::support::digest(&serde_json::to_vec(
        &decisions,
    )?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn present() -> ReviewLifecycleBinding {
        ReviewLifecycleBinding::Present {
            planning_item_uid: "planning-1".into(),
            lifecycle_task_uid: "task-1".into(),
            revision: 7,
            authorization_sha256: "a".repeat(64),
            report_sha256: "b".repeat(64),
        }
    }

    #[test]
    fn preparation_binding_accepts_exact_lifecycle_and_report_snapshot() {
        assert!(
            validate_identity_and_report(
                &present(),
                Some(("task-1", Some("planning-1"), 7)),
                &"b".repeat(64),
            )
            .is_ok()
        );
    }

    #[test]
    fn preparation_binding_rejects_stale_revision_and_missing_task() {
        assert!(
            validate_identity_and_report(
                &present(),
                Some(("task-1", Some("planning-1"), 8)),
                &"b".repeat(64),
            )
            .is_err()
        );
        assert!(validate_identity_and_report(&present(), None, &"b".repeat(64)).is_err());
    }

    #[test]
    fn preparation_binding_rejects_verified_report_mismatch() {
        assert!(
            validate_identity_and_report(
                &present(),
                Some(("task-1", Some("planning-1"), 7)),
                &"c".repeat(64),
            )
            .is_err()
        );
    }

    #[test]
    fn legacy_absence_is_distinct_from_a_task_that_appears_later() {
        let legacy = ReviewLifecycleBinding::LegacyAbsent {
            report_sha256: "b".repeat(64),
        };
        assert!(validate_identity_and_report(&legacy, None, &"b".repeat(64)).is_ok());
        assert!(
            validate_identity_and_report(
                &legacy,
                Some(("task-1", Some("planning-1"), 1)),
                &"b".repeat(64),
            )
            .is_err()
        );
    }
}
