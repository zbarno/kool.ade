use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub(super) fn approved_registry_cache() -> PathBuf {
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")))
        .expect("set CARGO_HOME or HOME to the approved local Cargo cache");
    let registry = cargo_home.join("registry");
    assert!(
        registry.is_dir(),
        "approved local Cargo registry cache is unavailable"
    );
    registry
}

pub(super) fn seed_exact_registry_cache(
    source_registry: &Path,
    target_cargo_home: &Path,
    packages: &[crate::harness::DependencyPackageIdentity],
) -> anyhow::Result<()> {
    let source_caches = source_registry.join("cache");
    let source_indexes = source_registry.join("index");
    let mut locked_versions = BTreeMap::<String, BTreeMap<String, String>>::new();
    for package in packages {
        anyhow::ensure!(
            package.source == "https://index.crates.io",
            "only public crates.io lockfile entries may be staged"
        );
        let checksum = package
            .integrity
            .strip_prefix("sha256:")
            .ok_or_else(|| anyhow::anyhow!("locked package checksum is not SHA-256"))?;
        anyhow::ensure!(valid_checksum(checksum), "invalid lockfile checksum");
        let versions = locked_versions.entry(package.package.clone()).or_default();
        if let Some(previous) =
            versions.insert(package.version.clone(), checksum.to_ascii_lowercase())
        {
            anyhow::ensure!(
                previous == checksum.to_ascii_lowercase(),
                "conflicting lockfile checksums"
            );
        }
    }

    let mut staged_bytes = 0_u64;
    let mut file_sizes = Vec::new();
    let mut staged_configs = BTreeSet::new();
    for (name, versions) in locked_versions {
        let index_relative = sparse_index_path(&name);
        let mut selected = None;
        for cache_entry in fs::read_dir(&source_caches)? {
            let cache_entry = cache_entry?;
            let file_type = cache_entry.file_type()?;
            if !file_type.is_dir()
                || file_type.is_symlink()
                || !cache_entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("index.crates.io-")
            {
                continue;
            }
            let registry_name = cache_entry.file_name();
            let archives = versions
                .keys()
                .map(|version| cache_entry.path().join(format!("{name}-{version}.crate")))
                .collect::<Vec<_>>();
            let index_root = source_indexes.join(&registry_name);
            let index_entry = index_root.join(".cache").join(&index_relative);
            if archives.iter().all(|archive| regular_file(archive)) && regular_file(&index_entry) {
                selected = Some((registry_name, archives, index_entry));
                break;
            }
        }
        let (registry_name, archives, index_entry) = selected.ok_or_else(|| {
            anyhow::anyhow!(
                "approved local sparse cache is missing locked crate versions for {name}"
            )
        })?;
        let target_registry = target_cargo_home.join("registry");
        let target_cache = target_registry.join("cache").join(&registry_name);
        let target_index = target_registry.join("index").join(&registry_name);
        for (version, archive) in versions.keys().zip(archives) {
            let size = copy_regular_file(
                &archive,
                &target_cache.join(format!("{name}-{version}.crate")),
            )?;
            staged_bytes += size;
            file_sizes.push(size);
        }
        if staged_configs.insert(registry_name.clone()) {
            fs::create_dir_all(&target_index)?;
            let config = br#"{"dl":"https://static.crates.io/crates","api":"https://crates.io"}"#;
            fs::write(target_index.join("config.json"), config)?;
            staged_bytes += config.len() as u64;
            file_sizes.push(config.len() as u64);
        }
        let full_index = fs::read(index_entry)?;
        let locked_index = retain_locked_rows(&full_index, &name, &versions)?;
        staged_bytes += locked_index.len() as u64;
        file_sizes.push(locked_index.len() as u64);
        let target_entry = target_index.join(".cache").join(index_relative);
        fs::create_dir_all(target_entry.parent().expect("sparse index parent"))?;
        fs::write(target_entry, locked_index)?;
    }
    anyhow::ensure!(
        staged_bytes <= crate::harness::resource_bridge::cache_snapshot::MAX_CACHE_SNAPSHOT_BYTES,
        "exact lockfile Cargo cache still exceeds the broker snapshot limit"
    );
    let tar_bytes = file_sizes.iter().fold(0_u64, |total, size| {
        let padded_size = size.saturating_add(511) / 512 * 512;
        total.saturating_add(512).saturating_add(padded_size)
    });
    let archive_bytes = tar_bytes.saturating_add(10_239) / 10_240 * 10_240;
    anyhow::ensure!(
        archive_bytes <= crate::harness::resource_bridge::cache_snapshot::MAX_CACHE_SNAPSHOT_BYTES,
        "exact lockfile Cargo cache tar archive still exceeds the broker snapshot limit"
    );
    Ok(())
}

fn retain_locked_rows(
    source: &[u8],
    expected_name: &str,
    expected_versions: &BTreeMap<String, String>,
) -> anyhow::Result<Vec<u8>> {
    const V3_HEADER: &[u8] = b"\x03\x02\0\0\0";
    anyhow::ensure!(
        source.starts_with(V3_HEADER),
        "unsupported Cargo sparse cache format"
    );
    let mut cursor = V3_HEADER.len();
    let etag = next_nul_field(source, &mut cursor)?;
    anyhow::ensure!(
        etag.starts_with(b"etag:"),
        "sparse cache etag header is invalid"
    );
    let mut output = Vec::with_capacity(source.len());
    output.extend_from_slice(V3_HEADER);
    output.extend_from_slice(etag);
    output.push(0);
    let mut found = BTreeSet::new();
    while cursor < source.len() {
        let version = next_nul_field(source, &mut cursor)?;
        let json = next_nul_field(source, &mut cursor)?;
        anyhow::ensure!(
            !version.is_empty() && !json.is_empty(),
            "sparse cache row is empty"
        );
        let version_text = std::str::from_utf8(version)?;
        let record: serde_json::Value = serde_json::from_slice(json)?;
        let name = record.get("name").and_then(serde_json::Value::as_str);
        let record_version = record.get("vers").and_then(serde_json::Value::as_str);
        let checksum = record.get("cksum").and_then(serde_json::Value::as_str);
        anyhow::ensure!(
            name == Some(expected_name),
            "sparse cache row has the wrong crate name"
        );
        anyhow::ensure!(
            record_version == Some(version_text),
            "sparse cache version fields disagree"
        );
        let checksum = checksum.ok_or_else(|| anyhow::anyhow!("sparse row checksum is missing"))?;
        anyhow::ensure!(valid_checksum(checksum), "sparse row checksum is invalid");
        if let Some(expected_checksum) = expected_versions.get(version_text) {
            anyhow::ensure!(
                checksum.eq_ignore_ascii_case(expected_checksum),
                "sparse row checksum differs from Cargo.lock"
            );
            anyhow::ensure!(
                found.insert(version_text.to_owned()),
                "duplicate locked sparse row"
            );
            output.extend_from_slice(version);
            output.push(0);
            output.extend_from_slice(json);
            output.push(0);
        }
    }
    anyhow::ensure!(
        found.len() == expected_versions.len(),
        "sparse index is missing one or more locked versions for {expected_name}"
    );
    Ok(output)
}

fn next_nul_field<'a>(source: &'a [u8], cursor: &mut usize) -> anyhow::Result<&'a [u8]> {
    let remaining = source
        .get(*cursor..)
        .ok_or_else(|| anyhow::anyhow!("sparse cache cursor is invalid"))?;
    let length = remaining
        .iter()
        .position(|byte| *byte == 0)
        .ok_or_else(|| anyhow::anyhow!("sparse cache field is unterminated"))?;
    let field = &remaining[..length];
    *cursor += length + 1;
    Ok(field)
}

fn valid_checksum(checksum: &str) -> bool {
    checksum.len() == 64 && checksum.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sparse_index_path(name: &str) -> PathBuf {
    let name = name.to_ascii_lowercase();
    match name.len() {
        0 => PathBuf::new(),
        1 => PathBuf::from("1").join(&name),
        2 => PathBuf::from("2").join(&name),
        3 => PathBuf::from("3").join(&name[..1]).join(&name),
        _ => PathBuf::from(&name[..2]).join(&name[2..4]).join(&name),
    }
}

fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && !metadata.file_type().is_symlink())
}

fn copy_regular_file(source: &Path, target: &Path) -> anyhow::Result<u64> {
    let metadata = fs::symlink_metadata(source)?;
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "cache source must be a regular file"
    );
    fs::create_dir_all(target.parent().expect("cache target parent"))?;
    fs::copy(source, target)?;
    Ok(metadata.len())
}
