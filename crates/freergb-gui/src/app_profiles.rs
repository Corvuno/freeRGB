//! Editor for the foreground application rules. The service runs them
//! (`automation.*`), so they keep working when this window is closed.
use super::{Command, Snapshot};
use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::mpsc::Sender;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Rule {
    executable: String,
    profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cooling_profile: Option<String>,
}

#[derive(Default)]
pub struct AppProfiles {
    /// Unsaved edits; `None` shows what the service has.
    draft: Option<Vec<Rule>>,
}

impl AppProfiles {
    pub fn active(snapshot: &Snapshot) -> bool {
        snapshot.control["automation"]["app_rules"]["active"] == true
    }
    pub fn disable(tx: &Sender<Command>) {
        let _ = tx.send(Command {
            method: "automation.app_rules.enable",
            params: json!({"enabled": false}),
        });
    }
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &Snapshot,
        tx: &Sender<Command>,
        profiles: Option<&[String]>,
        cooling: &[String],
    ) {
        let state = &snapshot.control["automation"]["app_rules"];
        let saved: Vec<Rule> = serde_json::from_value(state["rules"].clone()).unwrap_or_default();
        if self.draft.as_ref() == Some(&saved) {
            self.draft = None;
        }
        crate::theme::collapsing(ui, "Profiles by foreground application", |ui| {
            ui.label("Runs in the background service, also with this window closed, and stays on after a restart until you switch it off. Matches executable filenames after 2 seconds. Unmatched applications keep the current lighting and cooling. A cooling profile passes the same safety policy as a manual switch. No activity history is saved.");
            let supported = state["supported"] == true;
            if let Some(reason) = state["reason"].as_str() {
                ui.label(reason);
            }
            let mut enabled = state["enabled"] == true;
            let was_enabled = enabled;
            if ui
                .add_enabled(
                    was_enabled || (supported && self.draft.is_none()),
                    egui::Checkbox::new(&mut enabled, "Enable application profiles"),
                )
                .changed()
            {
                let _ = tx.send(Command {
                    method: "automation.app_rules.enable",
                    params: json!({"enabled": enabled}),
                });
            }
            if was_enabled {
                ui.label(format!(
                    "Foreground: {}",
                    state["foreground"]
                        .as_str()
                        .unwrap_or("unavailable / waiting")
                ));
            }
            let mut rules = self.draft.clone().unwrap_or_else(|| saved.clone());
            let before = rules.clone();
            ui.add_enabled_ui(!was_enabled, |ui| {
                let mut remove = None;
                for (index, rule) in rules.iter_mut().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut rule.executable)
                                    .hint_text(if cfg!(windows) { "game.exe" } else { "blender" })
                                    .desired_width(160.0),
                            );
                            egui::ComboBox::from_id_salt("profile")
                                .selected_text(&rule.profile)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut rule.profile,
                                        String::new(),
                                        "(no lighting change)",
                                    );
                                    for name in profiles.unwrap_or_default() {
                                        ui.selectable_value(&mut rule.profile, name.clone(), name);
                                    }
                                });
                            egui::ComboBox::from_id_salt("cooling")
                                .selected_text(
                                    rule.cooling_profile
                                        .as_deref()
                                        .unwrap_or("(no cooling change)"),
                                )
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut rule.cooling_profile,
                                        None,
                                        "(no cooling change)",
                                    );
                                    for name in cooling {
                                        ui.selectable_value(
                                            &mut rule.cooling_profile,
                                            Some(name.clone()),
                                            name,
                                        );
                                    }
                                });
                            if ui.small_button("Remove").clicked() {
                                remove = Some(index);
                            }
                        });
                    });
                }
                if let Some(index) = remove {
                    rules.remove(index);
                }
                if ui
                    .add_enabled(rules.len() < 64, egui::Button::new("Add application"))
                    .clicked()
                {
                    rules.push(Rule {
                        executable: String::new(),
                        profile: String::new(),
                        cooling_profile: None,
                    });
                }
                if ui.button("Save application profile rules").clicked() {
                    let _ = tx.send(Command {
                        method: "automation.app_rules.save",
                        params: json!({"rules": rules}),
                    });
                }
            });
            if rules != before {
                self.draft = Some(rules);
            }
            if let Some(error) = state["error"].as_str() {
                ui.colored_label(crate::theme::BAD, error);
            }
        });
    }
}
