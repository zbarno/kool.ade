use super::*;

pub(super) fn presentation(
    store: &PlanningStore,
    path: &str,
    number: usize,
    body: &serde_json::Value,
) -> anyhow::Result<String> {
    let mut lines = vec![
        format!("Validation attempt {number}"),
        format!(
            "Integrated revision {}",
            body["head"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing integrated revision"))?
        ),
    ];
    if let Some(reason) = body["preparation_error"].as_str() {
        lines.push(reason.to_owned());
    }
    for (index, gate) in body["checks"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("missing recorded project checks"))?
        .iter()
        .enumerate()
    {
        let status = match gate["passed"].as_bool() {
            Some(true) => "Passed",
            Some(false) => "Failed",
            None => "Outcome unknown",
        };
        lines.push(format!(
            "{status} · {}",
            gate["command"].as_str().unwrap_or_default()
        ));
        if let Some(ms) = gate["duration_ms"].as_u64() {
            lines.push(format!("Command runtime: {ms} ms"));
        }
        if let Some(detail) = gate["detail"].as_str().filter(|s| !s.is_empty()) {
            lines.push(detail.to_owned());
        }
        if let Some(bytes) = gate["output_bytes"].as_u64() {
            let attempt = path
                .strip_suffix("/result.json")
                .expect("validation result path");
            let hash = gate["output_sha256"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing validation output digest"))?;
            let log = verified_log_path(store, attempt, index, hash, bytes)?;
            lines.push(format!("Command log: {}", log.display()));
        }
    }
    Ok(lines.join("\n"))
}

pub(in crate::core::executable_workflow::feature) fn verified_log_path(
    store: &PlanningStore,
    attempt: &str,
    index: usize,
    hash: &str,
    bytes: u64,
) -> anyhow::Result<std::path::PathBuf> {
    let path = store.resolve(std::path::Path::new(&format!(
        "{attempt}/check-{}.log",
        index + 1
    )))?;
    let meta = std::fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        meta.is_file() && meta.len() == bytes,
        "recorded command output length changed"
    );
    let mut file = std::fs::File::open(&path)?.take(bytes.saturating_add(1));
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest)?;
    anyhow::ensure!(
        format!("{:x}", digest.finalize()) == hash,
        "recorded command output changed"
    );
    Ok(path)
}
