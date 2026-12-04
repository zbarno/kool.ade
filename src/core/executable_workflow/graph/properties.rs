//! Exercise the structural decoder directly with reproducible bounded DAGs.
use super::*;
use crate::core::executable_workflow::SourceFile;
use serde_json::json;

fn edge(from: &str, to: &str, kind: &str) -> Value {
    json!({"from":from, "to":to, "edge_type":kind, "edge_id":format!("{from}.{to}")})
}

#[test]
fn bounded_graphs_preserve_longest_paths_and_reject_injected_cycles() {
    let source = WorkflowSource::new(SourceFile::Planning, "x");
    let span = json!({"file":"planning.py","source_digest":source.digest(),
        "start":{"line":1,"column":0},"end":{"line":1,"column":1}});
    for seed in 1u64..=64 {
        let count = 4 + seed as usize % 24;
        let ids: Vec<_> = (0..count).rev().map(|i| format!("n{i}")).collect();
        let mut generator = seed;
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut levels = vec![0; count];
        let mut leaves = vec![true; count];
        for child in 0..count {
            let terminal = child == count - 1;
            let node_type = if terminal {
                "complete"
            } else if child.is_multiple_of(3) {
                "approval"
            } else {
                "activity"
            };
            nodes.push(
                json!({"node_id":ids[child],"node_type":node_type,"arguments":{},
                "display_name":ids[child],"span":span}),
            );
            let parents: Vec<_> = (0..child)
                .filter(|&parent| {
                    // A fixed PRNG keeps a failing topology reproducible by seed.
                    generator ^= generator << 13;
                    generator ^= generator >> 7;
                    generator ^= generator << 17;
                    if terminal {
                        leaves[parent]
                    } else {
                        child == 1 || generator.is_multiple_of(5)
                    }
                })
                .collect();
            for &parent in &parents {
                leaves[parent] = false;
                levels[child] = levels[child].max(levels[parent] + 1);
                let kind = if parent.is_multiple_of(3) {
                    "approval"
                } else if parents.len() > 1 {
                    "join"
                } else {
                    "dependency"
                };
                edges.push(edge(&ids[parent], &ids[child], kind));
            }
        }
        let mut candidate = json!({"name":"bounded","template":"fixture","schema_version":1,
            "source_digest":source.digest(),"nodes":nodes,"edges":edges});
        let parse = |value: &Value| {
            PlannedGraph::from_compiler(&serde_json::to_vec(value).unwrap(), &source)
        };
        let graph = parse(&candidate).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        for (id, expected) in ids.iter().zip(levels) {
            assert_eq!(graph.levels()[id], expected, "seed {seed}, {id}");
        }
        candidate["nodes"].as_array_mut().unwrap().reverse();
        candidate["edges"].as_array_mut().unwrap().reverse();
        assert_eq!(
            parse(&candidate).unwrap().digest(),
            graph.digest(),
            "seed {seed}"
        );
        candidate["edges"]
            .as_array_mut()
            .unwrap()
            .push(edge(&ids[1], &ids[0], "dependency"));
        assert!(
            parse(&candidate).err().is_some_and(|e| e.contains("cycle")),
            "seed {seed}"
        );
    }
}
