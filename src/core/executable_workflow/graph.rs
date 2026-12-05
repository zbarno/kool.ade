//! The compiler is outside the controller trust boundary. Only a structurally
//! checked candidate can be projected. Displayability grants no dispatch rights.
mod contract;
use super::{SourceSpan, WorkflowSource};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeType {
    Activity,
    Agent,
    Approval,
    Complete,
    ReviewLoop,
    RepairLoop,
    TaskGroup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeType {
    Dependency,
    Conditional,
    LoopBack,
    Join,
    Error,
    Approval,
    Cancellation,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub node_id: String,
    pub node_type: NodeType,
    pub display_name: String,
    pub arguments: BTreeMap<String, Value>,
    pub span: SourceSpan,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub edge_id: String,
    pub from: String,
    pub to: String,
    pub edge_type: EdgeType,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    schema_version: u32,
    name: String,
    template: String,
    source_digest: String,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}

impl Candidate {
    fn canonical_ir(&self) -> serde_json::Result<Value> {
        let mut value = serde_json::to_value(self)?;
        value.sort_all_objects();
        Ok(value)
    }
}

pub struct PlannedGraph {
    candidate: Candidate,
    digest: String,
    levels: BTreeMap<String, usize>,
}

impl PlannedGraph {
    /// Read the compiler's bounded dependency graph and bind every span to
    /// the controller's copy of the source before exposing it to the UI.
    pub fn from_compiler(bytes: &[u8], source: &WorkflowSource<'_>) -> Result<Self, String> {
        if bytes.len() > 512 * 1024 {
            return Err("workflow compiler output exceeds limit".into());
        }
        let mut graph: Candidate = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if graph.schema_version != 1 {
            return Err(format!(
                "Unsupported workflow IR version {}. This build supports version 1.",
                graph.schema_version
            ));
        }
        if graph.source_digest != source.digest() {
            return Err("workflow source digest mismatch".into());
        }
        if graph.nodes.is_empty() || graph.nodes.len() > 128 || graph.edges.len() > 1024 {
            return Err("workflow size outside static graph limits".into());
        }
        graph
            .nodes
            .sort_unstable_by(|a, b| a.node_id.cmp(&b.node_id));
        graph
            .edges
            .sort_unstable_by(|a, b| a.edge_id.cmp(&b.edge_id));
        let levels = validate_dependencies(&graph, source)?;
        let canonical = graph.canonical_ir().map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(&canonical).map_err(|e| e.to_string())?;
        Ok(Self {
            candidate: graph,
            levels,
            digest: format!("{:x}", Sha256::digest(bytes)),
        })
    }

    /// Current authoring policy applies to new definitions. Historical replay
    /// continues to use the structural decoder and the stored graph identity.
    pub fn validate_phase_contract(&self, phase: super::SourceFile) -> Result<(), String> {
        use super::SourceFile;
        let required_phase = match self.template() {
            "feature-planning-v1" => SourceFile::Planning,
            "feature-implementation-v1" => SourceFile::Implementation,
            super::discovery::TEMPLATE if phase == SourceFile::Planning => {
                return super::discovery::DiscoveryPlan::validate(self).map(|_| ());
            }
            _ => return Err("unregistered template for this workflow phase".into()),
        };
        if phase != required_phase {
            return Err("workflow phase does not match the selected template".into());
        }
        contract::validate(&self.candidate, &self.levels, phase)
    }

    /// Validated canonical IR whose compact JSON encoding identifies this definition.
    pub fn canonical_ir(&self) -> serde_json::Result<Value> {
        self.candidate.canonical_ir()
    }

    pub fn template(&self) -> &str {
        &self.candidate.template
    }

    pub fn nodes(&self) -> &[Node] {
        &self.candidate.nodes
    }

    pub fn edges(&self) -> &[Edge] {
        &self.candidate.edges
    }

    /// Longest dependency distance from an entry node, calculated during validation.
    pub fn levels(&self) -> &BTreeMap<String, usize> {
        &self.levels
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }
}

fn validate_dependencies(
    graph: &Candidate,
    source: &WorkflowSource<'_>,
) -> Result<BTreeMap<String, usize>, String> {
    let mut remaining = BTreeMap::new();
    let mut children = BTreeMap::<&str, Vec<&str>>::new();
    for node in &graph.nodes {
        let id = node.node_id.as_str();
        if !valid_id(id) || remaining.insert(id, 0usize).is_some() {
            return Err("invalid or duplicate workflow node identifier".into());
        }
        if node.display_name.trim().is_empty()
            || node.display_name.len() > 256
            || source.excerpt(&node.span).is_none()
        {
            return Err(format!("invalid label or source mapping for node {id}"));
        }
    }
    let mut edge_ids = BTreeSet::new();
    for edge in &graph.edges {
        if edge.edge_id != format!("{}.{}", edge.from, edge.to) || !edge_ids.insert(&edge.edge_id) {
            return Err("invalid or duplicate dependency edge".into());
        }
        if !remaining.contains_key(edge.from.as_str()) {
            return Err("dependency has unknown origin".into());
        }
        *remaining
            .get_mut(edge.to.as_str())
            .ok_or("dependency has unknown destination")? += 1;
        children.entry(&edge.from).or_default().push(&edge.to);
    }
    // Earlier immutable definitions express every prerequisite as a dependency.
    // More specific edge kinds must agree with the same executable gate.
    let approvals: BTreeSet<_> = graph
        .nodes
        .iter()
        .filter(|node| node.node_type == NodeType::Approval)
        .map(|node| node.node_id.as_str())
        .collect();
    for edge in &graph.edges {
        let valid = match edge.edge_type {
            EdgeType::Dependency => true,
            EdgeType::Approval => approvals.contains(edge.from.as_str()),
            EdgeType::Join => {
                remaining[edge.to.as_str()] > 1 && !approvals.contains(edge.from.as_str())
            }
            _ => false,
        };
        if !valid {
            return Err("edge type does not match an executable prerequisite".into());
        }
    }
    let mut ready: VecDeque<_> = remaining
        .iter()
        .filter_map(|(&id, &count)| (count == 0).then_some(id))
        .collect();
    let mut levels = BTreeMap::new();
    for node in &graph.nodes {
        let has_children = children.contains_key(node.node_id.as_str());
        if has_children == (node.node_type == NodeType::Complete) {
            return Err("dependency path must end at a completion node".into());
        }
    }
    while let Some(id) = ready.pop_front() {
        let level = *levels.entry(id.to_owned()).or_insert(0);
        for child in children.get(id).into_iter().flatten() {
            let next = levels.entry((*child).to_owned()).or_insert(0);
            *next = (*next).max(level + 1);
            let count = remaining
                .get_mut(*child)
                .expect("validated edge destination");
            *count -= 1;
            if *count == 0 {
                ready.push_back(*child);
            }
        }
    }
    if remaining.values().any(|&count| count != 0) {
        return Err("cycle in workflow dependency graph".into());
    }
    Ok(levels)
}

fn valid_id(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[cfg(test)]
mod properties;
