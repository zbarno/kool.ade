use super::*;
use crate::artifacts::planning_store::{PlanningStore, StoreMode};

/// Exercises the production egui canvas and node inspector with the actual
/// compiler fixture. A reducer test cannot verify rendered source selection.
/// Uses a fresh private temp store and in-memory frames, with no display service.
#[test]
fn executable_workflow_graph_click_opens_the_matching_python_span() {
    let temp = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), temp.path(), StoreMode::ManagedLocal);
    let key = DefinitionKey {
        task_intent: uuid::Uuid::new_v4(),
        phase: SourceFile::Planning,
        version: std::num::NonZeroU32::MIN,
    };
    StoredDefinition::create(
        &store,
        key,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/planning.py"
        )),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/compiled.json"
        )),
    )
    .unwrap();
    let definition = StoredDefinition::load(&store, key).unwrap();
    let ctx = egui::Context::default();
    let frame = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 500.),
                )),
                events,
                ..Default::default()
            },
            |ui| render(ui, egui::Id::new(key.task_intent), &definition, None),
        );
        output.textures_delta.clear();
        output
    };
    let first = frame(vec![]);
    let label = "Approval\nReview the discovery result";
    let center = first
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() / 2.)
            }
            _ => None,
        })
        .expect("approval node displayed");
    for pressed in [true, false] {
        let _ = frame(vec![
            egui::Event::PointerMoved(center),
            egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]);
    }
    let frame = frame(vec![]);
    assert!(frame.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text)
        if text.galley.text().starts_with("w.approval(") && text.galley.text().ends_with("depends_on=[discovery],\n)"))));
}
