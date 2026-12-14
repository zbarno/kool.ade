use crate::ui::{Surface, task_detail};

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    ticket: &str,
    runtime: &task_detail::RuntimeCapabilityView,
    revision: u64,
) {
    paint_with_dispatch(ui, ticket, runtime, revision, |command| {
        surface.dispatch(command);
    });
}

fn paint_with_dispatch(
    ui: &mut egui::Ui,
    ticket: &str,
    runtime: &task_detail::RuntimeCapabilityView,
    revision: u64,
    mut dispatch: impl FnMut(crate::ui::ApplicationCommand),
) {
    let prepared_ids = runtime
        .prepared_dependencies
        .iter()
        .map(|dependency| dependency.request_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let custom = runtime
        .targets
        .iter()
        .filter(|target| target.target_id.starts_with("user-target-"))
        .collect::<Vec<_>>();
    let detected = runtime
        .targets
        .iter()
        .filter(|target| !target.target_id.starts_with("user-target-"))
        .collect::<Vec<_>>();

    ui.label(egui::RichText::new("Select the project runtime target").strong());
    let custom_labels = disambiguated_target_labels(&custom);
    for (target, label) in custom.into_iter().zip(custom_labels) {
        target_choice(
            ui,
            ticket,
            target,
            &format!("Custom · {label}"),
            &prepared_ids,
            revision,
            &mut dispatch,
        );
    }
    if !detected.is_empty() {
        let detected_labels = disambiguated_target_labels(&detected);
        let selected_name = detected
            .iter()
            .zip(&detected_labels)
            .find(|(target, _)| target.selected)
            .map(|(_, label)| format!(" · selected: {label}"))
            .unwrap_or_default();
        egui::CollapsingHeader::new(format!(
            "Detected targets ({}){selected_name}",
            detected.len()
        ))
        .id_salt(("detected_runtime_targets", ticket))
        .show(ui, |ui| {
            for (target, label) in detected.into_iter().zip(detected_labels) {
                target_choice(
                    ui,
                    ticket,
                    target,
                    &format!("Detected · {label}"),
                    &prepared_ids,
                    revision,
                    &mut dispatch,
                );
            }
        });
    }
}

fn target_choice(
    ui: &mut egui::Ui,
    ticket: &str,
    target: &task_detail::RuntimeTargetChoice,
    label: &str,
    prepared_ids: &std::collections::BTreeSet<&str>,
    revision: u64,
    dispatch: &mut impl FnMut(crate::ui::ApplicationCommand),
) {
    let prepared_count = target
        .required_dependencies
        .iter()
        .filter(|id| prepared_ids.contains(id.as_str()))
        .count();
    let dependency_suffix = if target.required_dependencies.is_empty() {
        String::new()
    } else {
        format!(
            " · {prepared_count}/{} prepared dependenc{}",
            target.required_dependencies.len(),
            if target.required_dependencies.len() == 1 {
                "y"
            } else {
                "ies"
            }
        )
    };
    let label = format!("{label}{dependency_suffix}");
    if ui
        .push_id(("runtime_target_choice", ticket, &target.target_id), |ui| {
            ui.selectable_label(target.selected, label)
        })
        .inner
        .clicked()
    {
        dispatch(crate::ui::ApplicationCommand::TaskDetail(
            task_detail::Command::SelectRuntimeTarget {
                ticket: ticket.to_owned(),
                target_id: target.target_id.clone(),
                expected_manifest_revision: revision,
            },
        ));
    }
}

pub(super) fn disambiguated_dependency_labels(
    dependencies: &[task_detail::PreparedDependencyChoice],
) -> Vec<String> {
    dependencies
        .iter()
        .enumerate()
        .map(|(index, dependency)| {
            let duplicate = dependencies
                .iter()
                .filter(|other| other.label == dependency.label)
                .count()
                > 1;
            if duplicate {
                format!(
                    "{} · cache {}",
                    dependency.label,
                    short_safe_id(&dependency.request_id, index)
                )
            } else {
                dependency.label.clone()
            }
        })
        .collect()
}

fn disambiguated_target_labels(targets: &[&task_detail::RuntimeTargetChoice]) -> Vec<String> {
    targets
        .iter()
        .enumerate()
        .map(|(index, target)| {
            let duplicate = targets
                .iter()
                .filter(|other| other.label == target.label)
                .count()
                > 1;
            if duplicate {
                format!(
                    "{} · {}",
                    target.label,
                    short_safe_id(&target.target_id, index)
                )
            } else {
                target.label.clone()
            }
        })
        .collect()
}

fn short_safe_id(value: &str, fallback: usize) -> String {
    let uuid_part = value
        .strip_prefix("dependency-")
        .or_else(|| value.strip_prefix("user-target-"))
        .or_else(|| value.strip_prefix("target-"))
        .unwrap_or(value);
    if let Ok(uuid) = uuid::Uuid::parse_str(uuid_part) {
        format!("{}-{:02}", &uuid.simple().to_string()[..8], fallback + 1)
    } else {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut hasher);
        format!("{:08x}-{:02}", hasher.finish() as u32, fallback + 1)
    }
}

#[cfg(test)]
#[path = "target_picker_tests.rs"]
mod tests;
