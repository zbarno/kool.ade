//! Capability policy for the initial planning demonstration. No repository,
//! implementation, publication or real plan-approval capability is registered.
use super::{NodeType, PlannedGraph};
use serde::Deserialize;

pub const TEMPLATE: &str = "fixture-planning-v1";
pub const CAPABILITY: &str = "fixture.discover";
pub const APPROVAL: &str = "fixture_review";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscoveryArgs {
    capability: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GateArgs {
    kind: String,
    subject: OutputRef,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputRef {
    node: String,
    output: String,
}

/// A verified three-step graph. The IDs come from the graph rather than
/// template positions so its projection and dispatch share the same identity.
#[derive(Debug)]
pub struct DiscoveryPlan<'a> {
    pub discover: &'a str,
    pub approve: &'a str,
    pub complete: &'a str,
}

impl<'a> DiscoveryPlan<'a> {
    pub fn validate(graph: &'a PlannedGraph) -> Result<Self, String> {
        if graph.template() != TEMPLATE || graph.nodes().len() != 3 || graph.edges().len() != 2 {
            return Err("expected the discovery, review and completion template".into());
        }
        let node = |kind| {
            graph
                .nodes()
                .iter()
                .find(|n| n.node_type == kind)
                .ok_or_else(|| format!("missing {kind:?} node"))
        };
        let activity = node(NodeType::Activity)?;
        let gate = node(NodeType::Approval)?;
        let terminal = node(NodeType::Complete)?;
        let args: DiscoveryArgs = serde_json::from_value(serde_json::json!(activity.arguments))
            .map_err(|_| "discovery requires exactly one capability")?;
        let approval: GateArgs = serde_json::from_value(serde_json::json!(gate.arguments))
            .map_err(|_| "approval requires its kind and the discovery output reference")?;
        if args.capability != CAPABILITY
            || !terminal.arguments.is_empty()
            || approval.kind != APPROVAL
            || approval.subject.node != activity.node_id
            || approval.subject.output != "artifact_ref"
        {
            return Err(
                "workflow capabilities or approval subject differ from the assigned template"
                    .into(),
            );
        }
        let connects =
            |from: &str, to: &str| graph.edges().iter().any(|e| e.from == from && e.to == to);
        if !connects(&activity.node_id, &gate.node_id)
            || !connects(&gate.node_id, &terminal.node_id)
        {
            return Err("discovery must precede review and review must precede completion".into());
        }
        Ok(Self {
            discover: &activity.node_id,
            approve: &gate.node_id,
            complete: &terminal.node_id,
        })
    }
}

mod execution;
pub use execution::{DiscoveryProgress, advance, approve};
