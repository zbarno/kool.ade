use super::*;

pub(super) fn history(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    digest: &str,
    events: &[ObservedEvent],
) -> anyhow::Result<String> {
    let through = validation_attempt::number(events, node, Some(digest))?;
    let receipts = events.iter().filter_map(|event| match &event.transition {
        Transition::ValidationChecked {
            node: id, digest, ..
        }
        | Transition::ValidationOutcomeUnknown {
            node: id, digest, ..
        } if id == node => Some(digest),
        _ => None,
    });
    let mut sections = Vec::new();
    let mut total = 0_u128;
    let mut measured = 0;
    let mut missing = false;
    for (index, hash) in receipts.take(through).enumerate() {
        let number = index + 1;
        let path = format!(
            "{}/results/{execution}/{node}/attempt-{number}/result.json",
            key.directory()
        );
        let bytes = read(store, &path)?;
        anyhow::ensure!(
            &format!("{:x}", Sha256::digest(&bytes)) == hash,
            "recorded implementation evidence changed"
        );
        let body = serde_json::from_slice::<serde_json::Value>(&bytes)?;
        sections.push(presentation(store, &path, number, &body)?);
        for gate in body["checks"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("missing recorded project checks"))?
        {
            if let Some(ms) = gate["duration_ms"].as_u64() {
                total += u128::from(ms);
                measured += 1;
            } else {
                missing = true;
            }
        }
    }
    if measured > 0 {
        sections.push(format!(
            "Total measured command runtime: {total} ms{}",
            if missing { " (partial)" } else { "" }
        ));
    }
    Ok(sections.join("\n\n"))
}

fn presentation(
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
