use super::*;
use crate::core::lifecycle::plan_snapshot::PlanReviewObservation;

pub(super) fn next(
    store: &PlanningStore,
    binding: &Binding,
    observed: &[PlanReviewObservation],
) -> anyhow::Result<Option<PlanReviewObservation>> {
    let goal_ref = format!("task_intent:{}#original_goal", binding.key.task_intent);
    let mut pending = Vec::new();
    for path in store.list_record_paths("state/lifecycle_plan_reviews")? {
        let uid = std::path::Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| anyhow::anyhow!("invalid native review identity"))?;
        let Some(snapshot) = plan_snapshot::load_persisted(store, uid)? else {
            continue;
        };
        if snapshot.feature_uid == binding.feature_uid && snapshot.original_goal_ref == goal_ref {
            pending.extend(
                plan_snapshot::review_observations(store, &snapshot)?
                    .into_iter()
                    .filter(|attempt| {
                        !observed
                            .iter()
                            .any(|prior| prior.receipt == attempt.receipt)
                    }),
            );
        }
    }
    pending.sort_by_key(|a| a.recorded_at_ms);
    Ok(pending.into_iter().next())
}
