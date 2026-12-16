use super::{CargoArtifactStore, Header, MAX_ARCHIVE_BYTES, MAX_ITEMS, SCHEMA, files};
use std::fs;

impl CargoArtifactStore {
    pub(super) fn recent_exact_producer_locked(
        &self,
        scope: &str,
    ) -> anyhow::Result<Option<(Vec<u8>, bool)>> {
        let entries = fs::read_dir(&self.root)?
            .take(MAX_ITEMS + 3)
            .collect::<Result<Vec<_>, _>>()?;
        anyhow::ensure!(
            entries.len() <= MAX_ITEMS + 2,
            "Cargo cache entry count exceeds limit"
        );
        let mut candidate: Option<(std::time::SystemTime, String)> = None;
        for entry in entries {
            let dir = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_hex_id(&name) || name == scope {
                continue;
            }
            files::real_dir(&dir)?;
            let bytes = match files::read_limited(&dir.join("manifest.json"), 16 * 1024) {
                Ok(bytes) => bytes,
                Err(error) if has_not_found(&error) => continue,
                Err(error) => return Err(error),
            };
            let header: Header = match serde_json::from_slice(&bytes) {
                Ok(header) => header,
                Err(_) => continue,
            };
            let prefix = format!("{scope}-{name}-");
            let Some(object) = header.archive_object.as_deref() else {
                continue;
            };
            if !object.starts_with(&prefix) {
                continue;
            }
            anyhow::ensure!(
                header.schema == SCHEMA
                    && header.key == name
                    && header.archive_bytes <= MAX_ARCHIVE_BYTES
                    && header.archive_sha256.len() == 64
                    && header
                        .archive_sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit())
                    && object == format!("{prefix}{}", header.archive_sha256)
                    && valid_object_name(object),
                "Corrupt Cargo cache producer metadata"
            );
            let used = match files::open_existing_private(&dir.join(".last-used")) {
                Ok(file) => file.metadata()?.modified()?,
                Err(error) if has_not_found(&error) => fs::symlink_metadata(&dir)?.modified()?,
                Err(error) => return Err(error),
            };
            if candidate.as_ref().is_none_or(|(latest, _)| used > *latest) {
                candidate = Some((used, name));
            }
        }
        let Some((_, producer)) = candidate else {
            return Ok(None);
        };
        self.get_locked(&producer, Some(scope), Some(&producer))
            .map(|archive| archive.map(|archive| (archive, false)))
    }
}

fn has_not_found(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
    })
}

fn is_hex_id(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_object_name(name: &str) -> bool {
    name.len() == 194
        && name.as_bytes()[64] == b'-'
        && name.as_bytes()[129] == b'-'
        && name
            .bytes()
            .enumerate()
            .all(|(index, byte)| index == 64 || index == 129 || byte.is_ascii_hexdigit())
}
