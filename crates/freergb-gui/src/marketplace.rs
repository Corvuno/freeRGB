//! Effect marketplace page: same layout and calls as the web app's
//! `MarketplaceView` (catalog cards, install/update/open/disable/uninstall,
//! search, privacy settings). State comes from the polled `marketplace.status`.

use super::{
    i18n::{t, tf},
    theme, Command, Snapshot,
};
use eframe::egui;
use serde_json::{json, Map, Value};
use std::sync::mpsc::Sender;

#[derive(Default)]
pub struct Marketplace {
    query: String,
    only_installed: bool,
}

fn send(tx: &Sender<Command>, method: &'static str, params: Value) {
    let _ = tx.send(Command { method, params });
}

fn color(hex: &str) -> egui::Color32 {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x303030);
    egui::Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Default parameter values of a package (`defaults()` in the web app).
fn defaults(pkg: &Value) -> Value {
    let map: Map<String, Value> = pkg["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["key"].as_str()?.to_owned(), p["default"].clone())))
        .collect();
    Value::Object(map)
}

fn gradient(ui: &mut egui::Ui, pkg: &Value) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.0), egui::Sense::hover());
    let a = color(pkg["preview"][0].as_str().unwrap_or_default());
    let b = color(pkg["preview"][1].as_str().unwrap_or_default());
    let mut mesh = egui::Mesh::default();
    for (pos, c) in [
        (rect.left_top(), a),
        (rect.right_top(), b),
        (rect.right_bottom(), b),
        (rect.left_bottom(), a),
    ] {
        mesh.colored_vertex(pos, c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
    let text = |pos, align, s: &str| {
        ui.painter().text(
            pos,
            align,
            s,
            egui::FontId::proportional(12.0),
            egui::Color32::WHITE,
        );
    };
    text(
        rect.left_bottom() + egui::vec2(12.0, -10.0),
        egui::Align2::LEFT_BOTTOM,
        pkg["category"].as_str().unwrap_or_default(),
    );
    text(
        rect.right_bottom() + egui::vec2(-12.0, -10.0),
        egui::Align2::RIGHT_BOTTOM,
        pkg["version"].as_str().unwrap_or_default(),
    );
}

fn error_box(ui: &mut egui::Ui, text: &str) {
    egui::Frame::none()
        .stroke(egui::Stroke::new(1.0_f32, theme::BAD.gamma_multiply(0.3)))
        .rounding(egui::Rounding::same(theme::RADIUS_CONTROL))
        .inner_margin(egui::Margin::same(12.0))
        .show(ui, |ui| ui.colored_label(theme::BAD, text));
}

impl Marketplace {
    pub fn ui(&mut self, ui: &mut egui::Ui, tx: &Sender<Command>, snapshot: &Snapshot) {
        let status = &snapshot.control["marketplace"];
        let p = &status["packages"];
        if p.is_null() {
            ui.label(egui::RichText::new(t("market.connecting")).color(theme::TEXT_MUTED));
            return;
        }
        let job = &p["job"];
        let busy = !job.is_null();
        let empty = Vec::new();
        let catalog = p["catalog"].as_array().unwrap_or(&empty);
        let installed = p["installed"].as_array().unwrap_or(&empty);
        let find = |id: &str| installed.iter().find(|i| i["id"] == id);
        let disabled_ids: Vec<&str> = p["disabled"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(t("market.searchPlaceholder"))
                    .margin(egui::vec2(10.0, 8.0))
                    .desired_width(320.0),
            );
            ui.checkbox(&mut self.only_installed, t("market.sort.installed"));
            ui.label(
                egui::RichText::new(tf(
                    "market.installedCount",
                    &[("n", &installed.len().to_string())],
                ))
                .size(12.0)
                .color(theme::TEXT_SUBTLE),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!busy, egui::Button::new(t("market.check")))
                    .clicked()
                {
                    send(tx, "marketplace.refresh", Value::Null);
                }
            });
        });
        if let Some(e) = p["error"].as_str() {
            let code = p["failure"]["code"]
                .as_str()
                .map(|c| format!("{c}: "))
                .unwrap_or_default();
            error_box(ui, &format!("{code}{e}"));
        }
        if let Some(e) = status["runtime_error"].as_str() {
            error_box(ui, e);
        }

        let community = &p["community"];
        let mut online = community["online"].as_bool().unwrap_or(false);
        let mut count = community["count_downloads"].as_bool().unwrap_or(false);
        crate::theme::collapsing(ui, t("market.privacy.title"), |ui| {
            ui.label(
                egui::RichText::new(t("market.privacy.body"))
                    .size(12.0)
                    .color(theme::TEXT_SUBTLE),
            );
            if ui
                .add_enabled(
                    !busy,
                    egui::Checkbox::new(&mut online, t("market.privacy.online")),
                )
                .changed()
            {
                send(tx, "marketplace.community.set", json!({"online": online}));
            }
            if ui
                .add_enabled(
                    !busy && online,
                    egui::Checkbox::new(&mut count, t("market.privacy.count")),
                )
                .changed()
            {
                send(
                    tx,
                    "marketplace.community.set",
                    json!({"count_downloads": count}),
                );
            }
        });
        ui.add_space(8.0);

        let query = self.query.trim().to_lowercase();
        let mut packages: Vec<&Value> = catalog.iter().collect();
        packages.extend(
            installed
                .iter()
                .filter(|i| !catalog.iter().any(|c| c["id"] == i["id"])),
        );
        packages.retain(|pkg| {
            let id = pkg["id"].as_str().unwrap_or_default();
            let hay = format!(
                "{} {} {} {}",
                pkg["name"].as_str().unwrap_or_default(),
                pkg["description"].as_str().unwrap_or_default(),
                pkg["category"].as_str().unwrap_or_default(),
                pkg["publisher"]["name"].as_str().unwrap_or_default()
            )
            .to_lowercase();
            (!self.only_installed || find(id).is_some()) && hay.contains(&query)
        });
        if packages.is_empty() {
            ui.label(egui::RichText::new(t("market.noMatch")).color(theme::TEXT_MUTED));
            return;
        }

        let active = &status["active"];
        let columns = ((ui.available_width() / 300.0).floor() as usize).max(1);
        egui::ScrollArea::vertical().show(ui, |ui| {
            for row in packages.chunks(columns) {
                ui.columns(columns, |cols| {
                    for (col, pkg) in cols.iter_mut().zip(row) {
                        let id = pkg["id"].as_str().unwrap_or_default();
                        let inst = find(id);
                        let is_active = active["type"] == "marketplace" && active["id"] == id;
                        let pkg_disabled = disabled_ids.contains(&id);
                        let my_job = (job["id"] == id).then_some(job);
                        card(col, pkg, is_active, |ui| {
                            let update = inst.is_some_and(|i| i["version"] != pkg["version"]);
                            let ready = inst.is_some_and(|i| i["version"] == pkg["version"]);
                            if let Some(j) = my_job {
                                let total = j["total"].as_f64().unwrap_or(0.0);
                                let frac = if total > 0.0 {
                                    (j["bytes"].as_f64().unwrap_or(0.0) / total) as f32
                                } else {
                                    0.0
                                };
                                ui.add(egui::ProgressBar::new(frac.min(0.95)).desired_height(6.0));
                                if j["stage"] != "committing" && ui.button(t("market.cancel")).clicked() {
                                    send(tx, "marketplace.cancel", Value::Null);
                                }
                            }
                            if let (true, Some(i)) = (update, inst) {
                                ui.colored_label(
                                    theme::ACCENT,
                                    tf("market.updateAvailable", &[("from", i["version"].as_str().unwrap_or_default()), ("to", pkg["version"].as_str().unwrap_or_default()
                                    )]),
                                );
                            }
                            permissions(ui, pkg);
                            ui.horizontal_wrapped(|ui| {
                                if !ready
                                    && ui
                                        .add_enabled(
                                            !busy,
                                            egui::Button::new(t(if update { "market.update" } else { "market.install" })),
                                        )
                                        .clicked()
                                {
                                    // The card lists them right above this button.
                                    send(
                                        tx,
                                        "marketplace.install",
                                        json!({"id": id, "permissions": pkg["permissions"]}),
                                    );
                                }
                                if let Some(target) = inst {
                                    if ui
                                        .add_enabled(!busy && !pkg_disabled, egui::Button::new(t("market.open")))
                                        .clicked()
                                    {
                                        let params = if is_active && active["version"] == target["version"] {
                                            active["parameters"].clone()
                                        } else {
                                            defaults(target)
                                        };
                                        send(
                                            tx,
                                            "effects.set",
                                            json!({"type": "marketplace", "id": id, "version": target["version"], "parameters": params}),
                                        );
                                    }
                                    let (label, method) = if pkg_disabled {
                                        ("market.enable", "marketplace.enable")
                                    } else {
                                        ("market.disable", "marketplace.disable")
                                    };
                                    if ui.add_enabled(!busy, egui::Button::new(t(label))).clicked() {
                                        send(tx, method, json!({"id": id}));
                                    }
                                    if ui
                                        .add_enabled(!busy, egui::Button::new(t("market.uninstallHint")))
                                        .clicked()
                                    {
                                        send(tx, "marketplace.uninstall", json!({"id": id}));
                                    }
                                }
                            });
                        });
                    }
                });
                ui.add_space(12.0);
            }
        });
    }
}

/// What the effect may read, or nothing for effects without inputs.
fn permissions(ui: &mut egui::Ui, pkg: &Value) {
    let names: Vec<String> = pkg["permissions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| match name {
            "audio" => t("market.reads.audio"),
            "screen" => t("market.reads.screen"),
            "sensors" => t("market.reads.sensors"),
            other => other.to_owned(),
        })
        .collect();
    if !names.is_empty() {
        ui.label(
            egui::RichText::new(format!("{} {}", t("market.reads"), names.join(", ")))
                .size(12.0)
                .color(theme::WARN),
        );
    }
}

/// One effect card (`rounded-card border bg-surface-sunken`).
fn card(ui: &mut egui::Ui, pkg: &Value, active: bool, actions: impl FnOnce(&mut egui::Ui)) {
    let border = if active {
        theme::ACCENT.gamma_multiply(0.6)
    } else {
        theme::BORDER
    };
    egui::Frame::none()
        .fill(theme::SURFACE_SUNKEN)
        .stroke(egui::Stroke::new(1.0_f32, border))
        .rounding(egui::Rounding::same(theme::RADIUS_CARD))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            gradient(ui, pkg);
            egui::Frame::none()
                .inner_margin(egui::Margin::same(16.0))
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(pkg["name"].as_str().unwrap_or_default())
                                    .font(theme::semibold(16.0))
                                    .color(theme::TEXT),
                            );
                            if active {
                                ui.label(
                                    egui::RichText::new(format!("✔ {}", t("market.active")))
                                        .size(12.0)
                                        .color(theme::ACCENT),
                                );
                            }
                        });
                        ui.label(
                            egui::RichText::new(pkg["description"].as_str().unwrap_or_default())
                                .size(13.0)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {} · @{}",
                                t("market.by"),
                                pkg["publisher"]["name"].as_str().unwrap_or_default(),
                                pkg["publisher"]["id"].as_str().unwrap_or_default()
                            ))
                            .size(12.0)
                            .color(theme::TEXT_SUBTLE),
                        );
                        ui.add_space(8.0);
                        actions(ui);
                    });
                });
        });
}
