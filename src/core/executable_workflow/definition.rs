//! Immutable task-scoped display definitions. Creating one never activates a run.
use super::{PlannedGraph, SourceFile, WorkflowSource};
use crate::artifacts::planning_store::{PlanningStore, StoreError};
use serde::{Deserialize, Serialize};
use std::{io::Read, num::NonZeroU32, path::Path};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefinitionKey {
    pub task_intent: Uuid,
    pub phase: SourceFile,
    pub version: NonZeroU32,
}

impl DefinitionKey {
    pub(crate) fn directory(self) -> String {
        let phase = match self.phase {
            SourceFile::Planning => "planning",
            SourceFile::Implementation => "implementation",
        };
        format!(
            "workflows/definitions/{}/{phase}/{}",
            self.task_intent, self.version
        )
    }
    fn path(self) -> String {
        format!("{}/definition.json", self.directory())
    }
}

/// Identifies the exact successful Man.ager invocation under generation/<execution>/<attempt>.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationOrigin {
    pub execution: Uuid,
    pub attempt: std::num::NonZeroU8,
    pub invocation_sha256: String,
    pub validator_version: u32,
    pub reason: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema_version: u32,
    project: Uuid,
    key: DefinitionKey,
    graph_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<GenerationOrigin>,
    source: String,
    graph: Box<serde_json::value::RawValue>,
}

pub struct StoredDefinition {
    pub graph: PlannedGraph,
    pub origin: Option<GenerationOrigin>,
    source: String,
    file: SourceFile,
}

impl StoredDefinition {
    pub fn python_source(&self) -> &str {
        &self.source
    }

    pub fn source(&self) -> WorkflowSource<'_> {
        WorkflowSource::new(self.file, &self.source)
    }

    pub fn create(
        store: &PlanningStore,
        key: DefinitionKey,
        source: &str,
        compiler_json: &str,
    ) -> Result<(), StoreError> {
        Self::save(store, key, source, compiler_json, None)
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn create_authored(
        store: &PlanningStore,
        key: DefinitionKey,
        source: &str,
        compiler_json: &str,
        origin: GenerationOrigin,
    ) -> Result<(), StoreError> {
        Self::save(store, key, source, compiler_json, Some(origin))
    }

    fn save(
        store: &PlanningStore,
        key: DefinitionKey,
        source: &str,
        compiler_json: &str,
        origin: Option<GenerationOrigin>,
    ) -> Result<(), StoreError> {
        if source.len() > 65536 {
            return Err(StoreError::MalformedState(
                "workflow source exceeds limit".into(),
            ));
        }
        let graph = PlannedGraph::from_compiler(
            compiler_json.as_bytes(),
            &WorkflowSource::new(key.phase, source),
        )
        .map_err(StoreError::MalformedState)?;
        graph
            .validate_phase_contract(key.phase)
            .map_err(StoreError::MalformedState)?;
        let record = Record {
            schema_version: if origin.is_some() { 2 } else { 1 },
            origin,
            project: store.project_id,
            key,
            graph_digest: graph.digest().into(),
            source: source.into(),
            graph: serde_json::value::RawValue::from_string(compiler_json.into())
                .map_err(|e| StoreError::MalformedState(e.to_string()))?,
        };
        let bytes =
            serde_json::to_vec(&record).map_err(|e| StoreError::MalformedState(e.to_string()))?;
        match store.atomic_create(key.path(), &bytes) {
            Err(StoreError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                let prior = Self::load(store, key)?;
                if prior.graph.digest() == graph.digest()
                    && (record.origin.is_none() || prior.origin == record.origin)
                {
                    Ok(())
                } else {
                    Err(StoreError::MalformedState(
                        "workflow version already exists with different content".into(),
                    ))
                }
            }
            result => result,
        }
    }

    /// Resuming a stored definition requires the current phase and capability policy.
    /// Historical inspection uses the structural reader below.
    pub(crate) fn load_for_execution(
        store: &PlanningStore,
        key: DefinitionKey,
    ) -> Result<Self, StoreError> {
        let definition = Self::load(store, key)?;
        definition
            .graph
            .validate_phase_contract(key.phase)
            .map_err(|reason| {
                StoreError::MalformedState(format!(
                    "Workflow version {} cannot run under the current policy: {reason}",
                    key.version
                ))
            })?;
        Ok(definition)
    }

    pub fn load(store: &PlanningStore, key: DefinitionKey) -> Result<Self, StoreError> {
        const MAX_BYTES: u64 = 1024 * 1024;
        let path = store.resolve(Path::new(&key.path()))?;
        let read_error = |source| StoreError::Io {
            path: path.clone(),
            source,
        };
        let file = std::fs::File::open(&path).map_err(read_error)?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(StoreError::MalformedState(
                "workflow definition exceeds limit".into(),
            ));
        }
        let record: Record = serde_json::from_slice(&bytes)
            .map_err(|e| StoreError::MalformedState(e.to_string()))?;
        if !matches!(
            (record.schema_version, &record.origin),
            (1, None) | (2, Some(_))
        ) || record.project != store.project_id
            || record.key != key
            || record.source.len() > 65536
        {
            return Err(StoreError::MalformedState(
                "workflow definition identity mismatch".into(),
            ));
        }
        let graph = PlannedGraph::from_compiler(
            record.graph.get().as_bytes(),
            &WorkflowSource::new(key.phase, &record.source),
        )
        .map_err(StoreError::MalformedState)?;
        if graph.digest() != record.graph_digest {
            return Err(StoreError::MalformedState(
                "workflow definition digest mismatch".into(),
            ));
        }
        Ok(Self {
            graph,
            source: record.source,
            origin: record.origin,
            file: key.phase,
        })
    }
}
