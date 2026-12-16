use super::MAX_ARCHIVE_BYTES;
use super::PublicationGuards;
use flate2::bufread::GzDecoder;
use sha2::{Digest, Sha256};
const MAX_ENTRIES: usize = 300_000;
const MAX_EXPANDED_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const GUARD_ENTRY_INTERVAL: usize = 256;
const GUARD_EXPANDED_INTERVAL: u64 = 16 * 1024 * 1024;
const FULL_GUARD_EXPANDED_INTERVAL: u64 = 256 * 1024 * 1024;
const FULL_GUARD_ENTRY_INTERVAL: usize = 32_768;

pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn validate_archive(
    bytes: &[u8],
) -> anyhow::Result<()> {
    validate_archive_with_guards(bytes, &|| true, &|| true)
}

pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn validate_archive_with_guards(
    bytes: &[u8],
    full_guard: &impl Fn() -> bool,
    poll_guard: &impl Fn() -> bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(full_guard(), "Cargo archive validation cancelled");
    let decoder = GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = tar::Archive::new(decoder);
    let mut total = 0_u64;
    let mut expanded = 0_u64;
    let mut count = 0;
    let mut next_guard_entry = GUARD_ENTRY_INTERVAL;
    let mut next_full_guard_entry = FULL_GUARD_ENTRY_INTERVAL;
    let mut next_guard_bytes = GUARD_EXPANDED_INTERVAL;
    let mut next_full_guard_bytes = FULL_GUARD_EXPANDED_INTERVAL;
    let mut buffer = [0_u8; 64 * 1024];
    let mut paths = std::collections::HashSet::new();
    for item in archive.entries()? {
        let mut entry = item?;
        count += 1;
        if count == next_guard_entry {
            anyhow::ensure!(poll_guard(), "Cargo archive validation cancelled");
            next_guard_entry = next_guard_entry.saturating_add(GUARD_ENTRY_INTERVAL);
        }
        if count == next_full_guard_entry {
            anyhow::ensure!(full_guard(), "Cargo archive validation cancelled");
            next_full_guard_entry = next_full_guard_entry.saturating_add(FULL_GUARD_ENTRY_INTERVAL);
        }
        anyhow::ensure!(count <= MAX_ENTRIES, "Cargo archive entry limit exceeded");
        let path = entry.path()?.into_owned();
        anyhow::ensure!(
            !path.is_absolute()
                && path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))
                        || c == std::path::Component::CurDir),
            "unsafe Cargo archive path"
        );
        let normalized = path
            .components()
            .filter_map(|part| match part {
                std::path::Component::Normal(name) => Some(name.to_string_lossy()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        anyhow::ensure!(
            paths.insert(normalized.clone()),
            "Cargo archive contains duplicate paths"
        );
        let first = path.components().find_map(|part| match part {
            std::path::Component::Normal(name) => Some(name),
            _ => None,
        });
        if first.is_none() {
            anyhow::ensure!(
                entry.header().entry_type().is_dir(),
                "Cargo archive root entry is not a directory"
            );
        } else {
            anyhow::ensure!(
                first.is_some_and(|name| name == "debug" || name == "release"),
                "Cargo archive contains an unexpected top-level path"
            );
        }
        let kind = entry.header().entry_type();
        anyhow::ensure!(
            kind.is_file() || kind.is_dir(),
            "Cargo archive contains a link or special file"
        );
        anyhow::ensure!(
            entry.header().mode()? & 0o6000 == 0,
            "Cargo archive contains privileged mode bits"
        );
        total = total.saturating_add(entry.size());
        anyhow::ensure!(
            total <= MAX_EXPANDED_BYTES,
            "Cargo archive expanded size limit exceeded"
        );
        loop {
            let read = std::io::Read::read(&mut entry, &mut buffer)?;
            if read == 0 {
                break;
            }
            expanded = expanded.saturating_add(read as u64);
            if expanded >= next_guard_bytes {
                anyhow::ensure!(poll_guard(), "Cargo archive validation cancelled");
                next_guard_bytes = next_guard_bytes.saturating_add(GUARD_EXPANDED_INTERVAL);
            }
            if expanded >= next_full_guard_bytes {
                anyhow::ensure!(full_guard(), "Cargo archive validation cancelled");
                next_full_guard_bytes =
                    next_full_guard_bytes.saturating_add(FULL_GUARD_EXPANDED_INTERVAL);
            }
        }
    }
    anyhow::ensure!(count > 0, "Cargo archive is empty");
    let mut decoder = archive.into_inner();
    let mut trailing = 0_u64;
    loop {
        let read = std::io::Read::read(&mut decoder, &mut buffer)?;
        if read == 0 {
            break;
        }
        trailing = trailing.saturating_add(read as u64);
        if expanded.saturating_add(trailing) >= next_guard_bytes {
            anyhow::ensure!(poll_guard(), "Cargo archive validation cancelled");
            next_guard_bytes = next_guard_bytes.saturating_add(GUARD_EXPANDED_INTERVAL);
        }
        if expanded.saturating_add(trailing) >= next_full_guard_bytes {
            anyhow::ensure!(full_guard(), "Cargo archive validation cancelled");
            next_full_guard_bytes =
                next_full_guard_bytes.saturating_add(FULL_GUARD_EXPANDED_INTERVAL);
        }
        anyhow::ensure!(
            total.saturating_add(trailing) <= MAX_EXPANDED_BYTES,
            "Cargo archive expanded size limit exceeded"
        );
    }
    let cursor = decoder.into_inner();
    anyhow::ensure!(
        cursor.position() as usize == bytes.len(),
        "Cargo archive has trailing gzip data"
    );
    anyhow::ensure!(full_guard(), "Cargo archive validation cancelled");
    Ok(())
}

pub(super) fn validate_input(archive: &[u8], guards: &PublicationGuards<'_>) -> anyhow::Result<()> {
    anyhow::ensure!(
        archive.len() as u64 <= MAX_ARCHIVE_BYTES,
        "Cargo target archive exceeds limit"
    );
    validate_archive_with_guards(archive, &|| guards.verify(), &|| guards.poll())
}

pub(super) fn digest_with_guard(
    archive: &[u8],
    guards: &PublicationGuards<'_>,
) -> anyhow::Result<String> {
    const POLL_INTERVAL: usize = 16 * 1024 * 1024;
    const FULL_GUARD_INTERVAL: usize = 256 * 1024 * 1024;
    let mut digest = Sha256::new();
    anyhow::ensure!(
        guards.verify(),
        "Cargo artifact publication authorization expired"
    );
    let mut next_full_guard = FULL_GUARD_INTERVAL;
    for (index, chunk) in archive.chunks(POLL_INTERVAL).enumerate() {
        anyhow::ensure!(
            guards.poll(),
            "Cargo artifact publication authorization expired"
        );
        let bytes_processed = (index + 1).saturating_mul(POLL_INTERVAL);
        if bytes_processed >= next_full_guard {
            anyhow::ensure!(
                guards.verify(),
                "Cargo artifact publication authorization expired"
            );
            next_full_guard = bytes_processed.saturating_add(FULL_GUARD_INTERVAL);
        }
        digest.update(chunk);
    }
    anyhow::ensure!(
        guards.verify(),
        "Cargo artifact publication authorization expired"
    );
    Ok(format!("{:x}", digest.finalize()))
}
