//! The loop returns to its validation node only after a recorded worker repair.
use crate::core::executable_workflow::{ExecutionView, Node, NodeStatus};
use egui::{Align2, FontId, Id, Rect, Stroke, Ui, pos2};

pub(super) fn paint(ui: &Ui, id: Id, rect: Rect, node: &Node, view: Option<&ExecutionView>) {
    let retries = view
        .and_then(|v| v.validation_retries.get(&node.node_id))
        .copied()
        .unwrap_or(0);
    let started = view
        .and_then(|v| v.nodes.get(&node.node_id))
        .is_some_and(|s| *s != NodeStatus::Pending);
    let limit = node
        .arguments
        .get("max_attempts")
        .and_then(serde_json::Value::as_u64);
    let label = match (started, limit) {
        (true, Some(limit)) => format!("Repair · attempt {} of {limit}", retries + 1),
        _ => "Repair and recheck".to_owned(),
    };
    let start = pos2(rect.right() - 8., rect.bottom());
    let end = pos2(rect.left() + 8., rect.bottom());
    let right = start + egui::vec2(0., 31.);
    let left = end + egui::vec2(0., 31.);
    let stroke = if retries > 0 {
        Stroke::new(2., ui.visuals().selection.stroke.color)
    } else {
        ui.visuals().widgets.noninteractive.fg_stroke
    };
    let painter = ui.painter();
    painter.line_segment([start, right], stroke);
    painter.line_segment([right, left], stroke);
    painter.arrow(left, end - left, stroke);
    painter.text(
        rect.center_bottom() + egui::vec2(0., 15.),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.),
        ui.visuals().text_color(),
    );

    let progress = ui.ctx().animate_value_with_time(id, retries as f32, 0.7);
    let fraction = progress - retries.saturating_sub(1) as f32;
    if retries > 0 && (0.0..1.0).contains(&fraction) {
        let segments = [(start, right), (right, left), (left, end)];
        let distance = fraction * (2. * start.distance(right) + right.distance(left));
        let mut elapsed = 0.;
        for (a, b) in segments {
            let length = a.distance(b);
            if distance <= elapsed + length {
                painter.circle_filled(a.lerp(b, (distance - elapsed) / length), 4., stroke.color);
                break;
            }
            elapsed += length;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::planning_store::{PlanningStore, StoreMode};
    use crate::core::executable_workflow::{DefinitionKey, NodeType, SourceFile, StoredDefinition};
    use uuid::Uuid;

    #[test]
    fn repair_loop_canvas_shows_the_observed_attempt() {
        let temp = tempfile::tempdir().unwrap();
        let store = PlanningStore::new(Uuid::new_v4(), temp.path(), StoreMode::ManagedLocal);
        let key = DefinitionKey {
            task_intent: Uuid::new_v4(),
            phase: SourceFile::Implementation,
            version: std::num::NonZeroU32::MIN,
        };
        StoredDefinition::create(
            &store,
            key,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/executable-workflow/feature-implementation.py"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/executable-workflow/feature-implementation.json"
            )),
        )
        .unwrap();
        let definition = StoredDefinition::load(&store, key).unwrap();
        let node = definition
            .graph
            .nodes()
            .iter()
            .find(|n| n.node_type == NodeType::RepairLoop)
            .unwrap();
        let mut view = ExecutionView::replay(&definition.graph, Uuid::new_v4(), &[]).unwrap();
        let context = egui::Context::default();
        let frame = |view: &ExecutionView| {
            context.run_ui(Default::default(), |ui| {
                paint(
                    ui,
                    Id::new("repair"),
                    Rect::from_min_size(pos2(20., 20.), egui::vec2(152., 50.)),
                    node,
                    Some(view),
                )
            })
        };
        let displays = |mut output: egui::FullOutput, label: &str| {
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()==label))
        };
        assert!(displays(frame(&view), "Repair and recheck"));
        view.nodes.insert(node.node_id.clone(), NodeStatus::Waiting);
        let limit = node.arguments["max_attempts"].as_u64().unwrap();
        assert!(displays(
            frame(&view),
            &format!("Repair · attempt 1 of {limit}")
        ));
        view.validation_retries.insert(node.node_id.clone(), 1);
        view.nodes.insert(node.node_id.clone(), NodeStatus::Running);
        assert!(displays(
            frame(&view),
            &format!("Repair · attempt 2 of {limit}")
        ));
    }
}
