//! Marketplace page: catalog cards, install and update with progress,
//! activate, enable, uninstall and the community privacy settings. State comes
//! from the polled `marketplace.status`.

use crate::ctx::Ctx;
use crate::effect_texts;
use crate::i18n::{t, tf};
use crate::lighting::{hex_color, installed_spec};
use crate::ui::{EffectCard, Marketplace};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;

/// Which packages the toolbar shows.
#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Installed,
    Updates,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// What the effect may read while it is active, or nothing.
fn reads(package: &Value) -> String {
    let names: Vec<String> = list(&package["permissions"])
        .iter()
        .filter_map(Value::as_str)
        .map(|name| match name {
            "audio" => t("market.reads.audio"),
            "screen" => t("market.reads.screen"),
            "sensors" => t("market.reads.sensors"),
            other => other.to_owned(),
        })
        .collect();
    if names.is_empty() {
        String::new()
    } else {
        format!("{} {}", t("market.reads"), names.join(", "))
    }
}

/// `marketplace.install` parameters. They repeat the permissions the card shows;
/// the daemon refuses the installation otherwise.
fn installation(status: &Value, id: &str) -> Value {
    let package = list(&status["packages"]["catalog"])
        .iter()
        .find(|p| p["id"] == id);
    let permissions = package.map_or(&[][..], |p| list(&p["permissions"]));
    json!({ "id": id, "permissions": permissions })
}

/// Catalog entries plus installed packages the catalog no longer lists.
fn cards(status: &Value, query: &str, filter: Filter) -> Vec<EffectCard> {
    let packages = &status["packages"];
    let catalog = list(&packages["catalog"]);
    let installed = list(&packages["installed"]);
    let active = &status["active"];
    let job = &packages["job"];
    let query = query.trim().to_lowercase();
    catalog
        .iter()
        .chain(
            installed
                .iter()
                .filter(|i| !catalog.iter().any(|c| c["id"] == i["id"])),
        )
        .filter_map(|package| {
            let id = package["id"].as_str()?;
            let local = installed.iter().find(|i| i["id"] == id);
            let publisher = &package["publisher"];
            let (name, description) = effect_texts::of(package);
            let category = effect_texts::category(package);
            let haystack = [
                name,
                description,
                &category,
                // Also what the publisher wrote, for a name seen elsewhere.
                text(package, "name"),
                text(publisher, "name"),
            ]
            .join(" ")
            .to_lowercase();
            let update = local.is_some_and(|i| i["version"] != package["version"]);
            let shown = match filter {
                Filter::All => true,
                Filter::Installed => local.is_some(),
                Filter::Updates => update,
            };
            if !shown || !haystack.contains(&query) {
                return None;
            }
            let working = job["id"] == id;
            let total = job["total"].as_f64().unwrap_or(0.0);
            let progress = match job["bytes"].as_f64() {
                Some(bytes) if working && total > 0.0 => (bytes / total).min(0.95) as f32,
                _ => 0.0,
            };
            let committing = job["stage"] == "committing";
            Some(EffectCard {
                id: id.into(),
                name: name.into(),
                description: description.into(),
                author: format!(
                    "{} {} · @{}",
                    t("market.by"),
                    text(publisher, "name"),
                    text(publisher, "id")
                )
                .into(),
                category: category.into(),
                version: text(package, "version").into(),
                preview_a: hex_color(package["preview"][0].as_str()),
                preview_b: hex_color(package["preview"][1].as_str()),
                installed: local.is_some(),
                enabled: local.is_some() && !list(&packages["disabled"]).iter().any(|d| d == id),
                active: active["type"] == "marketplace" && active["id"] == id,
                update,
                update_text: if update {
                    tf(
                        "market.updateAvailable",
                        &[
                            ("from", local.map_or("", |i| text(i, "version"))),
                            ("to", text(package, "version")),
                        ],
                    )
                    .into()
                } else {
                    "".into()
                },
                reads: reads(package).into(),
                working,
                cancellable: working && job["action"] == "install" && !committing,
                progress,
                progress_text: if working {
                    t(if committing {
                        "market.progress.finishing"
                    } else {
                        "market.progress.installing"
                    })
                    .into()
                } else {
                    "".into()
                },
            })
        })
        .collect()
}

/// `effects.set` parameters that activate the installed version of `id`,
/// keeping the current values when that version is already running.
fn activation(status: &Value, id: &str) -> Option<Value> {
    let spec = serde_json::to_value(installed_spec(status, id)?).ok()?;
    let active = &status["active"];
    if active["type"] == "marketplace" && active["id"] == id && active["version"] == spec["version"]
    {
        return Some(active.clone());
    }
    Some(spec)
}

/// Code of a failure worth telling. Stopping an installation is not one, and
/// the cause stays in the service log.
fn failure(packages: &Value) -> Option<&str> {
    let error = packages["error"].as_str()?;
    let code = packages["failure"]["code"].as_str().unwrap_or(error);
    (code != "FX_INSTALL_CANCELLED").then_some(code)
}

fn show(ctx: &Ctx, model: &Rc<VecModel<EffectCard>>) {
    let status = ctx.slice("marketplace");
    let ui = ctx.ui();
    let g = ui.global::<Marketplace>();
    let packages = &status["packages"];
    let available = packages.is_object();
    g.set_available(available);
    let filter = match g.get_filter() {
        1 => Filter::Installed,
        2 => Filter::Updates,
        _ => Filter::All,
    };
    let next = cards(&status, &g.get_query(), filter);
    let same = model.row_count() == next.len()
        && next
            .iter()
            .enumerate()
            .all(|(i, c)| model.row_data(i).is_some_and(|old| old.id == c.id));
    if same {
        for (i, card) in next.into_iter().enumerate() {
            if model.row_data(i).as_ref() != Some(&card) {
                model.set_row_data(i, card);
            }
        }
    } else {
        model.set_vec(next);
    }
    let job = &packages["job"];
    g.set_busy(!job.is_null());
    g.set_checking(job["action"] == "refresh");
    let failure = failure(packages);
    g.set_failed(failure.is_some());
    g.set_can_retry(failure == Some("FX_CATALOG_FAILED"));
    g.set_runtime_error(text(&status, "runtime_error").into());
    g.set_online(packages["community"]["online"] == true);
    g.set_count_downloads(packages["community"]["count_downloads"] == true);
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Marketplace>();
    let model: Rc<VecModel<EffectCard>> = Rc::default();
    g.set_cards(ModelRc::from(model.clone()));

    let (c, m) = (ctx.clone(), model.clone());
    g.on_changed_view(move || show(&c, &m));
    let c = ctx.clone();
    g.on_refresh(move || c.act("marketplace.refresh", Value::Null, ""));
    let c = ctx.clone();
    g.on_install(move |id| {
        let params = installation(&c.slice("marketplace"), &id);
        c.act("marketplace.install", params, "");
    });
    let c = ctx.clone();
    g.on_cancel(move || c.act("marketplace.cancel", Value::Null, ""));
    let c = ctx.clone();
    g.on_activate(move |id| {
        if let Some(params) = activation(&c.slice("marketplace"), &id) {
            c.act("effects.set", params, "");
        }
    });
    let (c, m) = (ctx.clone(), model.clone());
    g.on_set_enabled(move |id, enabled| {
        let method = if enabled {
            "marketplace.enable"
        } else {
            "marketplace.disable"
        };
        let m = m.clone();
        c.call(method, json!({ "id": id.as_str() }), move |ctx, reply| {
            if let Err(error) = reply {
                ctx.fail(&error);
                // The switch already moved; rebuild the cards to move it back.
                m.set_vec(Vec::new());
                show(ctx, &m);
            }
        });
    });
    let c = ctx.clone();
    g.on_uninstall(move |id| c.act("marketplace.uninstall", json!({ "id": id.as_str() }), ""));
    for (key, online) in [("online", true), ("count_downloads", false)] {
        let (c, m) = (ctx.clone(), model.clone());
        let set = move |value: bool| {
            let m = m.clone();
            c.call(
                "marketplace.community.set",
                json!({ key: value }),
                move |ctx, reply| {
                    if let Err(error) = reply {
                        ctx.fail(&error);
                        show(ctx, &m);
                    }
                },
            );
        };
        if online {
            g.on_set_online(set);
        } else {
            g.on_set_count(set);
        }
    }

    ctx.on_slice(move |ctx, slice, value| {
        let ui = ctx.ui();
        let g = ui.global::<Marketplace>();
        match slice {
            "connection" => {
                let connected = value["connected"] == true;
                g.set_connected(connected);
                if !connected {
                    g.set_available(false);
                    g.set_loading(true);
                }
            }
            "marketplace" => {
                g.set_loading(false);
                show(ctx, &model);
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::tests_status::status;

    fn ids(cards: &[EffectCard]) -> Vec<&str> {
        cards.iter().map(|c| c.id.as_str()).collect()
    }

    #[test]
    fn a_cancelled_installation_is_not_a_failure() {
        let packages =
            |error: Value, code: &str| json!({"error": error, "failure": {"code": code}});
        assert_eq!(failure(&json!({"error": null, "failure": null})), None);
        let cancelled = packages(json!("Installation cancelled"), "FX_INSTALL_CANCELLED");
        assert_eq!(failure(&cancelled), None);
        let offline = packages(json!("no route to host"), "FX_CATALOG_FAILED");
        assert_eq!(failure(&offline), Some("FX_CATALOG_FAILED"));
    }

    #[test]
    fn cards_merge_the_catalog_with_installed_packages() {
        let status = status();
        let all = cards(&status, "", Filter::All);
        assert_eq!(ids(&all), ["aurora", "comet", "retired"]);
        let aurora = &all[0];
        assert!(aurora.installed && aurora.enabled && aurora.active && aurora.update);
        assert!(!all[1].installed && all[1].working && all[1].cancellable);
        assert!((all[1].progress - 0.5).abs() < 0.001);
        assert!(all[2].installed && !all[2].enabled);
        assert_eq!(
            ids(&cards(&status, "", Filter::Installed)),
            ["aurora", "retired"]
        );
        assert_eq!(ids(&cards(&status, "", Filter::Updates)), ["aurora"]);
        assert_eq!(ids(&cards(&status, " COMET ", Filter::All)), ["comet"]);
        assert!(cards(&Value::Null, "", Filter::All).is_empty());
    }

    #[test]
    fn cards_show_what_an_effect_reads_and_installing_repeats_it() {
        let mut status = status();
        let nothing = json!({"id": "comet", "permissions": []});
        assert_eq!(installation(&status, "comet"), nothing);
        assert_eq!(cards(&status, "comet", Filter::All)[0].reads, "");
        status["packages"]["catalog"][1]["permissions"] = json!(["audio", "sensors"]);
        assert_eq!(
            installation(&status, "comet"),
            json!({"id": "comet", "permissions": ["audio", "sensors"]})
        );
        let card = &cards(&status, "comet", Filter::All)[0];
        for key in ["market.reads.audio", "market.reads.sensors"] {
            assert!(card.reads.contains(&t(key)), "{key}");
        }
    }

    #[test]
    fn activating_keeps_the_values_of_the_running_version() {
        let status = status();
        assert_eq!(
            activation(&status, "aurora").unwrap()["parameters"]["speed"],
            2.5
        );
        let retired = activation(&status, "retired").unwrap();
        assert_eq!(retired["type"], "marketplace");
        assert_eq!(retired["version"], "0.9.0");
        assert_eq!(activation(&status, "comet"), None);
    }
}
