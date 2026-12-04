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

/// Exercise the production graph inspector with the real planning definition.
/// A graph-only check cannot show that selecting a review node renders both
/// roles and the configured bound. One headless frame uses a temporary store.
#[test]
fn selected_review_node_displays_the_compiled_remediation_loop() {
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
            "/tests/fixtures/executable-workflow/feature-planning.py"
        )),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-planning.json"
        )),
    )
    .unwrap();
    let definition = StoredDefinition::load(&store, key).unwrap();
    let id = egui::Id::new(key.task_intent);
    let ctx = egui::Context::default();
    ctx.data_mut(|data| {
        data.insert_temp(
            id.with(("selected", definition.graph.digest())),
            "review_plan".to_owned(),
        )
    });
    let mut frame = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            ..Default::default()
        },
        |ui| render(ui, id, &definition, None),
    );
    frame.textures_delta.clear();
    let labels: Vec<_> = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect();
    for label in [
        "Review",
        "Remediation",
        "Planned review loop · up to 3 attempts",
        "Reviewer: independent plan reviewer · Remediation: manager",
    ] {
        assert!(labels.contains(&label), "missing {label}");
    }
}
