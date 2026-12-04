//! Immutable geometry for a recorded task-group expansion. Live state changes only the labels.
use super::GroupMember;
use std::collections::{BTreeMap, VecDeque};

pub(super) struct Diagram {
    pub members: BTreeMap<String, GroupMember>,
    pub rects: Vec<egui::Rect>,
    pub edges: Vec<(usize, usize)>,
    pub size: egui::Vec2,
}

impl Diagram {
    pub(super) fn new(members: BTreeMap<String, GroupMember>) -> Result<Self, String> {
        let ids: BTreeMap<_, _> = members
            .keys()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let mut edges = Vec::new();
        for (i, member) in members.values().enumerate() {
            for requirement in &member.dependencies {
                let from = *ids
                    .get(requirement.as_str())
                    .ok_or("Unknown child dependency")?;
                edges.push((from, i));
            }
            // A parent waits for its subtasks. External parents are outside this diagram.
            if let Some(parent) = member.parent.as_deref().and_then(|id| ids.get(id)) {
                edges.push((i, *parent));
            }
        }
        edges.sort_unstable();
        edges.dedup();
        let mut incoming = vec![0usize; members.len()];
        let mut outgoing = vec![Vec::new(); members.len()];
        for &(from, to) in &edges {
            outgoing[from].push(to);
            incoming[to] += 1;
        }
        let mut ready: VecDeque<_> = (0..members.len()).filter(|&i| incoming[i] == 0).collect();
        let mut columns = vec![0usize; members.len()];
        let mut visited = 0;
        while let Some(from) = ready.pop_front() {
            visited += 1;
            for &to in &outgoing[from] {
                columns[to] = columns[to].max(columns[from] + 1);
                incoming[to] -= 1;
                if incoming[to] == 0 {
                    ready.push_back(to);
                }
            }
        }
        if visited != members.len() {
            return Err("Task dependencies contain a cycle.".into());
        }
        let mut heights = vec![0usize; columns.iter().max().copied().unwrap_or(0) + 1];
        let pitch = egui::vec2(204., 54.);
        let rects = columns
            .into_iter()
            .map(|column| {
                let row = heights[column];
                heights[column] += 1;
                egui::Rect::from_min_size(
                    egui::pos2(column as f32 * pitch.x, row as f32 * pitch.y),
                    egui::vec2(174., 42.),
                )
            })
            .collect();
        let size = egui::vec2(
            heights.len() as f32 * pitch.x,
            heights.into_iter().max().unwrap_or(1).max(1) as f32 * pitch.y,
        );
        Ok(Self {
            members,
            rects,
            edges,
            size,
        })
    }
}
