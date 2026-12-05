use super::*;
use crate::core::executable_workflow::Transition;

/// Drives real egui controls with pointer events. Clock-only tests cannot prove
/// that button selection updates the prefix used by the graph. Uses in-memory
/// frames and synthetic recorded timestamps, without a window or provider.
#[test]
fn replay_buttons_select_recorded_prefixes_and_return_to_live() {
    let ctx = egui::Context::default();
    let start = chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let observations: Vec<_> = (1..=3)
        .map(|sequence| ObservedEvent {
            schema_version: 1,
            execution: uuid::Uuid::nil(),
            graph_digest: "d".repeat(64),
            sequence,
            observed_at: start + chrono::Duration::seconds(sequence as i64 * 60),
            transition: Transition::Activated,
        })
        .collect();
    let frame = |events| {
        let mut position = None;
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(720., 240.),
                )),
                events,
                ..Default::default()
            },
            |ui| position = paint(ui, egui::Id::new("replay"), &observations),
        );
        frame.textures_delta.clear();
        (position, frame.shapes)
    };
    let click = |label: &str| {
        let (_, shapes) = frame(vec![]);
        let pos = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() / 2.)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing replay control {label}"));
        let mut result = None;
        for pressed in [true, false] {
            result = frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ])
            .0;
        }
        result
    };
    assert_eq!(frame(vec![]).0, None);
    assert_eq!(click("Replay"), Some(3));
    assert_eq!(click("Previous event"), Some(2));
    let (_, shapes) = frame(vec![]);
    assert!(
        shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t)
        if t.galley.text().contains("60 s from first event")))
    );
    assert_eq!(click("Next event"), Some(3));
    assert_eq!(click("Play"), Some(0));
    assert_eq!(click("Pause"), Some(0));
    assert_eq!(click("Next event"), Some(1));
    assert_eq!(click("Live"), None);
}
