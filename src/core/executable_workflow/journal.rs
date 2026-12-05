//! Immutable contiguous event slots. A competing controller can win a slot
//! only once. The rejected writer must reload before deciding its next step.
use super::{DefinitionKey, ExecutionView, ObservedEvent, StoredDefinition};
use crate::artifacts::planning_store::{PlanningStore, StoreError};
use std::{io, io::Read, path::Path};
use uuid::Uuid;

const MAX_EVENTS: usize = 8192;
const MAX_EVENT_BYTES: usize = 4096;

pub struct WorkflowJournal<'a> {
    store: &'a PlanningStore,
    key: DefinitionKey,
    definition: StoredDefinition,
    execution: Uuid,
}

impl<'a> WorkflowJournal<'a> {
    pub fn open(
        store: &'a PlanningStore,
        key: DefinitionKey,
        execution: Uuid,
    ) -> Result<Self, StoreError> {
        let definition = StoredDefinition::load(store, key)?;
        Ok(Self {
            store,
            key,
            execution,
            definition,
        })
    }

    fn directory(&self) -> String {
        format!("{}/executions/{}", self.key.directory(), self.execution)
    }

    pub fn read(&self) -> Result<Vec<ObservedEvent>, StoreError> {
        let dir = self.directory();
        let files = self.store.list_files(&dir)?;
        if files.len() > MAX_EVENTS {
            return Err(StoreError::MalformedState(
                "workflow event budget exceeded".into(),
            ));
        }
        let mut events = Vec::with_capacity(files.len());
        for file in files {
            // The store atomically installs each final slot from a sibling temp.
            if file.name.starts_with('.') {
                continue;
            }
            let expected = format!("{:08}.json", events.len() + 1);
            if file.name != expected || file.bytes > MAX_EVENT_BYTES as u64 {
                return Err(StoreError::MalformedState(
                    "unexpected workflow event slot or size".into(),
                ));
            }
            let path = self
                .store
                .resolve(Path::new(&format!("{dir}/{expected}")))?;
            let io_error = |source| StoreError::Io {
                path: path.clone(),
                source,
            };
            let mut bytes = Vec::with_capacity(file.bytes as usize);
            std::fs::File::open(&path)
                .map_err(io_error)?
                .take(MAX_EVENT_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(io_error)?;
            if bytes.len() > MAX_EVENT_BYTES {
                return Err(StoreError::MalformedState(
                    "workflow event exceeds limit".into(),
                ));
            }
            let event = serde_json::from_slice(&bytes)
                .map_err(|e| StoreError::MalformedState(e.to_string()))?;
            let _ = super::revisions::migration::verify_supersession(
                self.store, self.key, &event, false,
            )?;
            events.push(event);
        }
        ExecutionView::replay(&self.definition.graph, self.execution, &events)
            .map_err(StoreError::MalformedState)?;
        Ok(events)
    }

    /// The caller records an observation after its owning capability validates
    /// it. Historical receipt references cannot authorize new effects.
    pub fn append(&self, event: ObservedEvent) -> Result<(), StoreError> {
        let mut events = self.read()?;
        let _ =
            super::revisions::migration::verify_supersession(self.store, self.key, &event, true)?;
        let seq = event.sequence;
        if events.len() >= MAX_EVENTS || seq != events.len() as u64 + 1 {
            return Err(StoreError::MalformedState(
                "stale or exhausted workflow event sequence".into(),
            ));
        }
        let bytes =
            serde_json::to_vec(&event).map_err(|e| StoreError::MalformedState(e.to_string()))?;
        if bytes.len() > MAX_EVENT_BYTES {
            return Err(StoreError::MalformedState(
                "workflow event exceeds limit".into(),
            ));
        }
        events.push(event);
        ExecutionView::replay(&self.definition.graph, self.execution, &events)
            .map_err(StoreError::MalformedState)?;
        match self
            .store
            .atomic_create(format!("{}/{seq:08}.json", self.directory()), &bytes)
        {
            Err(StoreError::Io { source, .. }) if source.kind() == io::ErrorKind::AlreadyExists => {
                Err(StoreError::MalformedState(
                    "another writer advanced the workflow".into(),
                ))
            }
            other => other,
        }
    }
}
