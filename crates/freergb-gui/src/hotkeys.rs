//! Editor for the global shortcuts. The service registers and runs them
//! (`automation.*`). No key recording; only registered shortcut IDs.
use super::{Command, Snapshot};
use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::mpsc::Sender;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Binding {
    function_key: u8,
    alt: bool,
    shift: bool,
    /// Macro to run; empty when the shortcut switches a cooling profile.
    #[serde(default)]
    macro_name: String,
    /// Cooling profile to activate instead of a macro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cooling_profile: Option<String>,
}

fn cooling_names(snapshot: &Snapshot) -> Vec<String> {
    snapshot.control["cooling_profiles"]["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["name"].as_str().map(str::to_owned))
        .collect()
}

#[derive(Default)]
pub struct Hotkeys {
    /// Unsaved edits; `None` shows what the service has.
    draft: Option<Vec<Binding>>,
}

impl Hotkeys {
    pub fn active(snapshot: &Snapshot) -> bool {
        snapshot.control["automation"]["hotkeys"]["active"] == true
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot, tx: &Sender<Command>) {
        let cooling = cooling_names(snapshot);
        let state = &snapshot.control["automation"]["hotkeys"];
        let saved: Vec<Binding> =
            serde_json::from_value(state["bindings"].clone()).unwrap_or_default();
        if self.draft.as_ref() == Some(&saved) {
            self.draft = None;
        }
        egui::CollapsingHeader::new("Global macro shortcuts").show(ui, |ui| {
            ui.label("Run in the background service, also with this window closed, and stay on after a restart until you switch them off. Ctrl+Shift+F11 cancels the running macro. A shortcut can also switch a cooling profile (same safety policy as a manual switch).");
            if let Some(reason) = state["reason"].as_str() {
                ui.label(reason);
            }
            let mut enabled = state["enabled"] == true;
            let was_enabled = enabled;
            if ui
                .add_enabled(
                    was_enabled || (state["supported"] == true && self.draft.is_none()),
                    egui::Checkbox::new(&mut enabled, "Enable global macro shortcuts"),
                )
                .changed()
            {
                let _ = tx.send(Command {
                    method: "automation.hotkeys.enable",
                    params: json!({"enabled": enabled}),
                });
            }
            if state["active"] == true {
                ui.colored_label(crate::theme::GOOD, "GLOBAL SHORTCUTS ACTIVE");
            }
            let mut bindings = self.draft.clone().unwrap_or_else(|| saved.clone());
            let before = bindings.clone();
            ui.add_enabled_ui(!was_enabled, |ui| {
                let mut remove = None;
                for (index, binding) in bindings.iter_mut().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Ctrl +");
                            ui.checkbox(&mut binding.alt, "Alt");
                            ui.checkbox(&mut binding.shift, "Shift");
                            egui::ComboBox::from_id_salt("function")
                                .selected_text(format!("F{}", binding.function_key))
                                .show_ui(ui, |ui| {
                                    for key in 6..=10 {
                                        ui.selectable_value(&mut binding.function_key, key, format!("F{key}"));
                                    }
                                });
                            let label = binding
                                .cooling_profile
                                .as_ref()
                                .map_or(binding.macro_name.clone(), |c| format!("Cooling: {c}"));
                            egui::ComboBox::from_id_salt("macro")
                                .selected_text(label)
                                .show_ui(ui, |ui| {
                                    if let Some(macros) = snapshot.control["macros"].as_object() {
                                        for name in macros.keys() {
                                            let selected = binding.cooling_profile.is_none() && &binding.macro_name == name;
                                            if ui.selectable_label(selected, name).clicked() {
                                                binding.macro_name = name.clone();
                                                binding.cooling_profile = None;
                                            }
                                        }
                                    }
                                    for name in &cooling {
                                        let selected = binding.cooling_profile.as_ref() == Some(name);
                                        if ui.selectable_label(selected, format!("Cooling: {name}")).clicked() {
                                            binding.macro_name.clear();
                                            binding.cooling_profile = Some(name.clone());
                                        }
                                    }
                                });
                            if ui.small_button("Remove").clicked() {
                                remove = Some(index);
                            }
                        });
                    });
                }
                if let Some(index) = remove {
                    bindings.remove(index);
                }
                if ui
                    .add_enabled(bindings.len() < 16, egui::Button::new("Add shortcut"))
                    .clicked()
                {
                    bindings.push(Binding {
                        function_key: 8,
                        alt: false,
                        shift: true,
                        macro_name: String::new(),
                        cooling_profile: None,
                    });
                }
                if ui.button("Save shortcut bindings").clicked() {
                    let _ = tx.send(Command {
                        method: "automation.hotkeys.save",
                        params: json!({"bindings": bindings}),
                    });
                }
            });
            if bindings != before {
                self.draft = Some(bindings);
            }
            if let Some(error) = state["error"].as_str() {
                ui.colored_label(crate::theme::BAD, error);
            }
        });
    }
}
