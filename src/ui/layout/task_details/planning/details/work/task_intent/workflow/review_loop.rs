//! The review-loop node is a compound operation in the validated IR. Show its
//! declared roles and return path without inferring traversal from a verdict.
use crate::core::executable_workflow::Node;

pub(super) fn paint(ui: &mut egui::Ui, node: &Node, remediation_observed: bool, rereviewed: bool) {
    let args = &node.arguments;
    let (Some(reviewer), Some(remediator), Some(limit)) = (
        args.get("reviewer_role").and_then(|v| v.as_str()),
        args.get("remediation_role").and_then(|v| v.as_str()),
        args.get("max_attempts").and_then(|v| v.as_u64()),
    ) else {
        return;
    };
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = ui.visuals().text_color();
    let stroke = egui::Stroke::new(1.5, ui.visuals().widgets.noninteractive.fg_stroke.color);
    ui.label(format!("Planned review loop · up to {limit} attempts"));
    let width = ui.available_width().clamp(1.0, 400.0);
    let (area, _) = ui.allocate_exact_size(egui::vec2(width, 82.0), egui::Sense::hover());
    let painter = ui.painter_at(area);
    let center = area.center();
    let x = (width * 0.23).min(82.0);
    let left = center - egui::vec2(x, 0.0);
    let right = center + egui::vec2(x, 0.0);
    let gap = 10.0;
    for (from, to, offset) in [(left, right, -24.0), (right, left, 24.0)] {
        let stroke = if (remediation_observed && offset < 0.0) || (rereviewed && offset > 0.0) {
            egui::Stroke::new(3.0, ui.visuals().selection.stroke.color)
        } else {
            stroke
        };
        let vertical = egui::vec2(0.0, offset);
        let start = from + egui::vec2(0.0, offset.signum() * gap);
        let end = to + egui::vec2(0.0, offset.signum() * gap);
        painter.line_segment([start, from + vertical], stroke);
        painter.line_segment([from + vertical, to + vertical], stroke);
        painter.arrow(to + vertical, end - (to + vertical), stroke);
    }
    for (position, label) in [(left, "Review"), (right, "Remediation")] {
        painter.text(
            position,
            egui::Align2::CENTER_CENTER,
            label,
            font.clone(),
            color,
        );
    }
    ui.label(format!(
        "Reviewer: {} · Remediation: {}",
        reviewer.replace('_', " "),
        remediator.replace('_', " ")
    ));
}
