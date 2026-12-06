//! Runs the production compiler for rollout comparisons without activating a workflow.
use super::{InvalidSource, MAX_SOURCE_BYTES, compile_validated};
use crate::core::executable_workflow::SourceFile;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{ffi::OsStr, io::Read, time::Instant};

pub fn run(phase: &OsStr, source: impl Read) -> anyhow::Result<serde_json::Value> {
    let file = match phase.to_str() {
        Some("planning") => SourceFile::Planning,
        Some("implementation") => SourceFile::Implementation,
        _ => anyhow::bail!("the workflow phase must be planning or implementation"),
    };
    let mut bytes = Vec::new();
    source
        .take(MAX_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(InvalidSource("source exceeds the compiler limit".into()).into());
    }
    let source = std::str::from_utf8(&bytes)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let started = Instant::now();
    let (compiled, graph) = runtime.block_on(compile_validated(file, source))?;
    Ok(serde_json::json!({
        "schema_version": 1,
        "phase": file,
        "source_sha256": format!("{:x}", Sha256::digest(bytes)),
        "graph_sha256": graph.digest(),
        "compile_elapsed_ms": started.elapsed().as_millis(),
        "compiled_workflow": RawValue::from_string(compiled)?,
    }))
}
