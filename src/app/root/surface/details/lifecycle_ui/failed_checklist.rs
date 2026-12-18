use crate::{
    app::session::Project,
    core::lifecycle::{GateActor, GateDecision, TaskPhase, TaskRecord},
    ui::task_detail::{FailedChecklistItemView, FailedChecklistView},
};
use std::{
    collections::HashMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

struct Cache {
    successful: HashMap<String, (Instant, FailedChecklistView)>,
    loading: HashMap<String, u64>,
    retry_after: HashMap<String, Instant>,
}

static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
static NEXT_LOAD_ID: AtomicU64 = AtomicU64::new(1);
const CACHE_TTL: Duration = Duration::from_secs(120);
const RETRY_DELAY: Duration = Duration::from_secs(3);
const MAX_ENTRIES: usize = 64;

pub(super) fn for_task(
    project: &Project,
    ticket: &str,
    task: &TaskRecord,
) -> Option<FailedChecklistView> {
    if !eligible(task) {
        return None;
    }
    let subject = task.reviewed_code_subject_sha256.as_deref()?;
    let key = format!(
        "{}\0{}\0{}\0{}\0{}\0{}",
        project.state.planning_store.root.display(),
        ticket,
        task.task_uid,
        task.revision,
        subject,
        task.code_review.as_ref()?.receipt_uid
    );
    let cache = CACHE.get_or_init(|| {
        Mutex::new(Cache {
            successful: HashMap::new(),
            loading: HashMap::new(),
            retry_after: HashMap::new(),
        })
    });
    let Ok(mut state) = cache.lock() else {
        return None;
    };
    state
        .successful
        .retain(|_, (inserted, _)| inserted.elapsed() < CACHE_TTL);
    state.retry_after.retain(|_, retry| *retry > Instant::now());
    if let Some((_, view)) = state.successful.get(&key) {
        return Some(view.clone());
    }
    if state.loading.contains_key(&key)
        || state
            .retry_after
            .get(&key)
            .is_some_and(|retry| *retry > Instant::now())
    {
        return None;
    }
    if state.loading.len() >= MAX_ENTRIES {
        return None;
    }
    state.retry_after.remove(&key);
    let load_id = NEXT_LOAD_ID.fetch_add(1, Ordering::Relaxed);
    state.loading.insert(key.clone(), load_id);
    let planning_store = project.state.planning_store.clone();
    let ticket = ticket.to_owned();
    let task = task.clone();
    let cache_key = key.clone();
    drop(state);
    let spawn_result = std::thread::Builder::new()
        .name("failed-checklist-evidence".into())
        .spawn(move || {
            let result = load_view(planning_store, &ticket, &task);
            if let Some(cache) = CACHE.get()
                && let Ok(mut state) = cache.lock()
            {
                complete_load(&mut state, &cache_key, load_id, result);
            }
        });
    if spawn_result.is_err()
        && let Ok(mut state) = cache.lock()
        && state.loading.get(&key) == Some(&load_id)
    {
        state.loading.remove(&key);
        insert_retry(&mut state, key, Instant::now() + RETRY_DELAY);
    }
    None
}

pub(super) fn invalidate_task(project: &Project, ticket: &str, task_uid: &str) {
    let root = project.state.planning_store.root.display();
    let prefix = format!("{root}\0{ticket}\0{task_uid}\0");
    let cache = CACHE.get_or_init(|| {
        Mutex::new(Cache {
            successful: HashMap::new(),
            loading: HashMap::new(),
            retry_after: HashMap::new(),
        })
    });
    let Ok(mut state) = cache.lock() else {
        return;
    };
    evict_task_entries(&mut state, &prefix);
}

fn evict_task_entries(state: &mut Cache, prefix: &str) {
    state.successful.retain(|key, _| !key.starts_with(prefix));
    state.loading.retain(|key, _| !key.starts_with(prefix));
    state.retry_after.retain(|key, _| !key.starts_with(prefix));
}

fn complete_load(state: &mut Cache, key: &str, load_id: u64, result: Option<FailedChecklistView>) {
    if state.loading.get(key) != Some(&load_id) {
        return;
    }
    state.loading.remove(key);
    if let Some(view) = result {
        state.retry_after.remove(key);
        if state.successful.len() >= MAX_ENTRIES
            && let Some(oldest) = state
                .successful
                .iter()
                .min_by_key(|(_, (created, _))| *created)
                .map(|(key, _)| key.clone())
        {
            state.successful.remove(&oldest);
        }
        state
            .successful
            .insert(key.to_owned(), (Instant::now(), view));
    } else {
        // Evidence can become eligible without a task revision change, so
        // bound negative caching to the same short window as successful reads.
        if let Some(retry_at) = Instant::now().checked_add(CACHE_TTL) {
            insert_retry(state, key.to_owned(), retry_at);
        }
    }
}

fn insert_retry(state: &mut Cache, key: String, retry_at: Instant) {
    if state.retry_after.len() >= MAX_ENTRIES
        && !state.retry_after.contains_key(&key)
        && let Some(oldest) = state
            .retry_after
            .iter()
            .min_by_key(|(_, retry_at)| **retry_at)
            .map(|(key, _)| key.clone())
    {
        state.retry_after.remove(&oldest);
    }
    state.retry_after.insert(key, retry_at);
}

fn eligible(task: &TaskRecord) -> bool {
    let (Some(plan), Some(grant), Some(review)) = (
        task.corrective_plan.as_ref(),
        task.consolidated_repair.as_ref(),
        task.code_review.as_ref(),
    ) else {
        return false;
    };
    task.validate().is_ok()
        && task.phase == TaskPhase::Repairing
        && plan.failed_checklist.is_none()
        && plan.prior_grant.task_uid == task.task_uid
        && plan.decision_uid == grant.direction_decision_uid
        && review.receipt_uid != plan.rejected_receipt_uid
        && task.reviewed_code_head_sha.as_deref() != Some(plan.rejected_head_sha.as_str())
        && task.implementation_sha256.as_deref() != Some(plan.rejected_diff_sha256.as_str())
        && task.reviewed_code_subject_sha256.as_deref()
            != Some(plan.rejected_subject_sha256.as_str())
        && grant.consumed
        && grant.corrective_plan.is_some()
        && task.review_history.len() == task.max_review_history()
        && task.review_history.last() == Some(review)
        && review.actor == GateActor::IndependentReviewer
        && review.decision == GateDecision::ChangesRequested
        && review.subject_uid == task.task_uid
        && review.validate().is_ok()
        && review.recorded_at_unix_ms > grant.direction_created_at_unix_ms
        && task.review_history[..task.review_history.len().saturating_sub(1)]
            .iter()
            .all(|prior| {
                prior.recorded_at_unix_ms < review.recorded_at_unix_ms
                    && prior.receipt_uid != review.receipt_uid
                    && prior.subject_sha256 != review.subject_sha256
                    && prior.reviewer_run_id != review.reviewer_run_id
                    && prior.reviewer_session_id != review.reviewer_session_id
            })
        && review.reviewer_run_id.is_some()
        && review.reviewer_session_id.is_some()
        && task
            .reviewed_code_head_sha
            .as_deref()
            .is_some_and(|sha| sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
        && task
            .reviewed_code_subject_sha256
            .as_deref()
            .is_some_and(|sha| sha.len() == 64 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
        && task.implementation_sha256.as_deref() == Some(review.subject_sha256.as_str())
}

fn load_view(
    planning_store: crate::artifacts::planning_store::PlanningStore,
    ticket: &str,
    task: &TaskRecord,
) -> Option<FailedChecklistView> {
    let plan = task.corrective_plan.as_ref()?;
    let evidence =
        crate::core::implementation::failed_checklist_evidence(&planning_store, ticket, task)
            .ok()?;
    let review = task.code_review.as_ref()?;
    if !review
        .evidence_refs
        .iter()
        .any(|reference| reference == "review-checklist-evidence:v1")
        || !review
            .evidence_refs
            .iter()
            .any(|reference| reference == "checklist-test-bindings-v1")
        || !review.evidence_refs.iter().any(|reference| {
            reference == &format!("review-receipt-sha256:{}", evidence.review_sha256)
        })
    {
        return None;
    }
    if evidence.pairs.is_empty()
        || evidence.pairs.len() > 128
        || evidence.review_sha256.len() != 64
        || !evidence
            .review_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let mut pairs = evidence.pairs;
    pairs.sort();
    if pairs.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }
    let mut findings_by_item: HashMap<&str, Vec<String>> = HashMap::new();
    for (finding_id, item_uid) in pairs {
        if finding_id.trim().is_empty()
            || finding_id.len() > 128
            || finding_id.contains('\0')
            || !plan.items.iter().any(|item| item.item_uid == item_uid)
        {
            return None;
        }
        findings_by_item
            .entry(
                plan.items
                    .iter()
                    .find(|item| item.item_uid == item_uid)?
                    .item_uid
                    .as_str(),
            )
            .or_default()
            .push(finding_id);
    }
    let items = plan
        .items
        .iter()
        .map(|item| {
            let mut finding_ids = findings_by_item
                .remove(item.item_uid.as_str())
                .unwrap_or_default();
            finding_ids.sort();
            FailedChecklistItemView {
                prior_item_uid: item.item_uid.clone(),
                instruction: item.instruction.clone(),
                finding_ids,
            }
        })
        .collect::<Vec<_>>();
    if !findings_by_item.is_empty() || !items.iter().any(|item| !item.finding_ids.is_empty()) {
        return None;
    }
    Some(FailedChecklistView {
        prior_decision_uid: plan.decision_uid.clone(),
        review_sha256: evidence.review_sha256,
        items,
    })
}

#[cfg(test)]
mod tests;
