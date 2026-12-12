//! Reduce step of the canonical plan-confirmation card: recomputes each
//! feature's card from authoritative lifecycle evidence only.

use super::*;
use crate::core::lifecycle::plan_snapshot;
use sha2::{Digest, Sha256};

const UNPARSEABLE_REVISION: &str = "unreadable";

pub(super) fn reconcile_feature(
    state: &PlannerState,
    feature_id: &str,
    body: &str,
    work: &mut Vec<Work>,
    report: &mut PlanConfirmationReport,
    excluded_keys: &BTreeSet<String>,
) -> anyhow::Result<()> {
    let Some(meta) = crate::domain::ChangeMetadata::from_markdown(body)
        .ok()
        .flatten()
    else {
        return Ok(()); // Not a durable change yet; nothing to anchor.
    };
    if !matches!(
        meta.status,
        crate::domain::ChangeStatus::Draft | crate::domain::ChangeStatus::Ready
    ) {
        return Ok(()); // Implementing/Implemented/Abandoned: gate is past.
    }
    let roots = intent_roots(work, &meta.uid)
        .into_iter()
        .map(|root| (root.uid.clone(), root.task_intent_cycle_uid.clone()))
        .collect::<Vec<_>>();
    if roots.len() > 1 {
        if !work.iter().any(|item| {
            item.kind == WorkKind::PlanConfirmation
                && item.feature_uid.as_deref() == Some(meta.uid.as_str())
        }) {
            // Keep this ambiguous state visibly unresolved, but do not invent
            // a canonical root merely to manufacture a recovery card.
            return Ok(());
        }
        return records::block_ambiguous_ownership(work, &meta.uid, &roots, excluded_keys, report);
    }
    let Some(anchor) = roots.first().and_then(|(uid, cycle)| {
        work.iter()
            .find(|root| root.uid == *uid)
            .map(|root| RootAnchor {
                uid: uid.clone(),
                task_intent_uid: root
                    .task_intent_root_uid()
                    .map(str::to_owned)
                    .unwrap_or_else(|| meta.uid.clone()),
                cycle: cycle.clone(),
            })
    }) else {
        return Ok(()); // Legacy feature without a TaskIntent: old UI path.
    };
    let feature_title = body
        .lines()
        .next()
        .unwrap_or(feature_id)
        .trim_start_matches('#')
        .trim()
        .to_owned();
    let document_path = crate::core::published_specs::feature_document_path(&meta.uid);
    let published = state
        .published_feature_hashes
        .get(&document_path)
        .is_some_and(|hash| hash == &sha256_of(body));

    let (snapshot, ready, cause, blockers) = match build_snapshot(state, feature_id, body) {
        Ok(snapshot) => match plan_snapshot::current_readiness(&state.planning_store, &snapshot) {
            Ok(()) if !meta.status.approval_eligible() => {
                let (cause, reason) = if state
                    .items
                    .iter()
                    .any(|item| item.feature_id.as_deref() == Some(feature_id))
                {
                    (
                        PlanNotReadyCause::OpenFeatureQuestions,
                        "Resolve the remaining feature questions before confirming this plan.",
                    )
                } else {
                    (
                        PlanNotReadyCause::InterviewNeeded,
                        "The assessment passed. Man.ager must reconcile the feature brief before confirmation.",
                    )
                };
                (Some(snapshot), false, Some(cause), vec![reason.into()])
            }
            Ok(()) => (Some(snapshot), true, None, Vec::new()),
            Err(message) => (
                Some(snapshot),
                false,
                Some(classify_not_ready(&message)),
                vec![message],
            ),
        },
        Err(reason) => (
            None,
            false,
            Some(PlanNotReadyCause::MalformedDocument),
            vec![format!(
                "The plan could not be prepared for review. {reason}"
            )],
        ),
    };
    let hash = snapshot
        .as_ref()
        .map(|snapshot| snapshot.content_hash.clone())
        .unwrap_or_else(|| sha256_of(body));
    let spec_revision = snapshot
        .as_ref()
        .map(|snapshot| snapshot.spec_revision.clone())
        .unwrap_or_else(|| UNPARSEABLE_REVISION.to_owned());

    let confirmed = snapshot
        .as_ref()
        .map(|snapshot| {
            plan_snapshot::has_current_user_confirmation(&state.planning_store, snapshot)
                .unwrap_or(false)
        })
        .unwrap_or(false);
    let review_verdict = snapshot.as_ref().and_then(|snapshot| {
        plan_snapshot::plan_review_verdict(&state.planning_store, snapshot)
            .ok()
            .flatten()
    });
    let review_failed = review_verdict.as_ref().is_some_and(|verdict| !verdict.pass);
    let review_unable = review_verdict.as_ref().is_some_and(|verdict| {
        verdict.outcome == Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable)
    });
    let incomplete_review_retry = snapshot
        .as_ref()
        .filter(|_| review_unable)
        .map(|snapshot| plan_snapshot::review_retry_available(&state.planning_store, snapshot))
        .transpose()?;
    let approved =
        crate::core::workflow::feature_approved(&state.planning_store, &state.workflow, feature_id);

    // Keeper preference is a total order: current-hash match, then freshest
    // evaluation, then smallest key (see `beats_candidate`).
    let candidates: Vec<usize> = work
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.kind == WorkKind::PlanConfirmation
                && item.feature_uid.as_deref() == Some(meta.uid.as_str())
        })
        .map(|(index, _)| index)
        .collect();
    let mut keeper_choice: Option<usize> = None;
    for cand in &candidates {
        if let Some(current) = keeper_choice {
            if beats_candidate(work, *cand, current, &hash) {
                keeper_choice = Some(*cand);
            }
        } else {
            keeper_choice = Some(*cand);
        }
    }
    let Some(keeper) = keeper_choice else {
        return records::create_record(
            work,
            &anchor,
            &meta,
            feature_id,
            &feature_title,
            published,
            ready,
            cause,
            blockers,
            &hash,
            &spec_revision,
            report,
        );
    };
    // Any card of this feature held by an in-flight write wins the whole
    // pass: no collapse, no field refresh, no stamping — revisited next pass.
    if candidates
        .iter()
        .any(|index| excluded_keys.contains(work[*index].key.as_str()))
    {
        return Ok(());
    }
    let mut extras: Vec<usize> = candidates
        .into_iter()
        .filter(|index| Some(*index) != keeper_choice)
        .collect();
    extras.sort_unstable();
    extras.reverse();
    for extra in extras {
        work.remove(extra);
        report.changed = true;
        report.duplicates_removed += 1;
    }
    records::update_record(
        &mut work[keeper],
        &anchor,
        &meta,
        feature_id,
        &feature_title,
        published,
        ready,
        cause,
        blockers,
        confirmed,
        review_failed,
        incomplete_review_retry,
        approved,
        &hash,
        &spec_revision,
        report,
    )
}

fn build_snapshot(
    state: &PlannerState,
    feature_id: &str,
    body: &str,
) -> Result<crate::core::lifecycle::PlanSnapshotV1, String> {
    let identity = crate::domain::ArtifactIdentity::from_markdown(body)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "The feature document is missing its artifact identity.".to_owned())?;
    let contract = crate::core::workflow::feature_contract(body);
    plan_snapshot::from_feature_with_author(
        &state.planning_store,
        feature_id,
        &identity,
        body,
        &contract,
    )
}

fn classify_not_ready(message: &str) -> PlanNotReadyCause {
    if message.contains("not marked ready") || message.contains("evidence no longer passes") {
        PlanNotReadyCause::RequirementsOutstanding
    } else {
        PlanNotReadyCause::AssessmentNeeded
    }
}

/// Prompt the manager to run a readiness evaluation once per spec revision,
/// for every card whose blocker class needs an evaluation turn. Markers live
/// in the payloads written this pass, so repeats with identical evidence
/// cannot double-prompt.
pub(super) fn manage_evaluation_prompts(
    work: &mut [Work],
    report: &mut PlanConfirmationReport,
    excluded_keys: &BTreeSet<String>,
) {
    for item in work.iter_mut() {
        let Some(payload) = item.plan_confirmation.as_mut() else {
            continue;
        };
        if excluded_keys.contains(item.key.as_str()) {
            continue; // Owned by an in-flight turn; stamping resumes next pass.
        }
        let promotable = !payload.ready
            && !matches!(
                payload.cause,
                Some(
                    PlanNotReadyCause::MalformedDocument
                        | PlanNotReadyCause::OpenFeatureQuestions
                        | PlanNotReadyCause::AmbiguousTaskIntentOwnership
                )
            );
        let interview = payload.cause == Some(PlanNotReadyCause::InterviewNeeded);
        let stamp = if interview {
            // A v1 claim may have run against the global planning context.
            // Give unfinished cards one turn against the assessed feature.
            format!("interview:v2:{}", payload.snapshot_spec_revision)
        } else {
            payload.snapshot_spec_revision.clone()
        };
        // The activity launcher can start one main turn per tick. Leave the
        // other eligible cards unstamped until a later tick claims them.
        if promotable
            && payload.interview_refresh.is_none()
            && payload.readiness_refresh.is_none()
            && report.evaluations_wanted.is_empty()
            && payload.evaluation_prompted_for.as_deref() != Some(stamp.as_str())
        {
            payload.evaluation_prompted_for = Some(stamp);
            // A stamp flip is a payload change even when no other field moved;
            // without this the save is skipped and every pass re-prompts.
            report.changed = true;
            report.evaluations_wanted.push(ReadinessEvaluationRequest {
                interview_feature: item.feature_id.clone().filter(|_| interview),
                work_key: item.key.clone(),
                feature_uid: payload.feature_uid.clone(),
                spec_revision: payload.snapshot_spec_revision.clone(),
            });
        } else if !promotable && payload.evaluation_prompted_for.is_some() {
            payload.evaluation_prompted_for = None;
            report.changed = true; // Clear once and persist; steady state stays quiet.
        }
    }
}

/// Total-order preference between duplicate canonical cards: current-hash
/// match first, then freshest evaluation, then lexically-smallest key as the
/// deterministic tiebreak. Returns true when `candidate` outranks `incumbent`.
fn beats_candidate(work: &[Work], candidate: usize, incumbent: usize, hash: &str) -> bool {
    let hash_match = |index: usize| {
        work[index]
            .plan_confirmation
            .as_ref()
            .is_some_and(|payload| payload.snapshot_content_hash == hash)
    };
    let (cand, incum) = (hash_match(candidate), hash_match(incumbent));
    if cand != incum {
        return cand;
    }
    let timestamp = |index: usize| {
        work[index]
            .plan_confirmation
            .as_ref()
            .map(|payload| payload.evaluated_at_unix_ms)
            .unwrap_or(0)
    };
    if timestamp(candidate) != timestamp(incumbent) {
        return timestamp(candidate) > timestamp(incumbent);
    }
    work[candidate].key.as_str() < work[incumbent].key.as_str()
}

/// Owned linkage facts copied from the TaskIntent root so that later vector
/// mutations (duplicate removal, field updates) cannot alias the root row.
#[derive(Debug, Clone)]
pub(super) struct RootAnchor {
    pub(super) uid: String,
    pub(super) task_intent_uid: String,
    pub(super) cycle: Option<String>,
}

fn intent_roots<'a>(work: &'a [Work], feature_uid: &str) -> Vec<&'a Work> {
    work.iter()
        .filter(|item| {
            item.parent_uid.is_none()
                && item.kind.starts_task_intent()
                && item.feature_uid.as_deref() == Some(feature_uid)
        })
        .collect()
}

fn sha256_of(input: &str) -> String {
    format!("{:x}", Sha256::digest(input.as_bytes()))
}
