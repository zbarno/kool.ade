//! Compare validated IR by stable identity. A textual match never establishes result reuse.
use super::super::{NodeType, StoredDefinition};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    pub moved: Vec<String>,
    pub new_approvals: Vec<String>,
    /// Prior nodes whose execution contract or upstream dependencies changed.
    pub affected_prior_nodes: BTreeSet<String>,
}

pub fn compare(before: &StoredDefinition, after: &StoredDefinition) -> Changes {
    let mut result = Changes::default();
    let old_source = before.source();
    let new_source = after.source();
    fn nodes(d: &StoredDefinition) -> BTreeMap<&str, &super::super::Node> {
        d.graph
            .nodes()
            .iter()
            .map(|node| (node.node_id.as_str(), node))
            .collect()
    }
    let old = nodes(before);
    let new = nodes(after);
    for key in old
        .keys()
        .chain(new.keys())
        .copied()
        .collect::<BTreeSet<_>>()
    {
        let label = |n: &super::super::Node| format!("{} ({key})", n.display_name);
        if let Some(node) = new.get(key)
            && node.node_type == NodeType::Approval
            && old.get(key).is_none_or(|prior| {
                prior.node_type != NodeType::Approval || prior.arguments != node.arguments
            })
        {
            result.new_approvals.push(label(node));
        }
        if let Some(prior) = old.get(key)
            && (before.graph.template() != after.graph.template()
                || new.get(key).is_none_or(|next| {
                    next.node_type != prior.node_type || next.arguments != prior.arguments
                }))
        {
            result.affected_prior_nodes.insert(key.to_owned());
        }
        match (old.get(key), new.get(key)) {
            (Some(a), Some(b)) => {
                if a.node_type != b.node_type
                    || a.display_name != b.display_name
                    || a.arguments != b.arguments
                    || old_source.excerpt(&a.span) != new_source.excerpt(&b.span)
                {
                    result.changed.push(label(b));
                }
                if a.span.start != b.span.start
                    || before.graph.levels()[key] != after.graph.levels()[key]
                {
                    result.moved.push(label(b));
                }
            }
            (Some(a), None) => result.removed.push(label(a)),
            (None, Some(b)) => result.added.push(label(b)),
            _ => unreachable!(),
        }
    }
    fn edges(d: &StoredDefinition) -> BTreeMap<&str, &super::super::Edge> {
        d.graph
            .edges()
            .iter()
            .map(|e| (e.edge_id.as_str(), e))
            .collect()
    }
    let old = edges(before);
    let new = edges(after);
    for key in old
        .keys()
        .chain(new.keys())
        .copied()
        .collect::<BTreeSet<_>>()
    {
        let label = |e: &super::super::Edge| format!("Connection · {} → {}", e.from, e.to);
        match (old.get(key), new.get(key)) {
            (Some(a), Some(b))
                if a.from != b.from || a.to != b.to || a.edge_type != b.edge_type =>
            {
                result
                    .affected_prior_nodes
                    .extend([a.to.clone(), b.to.clone()]);
                result.changed.push(label(b));
            }
            (Some(a), None) => {
                result.affected_prior_nodes.insert(a.to.clone());
                result.removed.push(label(a));
            }
            (None, Some(b)) => {
                result.affected_prior_nodes.insert(b.to.clone());
                result.added.push(label(b));
            }
            _ => {}
        }
    }
    // Follow dependencies in the revised graph. Removing an old dependency
    // already seeded its former destination above.
    let mut nodes = after.graph.nodes().iter().collect::<Vec<_>>();
    nodes.sort_by_key(|node| after.graph.levels()[&node.node_id]);
    let mut downstream = BTreeMap::<&str, Vec<&str>>::new();
    for edge in after.graph.edges() {
        downstream.entry(&edge.from).or_default().push(&edge.to);
    }
    for node in nodes {
        if result.affected_prior_nodes.contains(&node.node_id)
            && let Some(children) = downstream.get(node.node_id.as_str())
        {
            result
                .affected_prior_nodes
                .extend(children.iter().map(|id| (*id).to_owned()));
        }
    }
    result
        .affected_prior_nodes
        .retain(|node| before.graph.levels().contains_key(node));
    result
}
