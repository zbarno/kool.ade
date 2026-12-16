use super::*;

#[test]
// Production boundary: Task Details target buttons dispatch the selected ID
// with the current manifest revision. A model test cannot prove rendered UI
// dispatch. In-process egui only; no Docker, SSH, network, or credentials.
fn inline_custom_choice_dispatches_explicit_target_and_revision() {
    let context = egui::Context::default();
    let runtime = runtime_with_many_detected_targets();
    let mut command = None;
    let mut output = frame(&context, &runtime, &mut command, Vec::new());
    let target_label = "Custom · LinuxDesktop · .";
    assert!(text_position(&output, target_label).is_some());
    let selected_label =
        disambiguated_target_labels(&runtime.targets[1..2].iter().collect::<Vec<_>>());
    assert!(output_text(&output).contains(&format!(
        "Detected targets (20) · selected: {}",
        selected_label[0]
    )));
    assert!(text_position(&output, "Detected · LinuxDesktop · .").is_none());

    let position = text_position(&output, target_label).unwrap();
    output = frame(
        &context,
        &runtime,
        &mut command,
        vec![
            egui::Event::PointerMoved(position),
            pointer_button(position, true),
            pointer_button(position, false),
        ],
    );
    let _ = output;
    assert!(matches!(
        command,
        Some(crate::ui::ApplicationCommand::TaskDetail(
            task_detail::Command::SelectRuntimeTarget {
                ref ticket,
                ref target_id,
                expected_manifest_revision: 17,
            }
        )) if ticket == "fixture-ticket" && target_id == "user-target-saved"
    ));
}

#[test]
fn duplicate_detected_target_dispatches_the_clicked_id_and_revision() {
    let context = egui::Context::default();
    context.all_styles_mut(|style| style.animation_time = 0.0);
    let mut runtime = runtime_with_many_detected_targets();
    runtime.targets.truncate(3);
    runtime.targets[1] = choice("target-a1b2c3d4-1111-4111-8111-111111111111", "Linux");
    runtime.targets[2] = choice("target-e5f6a7b8-2222-4222-8222-222222222222", "Linux");
    runtime.targets[1].selected = true;
    let labels = disambiguated_target_labels(&runtime.targets[1..].iter().collect::<Vec<_>>());
    assert_ne!(labels[0], labels[1]);
    let mut command = None;
    let collapsed = frame(&context, &runtime, &mut command, Vec::new());
    assert!(
        output_text(&collapsed)
            .contains(&format!("Detected targets (2) · selected: {}", labels[0]))
    );
    let header = text_center_starting_with(&collapsed, "Detected targets (2)").unwrap();
    frame(
        &context,
        &runtime,
        &mut command,
        vec![
            egui::Event::PointerMoved(header),
            pointer_button(header, true),
            pointer_button(header, false),
        ],
    );
    frame(&context, &runtime, &mut command, Vec::new());
    let expanded = frame(&context, &runtime, &mut command, Vec::new());
    let first_label = format!("Detected · {}", labels[0]);
    let wanted = format!("Detected · {}", labels[1]);
    assert!(text_center(&expanded, &first_label).is_some());
    let position = text_center(&expanded, &wanted).unwrap();
    frame(
        &context,
        &runtime,
        &mut command,
        vec![
            egui::Event::PointerMoved(position),
            pointer_button(position, true),
            pointer_button(position, false),
        ],
    );
    assert!(matches!(
        command,
        Some(crate::ui::ApplicationCommand::TaskDetail(
            task_detail::Command::SelectRuntimeTarget {
                ref ticket,
                ref target_id,
                expected_manifest_revision: 17,
            }
        )) if ticket == "fixture-ticket" && target_id == "target-e5f6a7b8-2222-4222-8222-222222222222"
    ));
}

#[test]
fn duplicate_prepared_dependency_labels_use_uuid_hex_without_dependency_prefix() {
    let labels = disambiguated_dependency_labels(&[
        task_detail::PreparedDependencyChoice {
            request_id: "dependency-a1b2c3d4-1111-4111-8111-111111111111".into(),
            label: "Cargo dependency · serde".into(),
        },
        task_detail::PreparedDependencyChoice {
            request_id: "dependency-e5f6a7b8-2222-4222-8222-222222222222".into(),
            label: "Cargo dependency · serde".into(),
        },
    ]);
    assert_ne!(labels[0], labels[1]);
    assert!(labels[0].contains("cache a1b2c3d4-01"));
    assert!(labels[1].contains("cache e5f6a7b8-02"));
    assert!(labels.iter().all(|label| !label.contains("dependency-")));
}

#[test]
fn duplicate_custom_target_labels_are_disambiguated_safely() {
    let labels = disambiguated_target_labels(&[
        &choice("user-target-11223344-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "Linux"),
        &choice("user-target-55667788-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "Linux"),
    ]);
    assert_eq!(labels, ["Linux · 11223344-01", "Linux · 55667788-02"]);
}

#[test]
fn duplicate_custom_target_prefixes_are_disambiguated_by_ordinal() {
    let labels = disambiguated_target_labels(&[
        &choice("user-target-11223344-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "Linux"),
        &choice("user-target-11223344-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "Linux"),
    ]);
    assert_eq!(labels, ["Linux · 11223344-01", "Linux · 11223344-02"]);
}

#[test]
fn one_prepared_dependency_uses_singular_grammar() {
    let context = egui::Context::default();
    let mut runtime = runtime_with_many_detected_targets();
    runtime.targets[0].required_dependencies =
        vec!["dependency-a1b2c3d4-1111-4111-8111-111111111111".into()];
    runtime.prepared_dependencies = vec![task_detail::PreparedDependencyChoice {
        request_id: "dependency-a1b2c3d4-1111-4111-8111-111111111111".into(),
        label: "serde".into(),
    }];
    let output = frame(&context, &runtime, &mut None, Vec::new());
    assert!(output_text(&output).contains("1/1 prepared dependency"));
    assert!(!output_text(&output).contains("1/1 prepared dependencies"));
}

fn runtime_with_many_detected_targets() -> task_detail::RuntimeCapabilityView {
    let mut targets = vec![choice("user-target-saved", "LinuxDesktop · .")];
    targets.extend((0..20).map(|index| choice(&format!("detected-{index}"), "LinuxDesktop · .")));
    targets[1].selected = true;
    task_detail::RuntimeCapabilityView {
        source_sha: Some("fixture-source".into()),
        languages: Vec::new(),
        frameworks: Vec::new(),
        manifest_revision: Some(17),
        selected_target_id: None,
        targets,
        prepared_dependencies: Vec::new(),
        legacy_test_retry: None,
        message: None,
    }
}

fn choice(target_id: &str, label: &str) -> task_detail::RuntimeTargetChoice {
    task_detail::RuntimeTargetChoice {
        target_id: target_id.into(),
        label: label.into(),
        detected_language: None,
        app_surface: crate::project_runtime::AppSurface::LinuxDesktop,
        selected: false,
        state: "Failed".into(),
        recipes: String::new(),
        required_dependencies: Vec::new(),
        diagnostics: Vec::new(),
        qa_applicability: crate::project_runtime_capability::QaApplicability::Visual,
    }
}

fn frame(
    context: &egui::Context,
    runtime: &task_detail::RuntimeCapabilityView,
    command: &mut Option<crate::ui::ApplicationCommand>,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 1200.0),
            )),
            events,
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                paint_with_dispatch(ui, "fixture-ticket", runtime, 17, |next| {
                    *command = Some(next)
                });
            });
        },
    );
    output.textures_delta.clear();
    output
}

fn output_text(output: &egui::FullOutput) -> String {
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn text_position(output: &egui::FullOutput, expected: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == expected => Some(text.pos),
        _ => None,
    })
}

fn text_center_starting_with(output: &egui::FullOutput, prefix: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text().starts_with(prefix) => {
            Some(text.pos + text.galley.size() * 0.5)
        }
        _ => None,
    })
}

fn text_center(output: &egui::FullOutput, expected: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == expected => {
            Some(text.pos + text.galley.size() * 0.5)
        }
        _ => None,
    })
}

fn pointer_button(position: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}
