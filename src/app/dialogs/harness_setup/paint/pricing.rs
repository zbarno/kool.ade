use crate::persistence::telemetry::pricing::{self, Billing, InputRates, ModelPrice, Schedule};
use egui::Ui;

#[derive(Clone, Default)]
struct Editor {
    revision: Option<String>,
    schedule: Schedule,
    feedback: String,
}

impl Editor {
    fn load() -> Self {
        match pricing::load() {
            Ok(schedule) => Self {
                revision: Some(schedule.revision()),
                schedule,
                feedback: String::new(),
            },
            Err(error) => Self {
                feedback: error.to_string(),
                ..Self::default()
            },
        }
    }
}

pub(super) fn paint(ui: &mut Ui) {
    egui::CollapsingHeader::new("Model API prices").show(ui, |ui| {
        let id = ui.make_persistent_id("model price editor");
        let mut editor = ui.data_mut(|d| d.remove_temp::<Editor>(id)).unwrap_or_else(Editor::load);
        if let Some(revision) = editor.revision.as_deref() {
            ui.label("Prices apply to future calls on this device. Rates are USD micros per million tokens (1,000,000 = USD 1).");
            let mut remove = None;
            for (index, row) in editor.schedule.models.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.group(|ui| {
                        for (label, value) in [("Coding tool ID", &mut row.harness), ("Provider ID", &mut row.provider), ("Model ID", &mut row.model)] {
                            ui.horizontal(|ui| { ui.label(label); ui.text_edit_singleline(value); });
                        }
                        billing(ui, &mut row.billing);
                        if ui.button("Remove model price").clicked() { remove = Some(index); }
                    });
                });
            }
            if let Some(index) = remove { editor.schedule.models.remove(index); }
            if ui.button("Add model price").clicked() {
                editor.schedule.models.push(ModelPrice { harness: String::new(), provider: String::new(), model: String::new(), billing: metered() });
            }
            if ui.add_enabled(revision != editor.schedule.revision(), egui::Button::new("Save prices")).clicked() {
                match pricing::replace(revision, &editor.schedule) {
                    Ok(()) => {
                        editor.revision = Some(editor.schedule.revision());
                        editor.feedback = "Saved model prices.".into();
                    }
                    Err(error) => editor.feedback = error.to_string(),
                }
            }
        }
        if ui.button("Reload saved prices").clicked() { editor = Editor::load(); }
        if !editor.feedback.is_empty() { ui.label(&editor.feedback); }
        ui.data_mut(|d| d.insert_temp(id, editor));
    });
}

fn metered() -> Billing {
    Billing::Metered {
        input: InputRates::Combined { rate: 0 },
        output: 0,
    }
}

fn rate(ui: &mut Ui, label: &str, value: &mut u64) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::DragValue::new(value));
    });
}

fn billing(ui: &mut Ui, billing: &mut Billing) {
    ui.horizontal_wrapped(|ui| {
        for (label, selected) in [
            ("Metered", matches!(billing, Billing::Metered { .. })),
            ("Subscription", *billing == Billing::Subscription),
            ("Local", *billing == Billing::Local),
        ] {
            if ui.selectable_label(selected, label).clicked() && !selected {
                *billing = match label {
                    "Subscription" => Billing::Subscription,
                    "Local" => Billing::Local,
                    _ => metered(),
                };
            }
        }
    });
    let Billing::Metered { input, output } = billing else {
        ui.label(
            "Marginal model API charge is zero. Subscription fees and local compute are separate.",
        );
        return;
    };
    let (regular, read, write) = match *input {
        InputRates::Combined { rate } => (rate, rate, rate),
        InputRates::Inclusive {
            regular,
            cache_read,
            cache_write,
        }
        | InputRates::Separate {
            regular,
            cache_read,
            cache_write,
        } => (regular, cache_read, cache_write),
    };
    egui::ComboBox::from_label("Input token accounting")
        .selected_text(match input {
            InputRates::Combined { .. } => "Single inclusive rate",
            InputRates::Inclusive { .. } => "Cache included in input",
            InputRates::Separate { .. } => "Cache separate from input",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(
                input,
                InputRates::Combined { rate: regular },
                "Single inclusive rate",
            );
            ui.selectable_value(
                input,
                InputRates::Inclusive {
                    regular,
                    cache_read: read,
                    cache_write: write,
                },
                "Cache included in input",
            );
            ui.selectable_value(
                input,
                InputRates::Separate {
                    regular,
                    cache_read: read,
                    cache_write: write,
                },
                "Cache separate from input",
            );
        });
    match input {
        InputRates::Combined { rate: regular } => rate(ui, "Input", regular),
        InputRates::Inclusive {
            regular,
            cache_read,
            cache_write,
        }
        | InputRates::Separate {
            regular,
            cache_read,
            cache_write,
        } => {
            rate(ui, "Ordinary input", regular);
            rate(ui, "Cache read", cache_read);
            rate(ui, "Cache write", cache_write);
        }
    }
    rate(ui, "Output including reasoning", output);
}
