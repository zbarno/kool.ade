//! Small process-local summaries for immutable terminal execution state.

use std::{
    collections::VecDeque,
    path::Path,
    sync::{Mutex, OnceLock},
};

#[cfg(test)]
use std::path::PathBuf;

use sha2::{Digest, Sha256};

const MAX_PAIRS: usize = 1024;
const MAX_WEIGHT: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    root: [u8; 32],
    task: String,
    execution: String,
}

#[derive(Clone)]
pub(super) struct TerminalRecordSummary {
    pub owner_instance_id: String,
    pub updated_at_unix_ms: u64,
}

struct Entry {
    key: Key,
    record_digest: Option<[u8; 32]>,
    summary: Option<TerminalRecordSummary>,
    journal_digest: Option<[u8; 32]>,
}

#[derive(Default)]
struct Cache {
    entries: VecDeque<Entry>,
    #[cfg(test)]
    stats: std::collections::HashMap<PathBuf, (u64, u64, u64, u64, u64)>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

fn key(root: &Path, task: &str, execution: &str) -> Key {
    Key {
        root: digest(root.as_os_str().as_encoded_bytes()),
        task: task.to_owned(),
        execution: execution.to_owned(),
    }
}

pub(super) fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn touch_or_insert(cache: &mut Cache, key: Key) -> &mut Entry {
    if let Some(index) = cache.entries.iter().position(|entry| entry.key == key) {
        let entry = cache.entries.remove(index).expect("located cache entry");
        cache.entries.push_back(entry);
        return cache.entries.back_mut().expect("cache entry was retained");
    }
    let projected_entry = std::mem::size_of::<Entry>()
        .saturating_add(key.task.capacity())
        .saturating_add(key.execution.capacity());
    while cache.entries.len() >= MAX_PAIRS
        || storage_bytes(cache).saturating_add(projected_entry) > MAX_WEIGHT
    {
        cache.entries.pop_front();
    }
    cache.entries.push_back(Entry {
        key,
        record_digest: None,
        summary: None,
        journal_digest: None,
    });
    cache.entries.back_mut().expect("cache entry was inserted")
}

fn storage_bytes(cache: &Cache) -> usize {
    cache
        .entries
        .capacity()
        .saturating_mul(std::mem::size_of::<Entry>())
        + cache.entries.iter().fold(0_usize, |bytes, entry| {
            bytes
                .saturating_add(entry.key.task.capacity())
                .saturating_add(entry.key.execution.capacity())
                .saturating_add(
                    entry
                        .summary
                        .as_ref()
                        .map_or(0, |summary| summary.owner_instance_id.capacity()),
                )
        })
}

pub(super) fn terminal_summary(
    root: &Path,
    task: &str,
    execution: &str,
    record_digest: &[u8; 32],
) -> Option<TerminalRecordSummary> {
    let key = key(root, task, execution);
    let Ok(mut cache) = cache().lock() else {
        return None;
    };
    let index = cache.entries.iter().position(|entry| entry.key == key)?;
    let entry = cache.entries.remove(index)?;
    let summary = if entry.record_digest.as_ref() == Some(record_digest) {
        entry.summary.clone()
    } else {
        None
    };
    cache.entries.push_back(entry);
    #[cfg(test)]
    if summary.is_some() {
        cache.stats.entry(root.to_path_buf()).or_default().0 += 1;
    }
    summary
}

pub(super) fn remember_terminal(
    root: &Path,
    task: &str,
    execution: &str,
    record_digest: &[u8; 32],
    summary: TerminalRecordSummary,
) {
    let key = key(root, task, execution);
    let Ok(mut cache) = cache().lock() else {
        return;
    };
    touch_or_insert(&mut cache, key).record_digest = Some(*record_digest);
    let entry = cache.entries.back_mut().expect("cache entry was touched");
    entry.summary = Some(summary);
    #[cfg(test)]
    {
        cache.stats.entry(root.to_path_buf()).or_default().1 += 1;
    }
}

#[cfg(test)]
pub(super) fn record_bytes_read(root: &Path, bytes: usize) {
    if let Ok(mut cache) = cache().lock() {
        cache.stats.entry(root.to_path_buf()).or_default().3 += bytes as u64;
    }
}

#[cfg(test)]
pub(super) fn journal_bytes_read(root: &Path, bytes: usize) {
    if let Ok(mut cache) = cache().lock() {
        cache.stats.entry(root.to_path_buf()).or_default().4 += bytes as u64;
    }
}

pub(super) fn journal_valid(
    root: &Path,
    task: &str,
    execution: &str,
    content_digest: &[u8; 32],
) -> bool {
    let key = key(root, task, execution);
    let Ok(mut cache) = cache().lock() else {
        return false;
    };
    let index = cache.entries.iter().position(|entry| entry.key == key);
    let hit = index
        .and_then(|index| cache.entries.remove(index))
        .is_some_and(|entry| {
            let hit = entry.journal_digest.as_ref() == Some(content_digest);
            cache.entries.push_back(entry);
            hit
        });
    #[cfg(test)]
    if hit {
        cache.stats.entry(root.to_path_buf()).or_default().2 += 1;
    }
    hit
}

pub(super) fn remember_journal(
    root: &Path,
    task: &str,
    execution: &str,
    content_digest: &[u8; 32],
) {
    let key = key(root, task, execution);
    let Ok(mut cache) = cache().lock() else {
        return;
    };
    touch_or_insert(&mut cache, key).journal_digest = Some(*content_digest);
}

#[cfg(test)]
pub(super) fn counters(root: &Path) -> (u64, u64, u64, u64, u64, usize, usize) {
    let root_digest = digest(root.as_os_str().as_encoded_bytes());
    let Ok(cache) = cache().lock() else {
        return (0, 0, 0, 0, 0, 0, 0);
    };
    let stats = cache.stats.get(root).copied().unwrap_or_default();
    let root_pairs = cache
        .entries
        .iter()
        .filter(|entry| entry.key.root == root_digest)
        .count();
    (
        stats.0,
        stats.1,
        stats.2,
        stats.3,
        stats.4,
        root_pairs,
        storage_bytes(&cache),
    )
}

#[cfg(test)]
#[path = "validation_cache/tests.rs"]
mod tests;
