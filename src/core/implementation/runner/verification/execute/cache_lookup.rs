use crate::core::implementation::verification::checkpoint::{self, CheckpointReceipt};
use std::path::Path;

pub(super) struct CheckpointLookupInput<'a> {
    pub receipt_dir: &'a Path,
    pub cwd: &'a Path,
    pub command: &'a str,
    pub reuse_identity: &'a str,
    pub full_identity: Option<&'a str>,
    pub runtime_config_source: Option<&'a Path>,
    pub task_context: &'a str,
}

pub(super) struct CheckpointLookup {
    pub fingerprint: String,
    pub receipt: Option<CheckpointReceipt>,
    pub legacy_fingerprint: Option<String>,
}

pub(super) fn checkpoint_lookup(input: CheckpointLookupInput<'_>) -> Option<CheckpointLookup> {
    let fingerprint = checkpoint::fingerprint(
        input.cwd,
        input.command,
        input.reuse_identity,
        input.runtime_config_source,
        input.task_context,
    )
    .ok()?;
    let current = checkpoint::load_v4(input.receipt_dir, &fingerprint, input.reuse_identity);
    let (receipt, legacy_fingerprint) = if let Some(receipt) = current {
        (Some(receipt), None)
    } else {
        let receipt = input.full_identity.and_then(|full_identity| {
            let legacy_fingerprint = if input.reuse_identity == full_identity {
                fingerprint.clone()
            } else {
                checkpoint::fingerprint(
                    input.cwd,
                    input.command,
                    full_identity,
                    input.runtime_config_source,
                    input.task_context,
                )
                .ok()?
            };
            checkpoint::load_v2(input.receipt_dir, &legacy_fingerprint, full_identity)
                .map(|receipt| (receipt, legacy_fingerprint))
        });
        match receipt {
            Some((receipt, fingerprint)) => (Some(receipt), Some(fingerprint)),
            None => (None, None),
        }
    };
    Some(CheckpointLookup {
        fingerprint,
        receipt,
        legacy_fingerprint,
    })
}
