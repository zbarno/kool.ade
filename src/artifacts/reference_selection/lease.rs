use serde::{Deserialize, Serialize};

use super::PlannerReferenceBinding;

pub const MAX_REFERENCE_CHUNK_BYTES: usize = 8 * 1024;

/// Immutable in-memory lease prepared by the application for one Planner turn.
/// It deliberately contains no filesystem path for the provider to request.
#[derive(Debug, Clone)]
pub struct PlannerReferenceLease {
    pub binding: PlannerReferenceBinding,
    pub sha256: String,
    pub(super) generation: uuid::Uuid,
    pub(super) store: crate::artifacts::planning_store::PlanningStore,
    pub(super) bytes: std::sync::Arc<[u8]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannerReferenceChunkRequest {
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannerReferenceChunk {
    pub sha256: String,
    pub offset: usize,
    pub next_offset: usize,
    pub total_bytes: usize,
    pub text: String,
    pub complete: bool,
}

impl PlannerReferenceLease {
    pub fn total_bytes(&self) -> usize {
        self.bytes.len()
    }

    pub fn chunk(
        &self,
        request: &PlannerReferenceChunkRequest,
    ) -> Result<PlannerReferenceChunk, String> {
        super::with_current_generation(&self.store, &self.binding, self.generation, || {
            self.chunk_bytes(request)
        })
    }

    fn chunk_bytes(
        &self,
        request: &PlannerReferenceChunkRequest,
    ) -> Result<PlannerReferenceChunk, String> {
        let content = std::str::from_utf8(&self.bytes)
            .map_err(|_| "Selected Planner reference is not UTF-8 text".to_owned())?;
        if request.offset > content.len() || !content.is_char_boundary(request.offset) {
            return Err("Planner reference offset is outside the document or splits UTF-8".into());
        }
        let remaining = &content[request.offset..];
        let mut end = remaining.len().min(MAX_REFERENCE_CHUNK_BYTES);
        while !remaining.is_char_boundary(end) {
            end -= 1;
        }
        let next_offset = request.offset + end;
        Ok(PlannerReferenceChunk {
            sha256: self.sha256.clone(),
            offset: request.offset,
            next_offset,
            total_bytes: self.bytes.len(),
            text: remaining[..end].to_owned(),
            complete: next_offset == self.bytes.len(),
        })
    }
}
