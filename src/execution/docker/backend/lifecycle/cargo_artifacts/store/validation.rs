use flate2::bufread::GzDecoder;
const MAX_ENTRIES: usize = 300_000;
const MAX_EXPANDED_BYTES: u64 = 8 * 1024 * 1024 * 1024;

pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn validate_archive(
    bytes: &[u8],
) -> anyhow::Result<()> {
    let decoder = GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = tar::Archive::new(decoder);
    let mut total = 0_u64;
    let mut count = 0;
    let mut paths = std::collections::HashSet::new();
    for item in archive.entries()? {
        let mut entry = item?;
        count += 1;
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
        std::io::copy(&mut entry, &mut std::io::sink())?;
    }
    anyhow::ensure!(count > 0, "Cargo archive is empty");
    let mut decoder = archive.into_inner();
    let mut trailing = 0_u64;
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut decoder, &mut buf)?;
        if read == 0 {
            break;
        }
        trailing = trailing.saturating_add(read as u64);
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
    Ok(())
}
