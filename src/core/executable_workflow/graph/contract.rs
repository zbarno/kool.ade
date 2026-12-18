//! Static data-flow contract for the generated Feature phases. An accepted
//! definition still needs a bound execution, reviewed artifacts and receipts.
mod implementation;
mod planning;

use super::super::SourceFile;
use super::{Candidate, Node, NodeType, valid_id};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Product {
    Intent,
    Request,
    Context,
    Specification,
    Plan,
    ReviewedPlan,
    ApprovedPlan,
    Receipt,
    Workspace,
    TaskGraph,
    ImplementedWork,
    ValidatedWork,
    ReviewEvidence,
    QaEvidence,
    Reconciliation,
    PullRequest,
    HostedChecks,
}

type Outputs = BTreeMap<&'static str, Product>;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Reference {
    Input { workflow_input: String },
    Output { node: String, output: String },
}

struct Inputs<'a> {
    phase: SourceFile,
    nodes: &'a BTreeMap<&'a str, &'a Node>,
    upstream: &'a BTreeSet<&'a str>,
    outputs: &'a BTreeMap<&'a str, Outputs>,
}

impl Inputs<'_> {
    fn resolve(&self, value: &Value) -> Result<Product, String> {
        let reference =
            serde_json::from_value(value.clone()).map_err(|_| "expected a typed reference")?;
        match reference {
            Reference::Input { workflow_input } => match (self.phase, workflow_input.as_str()) {
                (SourceFile::Planning, "task_intent") => Ok(Product::Intent),
                (SourceFile::Planning, "request") => Ok(Product::Request),
                (SourceFile::Implementation, "approved_plan") => Ok(Product::ApprovedPlan),
                _ => Err("unknown workflow input".into()),
            },
            Reference::Output { node, output } => {
                if !self.upstream.contains(node.as_str()) {
                    return Err("output must come from a dependency".into());
                }
                self.outputs
                    .get(node.as_str())
                    .and_then(|fields| fields.get(output.as_str()))
                    .copied()
                    .ok_or_else(|| "unknown workflow node output".into())
            }
        }
    }

    fn require(&self, value: &Value, product: Product) -> Result<(), String> {
        if self.resolve(value)? != product {
            return Err("wrong artifact type for workflow input".into());
        }
        Ok(())
    }

    fn fields(&self, value: &Value, required: &[(&str, Product)]) -> Result<(), String> {
        let fields = value
            .as_object()
            .ok_or("expected named artifact references")?;
        if fields.len() != required.len() {
            return Err("unexpected workflow input or output fields".into());
        }
        for (name, product) in required {
            self.require(
                fields.get(*name).ok_or("missing artifact reference")?,
                *product,
            )?;
        }
        Ok(())
    }
}

impl Node {
    fn arguments_exactly(&self, names: &[&str]) -> bool {
        self.arguments.len() == names.len()
            && names.iter().all(|key| self.arguments.contains_key(*key))
    }
}

pub(super) fn validate(
    graph: &Candidate,
    levels: &BTreeMap<String, usize>,
    phase: SourceFile,
) -> Result<(), String> {
    if phase == SourceFile::Implementation
        && graph
            .nodes
            .iter()
            .filter(|node| node.node_type == NodeType::Complete)
            .count()
            != 1
    {
        return Err("feature-implementation-v1 requires exactly one Complete node".into());
    }
    if !valid_id(&graph.name) {
        return Err("invalid workflow name".into());
    }
    let indexed = graph
        .nodes
        .iter()
        .map(|node| (node.node_id.as_str(), node))
        .collect();
    let mut nodes: Vec<_> = graph.nodes.iter().collect();
    nodes.sort_by_key(|node| levels[&node.node_id]);
    let mut ancestors: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut outputs = BTreeMap::new();
    for node in nodes {
        let mut upstream = BTreeSet::new();
        for edge in graph.edges.iter().filter(|e| e.to == node.node_id) {
            upstream.insert(edge.from.as_str());
            upstream.extend(ancestors[edge.from.as_str()].iter().copied());
        }
        let inputs = Inputs {
            phase,
            upstream: &upstream,
            nodes: &indexed,
            outputs: &outputs,
        };
        let fields = match phase {
            SourceFile::Planning => node.planning_outputs(&inputs),
            SourceFile::Implementation => node.implementation_outputs(&inputs),
        }
        .map_err(|error| format!("{}: {error}", node.node_id))?;
        outputs.insert(node.node_id.as_str(), fields);
        ancestors.insert(node.node_id.as_str(), upstream);
    }
    if phase == SourceFile::Implementation {
        implementation::validate_dispatch_shape(graph)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
