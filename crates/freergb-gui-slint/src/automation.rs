//! Application rules and global shortcuts. The service runs both; this file
//! only edits its lists. Edits stay a draft until the user saves them.

use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::models::{index_of, keep_list};
use crate::ui::{AppRuleRow, Automation, ShortcutRow};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Rule {
    executable: String,
    /// Empty when the rule only switches cooling.
    profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cooling_profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Binding {
    function_key: u8,
    alt: bool,
    shift: bool,
    /// Empty when the shortcut switches a cooling profile.
    #[serde(default)]
    macro_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cooling_profile: Option<String>,
}

/// Unsaved edits; `None` shows what the service has.
#[derive(Default)]
struct State {
    rules: Option<Vec<Rule>>,
    bindings: Option<Vec<Binding>>,
}
type Shared = Rc<RefCell<State>>;

fn saved_rules(ctx: &Ctx) -> Vec<Rule> {
    serde_json::from_value(ctx.slice("automation")["app_rules"]["rules"].clone())
        .unwrap_or_default()
}

fn saved_bindings(ctx: &Ctx) -> Vec<Binding> {
    serde_json::from_value(ctx.slice("automation")["hotkeys"]["bindings"].clone())
        .unwrap_or_default()
}

fn cooling_names(ctx: &Ctx) -> Vec<String> {
    ctx.slice("cooling_profiles")["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["name"].as_str().map(str::to_owned))
        .collect()
}

fn lighting_names(ctx: &Ctx) -> Vec<String> {
    serde_json::from_value(ctx.slice("profiles")).unwrap_or_default()
}

fn macro_names(ctx: &Ctx) -> Vec<String> {
    ctx.slice("macros")
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

/// What is wrong with each rule, as a translation key. The service checks the
/// same rules again, except that a rule without a program is only "not ready".
fn rule_problems(rules: &[Rule], require_exe: bool) -> Vec<Option<&'static str>> {
    let mut seen = BTreeSet::new();
    rules
        .iter()
        .map(|rule| {
            let name = rule.executable.trim().to_lowercase();
            let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
            if name.is_empty() || name.len() > 255 || name.contains(bad) {
                Some("automation.apps.badProgram")
            } else if require_exe && (name.len() <= 4 || !name.ends_with(".exe")) {
                Some("automation.apps.needsExe")
            } else if !seen.insert(name) {
                Some("automation.apps.duplicate")
            } else if rule.profile.is_empty() && rule.cooling_profile.is_none() {
                Some("automation.apps.nothingChosen")
            } else {
                None
            }
        })
        .collect()
}

fn binding_problems(bindings: &[Binding]) -> Vec<Option<&'static str>> {
    let mut seen = BTreeSet::new();
    bindings
        .iter()
        .map(|b| {
            if !b.alt && !b.shift {
                Some("automation.shortcuts.needsModifier")
            } else if !seen.insert((b.function_key, b.alt, b.shift)) {
                Some("macros.shortcutsPanel.alreadyUsedByAnotherShortcut")
            } else if b.macro_name.is_empty() && b.cooling_profile.is_none() {
                Some("automation.shortcuts.needsTarget")
            } else {
                None
            }
        })
        .collect()
}

/// Whether the entry only lacks its next step, which is no error yet.
fn unfinished(problem: &str) -> bool {
    matches!(
        problem,
        "automation.apps.needsExe" | "automation.apps.nothingChosen"
    )
}

/// First free F6–F10 combination with Shift, then with Alt.
fn free_binding(bindings: &[Binding]) -> Binding {
    let new = |function_key, alt| Binding {
        function_key,
        alt,
        shift: !alt,
        macro_name: String::new(),
        cooling_profile: None,
    };
    [false, true]
        .into_iter()
        .flat_map(|alt| (6..=10).map(move |key| new(key, alt)))
        .find(|n| {
            !bindings
                .iter()
                .any(|b| (b.function_key, b.alt, b.shift) == (n.function_key, n.alt, n.shift))
        })
        .unwrap_or_else(|| new(6, false))
}

/// The service explains itself in English; the known cases are translated.
fn reason(text: &str) -> String {
    if text.starts_with("Wayland") {
        t("automation.wayland")
    } else if text.contains("DISPLAY") {
        t("automation.noDisplay")
    } else {
        text.to_owned()
    }
}

fn missing(index: i32, name: &str) -> String {
    if index < 0 && !name.is_empty() {
        tf("automation.missing", &[("name", name)])
    } else {
        String::new()
    }
}

/// Position in a list whose first entry is "leave as it is".
fn choice(list: &[String], name: &str) -> i32 {
    match (name.is_empty(), index_of(list, name)) {
        (true, _) => 0,
        (false, -1) => -1,
        (false, i) => i + 1,
    }
}

fn rows_of<T: Clone + PartialEq + 'static>(
    model: &ModelRc<T>,
    next: Vec<T>,
    rebuild: bool,
    set: impl FnOnce(ModelRc<T>),
) {
    // A picked Select no longer follows its row, so anything but an edit of
    // the user's own needs fresh rows.
    if rebuild && !model.iter().eq(next.iter().cloned()) {
        set(ModelRc::new(VecModel::from(next)));
    } else {
        crate::models::set_model(model, next, set);
    }
}

fn show(ctx: &Ctx, state: &Shared, rebuild: bool) {
    let ui = ctx.ui();
    let g = ui.global::<Automation>();
    let s = state.borrow();
    let slice = ctx.slice("automation");
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let (apps, keys) = (&slice["app_rules"], &slice["hotkeys"]);
    let (lighting, cooling, macros) = (lighting_names(ctx), cooling_names(ctx), macro_names(ctx));

    g.set_supported(apps["supported"] == true);
    g.set_reason(reason(apps["reason"].as_str().unwrap_or_default()).into());

    let with_none = |names: &[String]| {
        let mut list = vec![t("automation.noChange")];
        list.extend_from_slice(names);
        list
    };
    g.set_profiles(keep_list(Some(g.get_profiles()), with_none(&lighting)));
    g.set_cooling(keep_list(Some(g.get_cooling()), with_none(&cooling)));
    let mut targets: Vec<String> = macros
        .iter()
        .map(|name| tf("automation.runMacro", &[("name", name)]))
        .collect();
    targets.extend(
        cooling
            .iter()
            .map(|name| tf("automation.useCooling", &[("name", name)])),
    );
    g.set_targets(keep_list(Some(g.get_targets()), targets));

    let enabled = apps["enabled"] == true;
    g.set_rules_enabled(enabled);
    g.set_rules_error(text(&apps["error"]).into());
    g.set_foreground(
        match apps["foreground"].as_str() {
            Some(name) if enabled => tf("automation.apps.foreground", &[("name", name)]),
            _ => String::new(),
        }
        .into(),
    );
    let rules = s.rules.clone().unwrap_or_else(|| saved_rules(ctx));
    let problems = rule_problems(&rules, cfg!(windows));
    g.set_rules_dirty(s.rules.is_some());
    g.set_rules_valid(problems.iter().all(Option::is_none));
    let rows = rules
        .iter()
        .zip(&problems)
        .map(|(rule, problem)| {
            let cooled = rule.cooling_profile.as_deref().unwrap_or_default();
            let (profile, cool) = (choice(&lighting, &rule.profile), choice(&cooling, cooled));
            // An empty row explains itself.
            let problem = problem.filter(|_| !rule.executable.trim().is_empty());
            AppRuleRow {
                program: rule.executable.as_str().into(),
                profile,
                profile_missing: missing(profile, &rule.profile).into(),
                cooling: cool,
                cooling_missing: missing(cool, cooled).into(),
                problem: problem.map(t).unwrap_or_default().into(),
                unfinished: problem.is_some_and(unfinished),
            }
        })
        .collect();
    rows_of(&g.get_rules(), rows, rebuild, |m| g.set_rules(m));

    g.set_shortcuts_enabled(keys["enabled"] == true);
    g.set_shortcuts_error(text(&keys["error"]).into());
    let bindings = s.bindings.clone().unwrap_or_else(|| saved_bindings(ctx));
    let problems = binding_problems(&bindings);
    g.set_shortcuts_dirty(s.bindings.is_some());
    g.set_shortcuts_valid(problems.iter().all(Option::is_none));
    let rows = bindings
        .iter()
        .zip(&problems)
        .map(|(b, problem)| {
            let (target, name) = match &b.cooling_profile {
                Some(name) => match index_of(&cooling, name) {
                    -1 => (-1, name),
                    i => (i + macros.len() as i32, name),
                },
                None => (index_of(&macros, &b.macro_name), &b.macro_name),
            };
            ShortcutRow {
                alt: b.alt,
                shift: b.shift,
                key: i32::from(b.function_key) - 6,
                target,
                target_missing: missing(target, name).into(),
                // An empty choice explains itself.
                problem: problem
                    .filter(|p| *p != "automation.shortcuts.needsTarget")
                    .map(t)
                    .unwrap_or_default()
                    .into(),
            }
        })
        .collect();
    rows_of(&g.get_shortcuts(), rows, rebuild, |m| g.set_shortcuts(m));
}

/// Applies `edit` to the draft; a draft equal to the saved list is dropped.
fn edit_rules(ctx: &Ctx, state: &Shared, rebuild: bool, edit: impl FnOnce(&mut Vec<Rule>)) {
    let saved = saved_rules(ctx);
    let mut rules = state
        .borrow_mut()
        .rules
        .take()
        .unwrap_or_else(|| saved.clone());
    edit(&mut rules);
    state.borrow_mut().rules = (rules != saved).then_some(rules);
    show(ctx, state, rebuild);
}

fn edit_bindings(ctx: &Ctx, state: &Shared, rebuild: bool, edit: impl FnOnce(&mut Vec<Binding>)) {
    let saved = saved_bindings(ctx);
    let mut bindings = state
        .borrow_mut()
        .bindings
        .take()
        .unwrap_or_else(|| saved.clone());
    edit(&mut bindings);
    state.borrow_mut().bindings = (bindings != saved).then_some(bindings);
    show(ctx, state, rebuild);
}

fn enable(ctx: &Ctx, state: &Shared, method: &str, on: bool) {
    let state = state.clone();
    ctx.call(method, json!({ "enabled": on }), move |ctx, reply| {
        if let Err(error) = reply {
            ctx.fail(&error);
            // The switch already moved; show what the service really does.
            show(ctx, &state, false);
        }
    });
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Automation>();
    let state = Shared::default();

    macro_rules! handler {
        (|$ctx:ident, $state:ident $(, $arg:ident)*| $body:expr) => {{
            let ($ctx, $state) = (ctx.clone(), state.clone());
            move |$($arg),*| {
                let ($ctx, $state) = (&$ctx, &$state);
                $body
            }
        }};
    }

    g.on_enable_rules(handler!(|ctx, state, on| enable(
        ctx,
        state,
        "automation.app_rules.enable",
        on
    )));
    g.on_add_rule(handler!(|ctx, state| edit_rules(
        ctx,
        state,
        false,
        |rules| {
            rules.push(Rule {
                executable: String::new(),
                profile: String::new(),
                cooling_profile: None,
            });
        }
    )));
    g.on_remove_rule(handler!(|ctx, state, i| edit_rules(
        ctx,
        state,
        true,
        |rules| {
            if (i as usize) < rules.len() {
                rules.remove(i as usize);
            }
        }
    )));
    g.on_set_program(handler!(|ctx, state, i, name| edit_rules(
        ctx,
        state,
        false,
        |rules| {
            if let Some(rule) = rules.get_mut(i as usize) {
                rule.executable = name.into();
            }
        }
    )));
    g.on_set_profile(handler!(|ctx, state, i, n| {
        let names = lighting_names(ctx);
        edit_rules(ctx, state, false, |rules| {
            if let Some(rule) = rules.get_mut(i as usize) {
                rule.profile = names.get((n - 1) as usize).cloned().unwrap_or_default();
            }
        });
    }));
    g.on_set_cooling(handler!(|ctx, state, i, n| {
        let names = cooling_names(ctx);
        edit_rules(ctx, state, false, |rules| {
            if let Some(rule) = rules.get_mut(i as usize) {
                rule.cooling_profile = names.get((n - 1) as usize).cloned();
            }
        });
    }));
    g.on_discard_rules(handler!(|ctx, state| {
        state.borrow_mut().rules = None;
        show(ctx, state, true);
    }));
    g.on_save_rules(handler!(|ctx, state| {
        let Some(mut rules) = state.borrow().rules.clone() else {
            return;
        };
        for rule in &mut rules {
            rule.executable = rule.executable.trim().to_owned();
        }
        let state = state.clone();
        ctx.call(
            "automation.app_rules.save",
            json!({ "rules": rules }),
            move |ctx, reply| match reply {
                Ok(_) => {
                    // The draft goes once the service reports the new list.
                    state.borrow_mut().rules = Some(rules);
                    ctx.toast(&t("automation.saved"));
                    show(ctx, &state, false);
                }
                Err(error) => ctx.fail(&error),
            },
        );
    }));

    g.on_enable_shortcuts(handler!(|ctx, state, on| enable(
        ctx,
        state,
        "automation.hotkeys.enable",
        on
    )));
    g.on_add_shortcut(handler!(|ctx, state| edit_bindings(
        ctx,
        state,
        false,
        |list| {
            let next = free_binding(list);
            list.push(next);
        }
    )));
    g.on_remove_shortcut(handler!(|ctx, state, i| edit_bindings(
        ctx,
        state,
        true,
        |list| {
            if (i as usize) < list.len() {
                list.remove(i as usize);
            }
        }
    )));
    g.on_set_modifiers(handler!(|ctx, state, i, alt, shift| edit_bindings(
        ctx,
        state,
        false,
        |list| {
            if let Some(b) = list.get_mut(i as usize) {
                (b.alt, b.shift) = (alt, shift);
            }
        }
    )));
    g.on_set_key(handler!(|ctx, state, i, n| edit_bindings(
        ctx,
        state,
        false,
        |list| {
            if let Some(b) = list.get_mut(i as usize) {
                b.function_key = 6 + n.clamp(0, 4) as u8;
            }
        }
    )));
    g.on_set_target(handler!(|ctx, state, i, n| {
        let (macros, cooling) = (macro_names(ctx), cooling_names(ctx));
        let n = n as usize;
        edit_bindings(ctx, state, false, |list| {
            if let Some(b) = list.get_mut(i as usize) {
                b.macro_name = macros.get(n).cloned().unwrap_or_default();
                b.cooling_profile = n
                    .checked_sub(macros.len())
                    .and_then(|n| cooling.get(n).cloned());
            }
        });
    }));
    g.on_discard_shortcuts(handler!(|ctx, state| {
        state.borrow_mut().bindings = None;
        show(ctx, state, true);
    }));
    g.on_save_shortcuts(handler!(|ctx, state| {
        let Some(bindings) = state.borrow().bindings.clone() else {
            return;
        };
        ctx.act(
            "automation.hotkeys.save",
            json!({ "bindings": bindings }),
            t("automation.saved"),
        );
    }));

    ctx.on_slice(move |ctx, slice, _| {
        if !matches!(
            slice,
            "automation" | "profiles" | "cooling_profiles" | "macros"
        ) {
            return;
        }
        {
            let mut s = state.borrow_mut();
            if s.rules.as_ref() == Some(&saved_rules(ctx)) {
                s.rules = None;
            }
            if s.bindings.as_ref() == Some(&saved_bindings(ctx)) {
                s.bindings = None;
            }
        }
        // Rows being edited must keep their focus.
        let editing = state.borrow().rules.is_some() || state.borrow().bindings.is_some();
        show(ctx, &state, !editing);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(executable: &str, profile: &str) -> Rule {
        Rule {
            executable: executable.into(),
            profile: profile.into(),
            cooling_profile: None,
        }
    }

    #[test]
    fn unfinished_and_duplicate_rules_are_named() {
        let rules = [
            rule("blender", "Work"),
            rule(" Blender ", "Other"),
            rule("", "Work"),
            rule("/usr/bin/x", "Work"),
            rule("steam", ""),
        ];
        assert_eq!(
            rule_problems(&rules, false),
            [
                None,
                Some("automation.apps.duplicate"),
                Some("automation.apps.badProgram"),
                Some("automation.apps.badProgram"),
                Some("automation.apps.nothingChosen"),
            ]
        );
        assert_eq!(
            rule_problems(&rules[..1], true),
            [Some("automation.apps.needsExe")]
        );
    }

    #[test]
    fn new_shortcuts_use_a_free_key() {
        let mut list = Vec::new();
        for _ in 0..10 {
            let next = free_binding(&list);
            list.push(next);
        }
        for b in &mut list {
            b.macro_name = "Test".into();
        }
        assert!(binding_problems(&list).iter().all(Option::is_none));
        list[0].shift = false;
        assert_eq!(
            binding_problems(&list)[0],
            Some("automation.shortcuts.needsModifier")
        );
    }

    #[test]
    fn rows_serialize_like_the_service_expects() {
        assert_eq!(
            serde_json::to_value(rule("blender", "Work")).unwrap(),
            json!({ "executable": "blender", "profile": "Work" })
        );
    }

    #[test]
    fn a_deleted_profile_is_not_shown_as_no_change() {
        let list = ["Work".to_owned()];
        assert_eq!(choice(&list, ""), 0);
        assert_eq!(choice(&list, "Work"), 1);
        assert_eq!(choice(&list, "Gone"), -1);
    }
}
