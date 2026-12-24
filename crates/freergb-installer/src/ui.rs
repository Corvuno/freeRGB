//! Connects the window (`ui/setup.slint`) with the install steps. All work runs
//! on worker threads; results come back through Slint's event loop.

#[allow(unsafe_code, clippy::all)]
mod generated {
    slint::include_modules!();
}

use crate::i18n::{german, t, tf};
use crate::platform::{self, Competitor, Options, Removal};
use crate::policy::{self, Action};
use crate::{payload, update_check};
use generated::{Mode, OtherApp, Page, Setup, SetupWindow, Tr};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// How long the last page stays when the app opens and nothing needs reading.
const READ_DONE: Duration = Duration::from_secs(4);

fn terms() -> String {
    let notice = if german() {
        include_str!("../../../packaging/windows/disclaimer-de.txt")
    } else {
        include_str!("../../../packaging/windows/disclaimer-en.txt")
    };
    format!(
        "{}\n\n{}",
        notice.trim_start_matches('\u{feff}').trim(),
        include_str!("../../../LICENSE-MIT").trim()
    )
}

pub fn run(uninstall: bool) -> Result<(), slint::PlatformError> {
    let window = SetupWindow::new()?;
    let tr = window.global::<Tr>();
    tr.on_lookup(|key, _| t(&key).into());
    tr.on_lookup_named(|key, name, _| tf(&key, &name).into());

    let existing = platform::existing();
    let dir = platform::installed_dir()
        .or_else(|| existing.as_ref().map(|e| e.dir.clone()))
        .unwrap_or_else(platform::default_dir);
    let mode = match policy::action(
        existing.as_ref().map(|e| e.version.as_str()),
        platform::VERSION,
    ) {
        _ if uninstall => Mode::Uninstall,
        Action::Install => Mode::Install,
        Action::Update => Mode::Update,
        Action::Repair => Mode::Repair,
        Action::Downgrade => Mode::Downgrade,
    };

    let setup = window.global::<Setup>();
    setup.set_windows(cfg!(windows));
    setup.set_version(platform::VERSION.into());
    setup.set_terms(terms().into());
    setup.set_mode(mode);
    setup.set_remove_only(uninstall);
    setup.set_folder(dir.display().to_string().into());
    setup.set_folder_fixed(existing.is_some());
    setup.set_safe_mode(platform::safe_mode());
    if let Some(old) = &existing {
        setup.set_installed_version(old.version.as_str().into());
        setup.set_start_menu(old.start_menu);
        setup.set_desktop(old.desktop);
    }
    // Basic function of the app, so a new installation includes it. An update
    // keeps what is there and offers the rest on the first page.
    setup.set_mainboard(cfg!(windows) && existing.as_ref().is_none_or(|old| old.mainboard));
    setup.set_offer_mainboard(cfg!(windows) && existing.as_ref().is_some_and(|old| !old.mainboard));
    let driver = platform::driver(&dir);
    setup.set_driver_present(driver.is_some());
    setup.set_remove_driver(driver == Some(true));
    setup.set_has_payload(
        std::env::current_exe()
            .ok()
            .and_then(|e| payload::read_index(&e).ok().flatten())
            .is_some(),
    );
    if uninstall {
        setup.set_page(Page::Remove);
    }

    let weak = window.as_weak();
    setup.on_close(|| {
        let _ = slint::quit_event_loop();
    });
    setup.on_begin({
        let weak = weak.clone();
        move || begin(&weak, false)
    });
    setup.on_begin_remove({
        let weak = weak.clone();
        move || begin(&weak, true)
    });
    setup.on_open_app({
        let weak = weak.clone();
        move || {
            let Some(w) = weak.upgrade() else { return };
            w.global::<Setup>().set_opening(true);
            let (dir, weak) = (folder(&w), weak.clone());
            std::thread::spawn(move || {
                let result = platform::launch_app(&dir);
                let _ = weak.upgrade_in_event_loop(move |w| {
                    let setup = w.global::<Setup>();
                    setup.set_opening(false);
                    match result {
                        Ok(()) => {
                            let _ = slint::quit_event_loop();
                        }
                        Err(notice) => show_notices(&setup, vec![notice]),
                    }
                });
            });
        }
    });
    // Closing the window half-way would leave a half-replaced program behind.
    window.window().on_close_requested({
        let weak = weak.clone();
        move || match weak.upgrade() {
            Some(w) if w.global::<Setup>().get_page() == Page::Working => {
                slint::CloseRequestResponse::KeepWindowShown
            }
            _ => slint::CloseRequestResponse::HideWindow,
        }
    });
    if !uninstall {
        mainboard_choice(&window);
        other_apps(&window);
        newer_release(&window);
    }
    #[cfg(debug_assertions)]
    preview(&window);
    window.run()
}

fn folder(window: &SetupWindow) -> PathBuf {
    PathBuf::from(window.global::<Setup>().get_folder().trim())
}

fn begin(weak: &Weak<SetupWindow>, remove: bool) {
    let Some(window) = weak.upgrade() else { return };
    let setup = window.global::<Setup>();
    let dir = folder(&window);
    if remove {
        setup.set_mode(Mode::Uninstall);
    }
    if !dir.is_absolute() {
        setup.set_page(Page::Options);
        return;
    }
    setup.set_progress(0.0);
    setup.set_status("".into());
    setup.set_log("".into());
    setup.set_page(Page::Working);
    let opts = Options {
        dir,
        start_menu: setup.get_start_menu(),
        desktop: setup.get_desktop(),
        autostart: setup.get_autostart(),
        // `install` checks for laptops again.
        mainboard: cfg!(windows) && setup.get_mainboard(),
        silent: false,
    };
    let removal = Removal {
        silent: false,
        data: setup.get_remove_data(),
        driver: setup.get_driver_present() && setup.get_remove_driver(),
    };
    let weak = weak.clone();
    std::thread::spawn(move || {
        let report = |value: f32, text: String| {
            let _ = weak.upgrade_in_event_loop(move |w| {
                let setup = w.global::<Setup>();
                setup.set_progress(value);
                setup.set_log(format!("{}{text}\n", setup.get_log()).into());
                setup.set_status(text.into());
            });
        };
        let result = if remove {
            platform::uninstall(&opts.dir, removal, &report)
        } else {
            platform::install(&opts, &report)
        };
        // Asked for by installing it: the app opens by itself and guides through
        // its setup at the first start.
        let mut opened = false;
        let result = result.map(|mut notices| {
            if !remove {
                report(1.0, t("step.open"));
                match platform::launch_app(&opts.dir) {
                    Ok(()) => opened = true,
                    Err(notice) if notice.is_empty() => {}
                    Err(notice) => notices.push(notice),
                }
            }
            notices
        });
        let _ = weak.upgrade_in_event_loop(move |w| {
            let setup = w.global::<Setup>();
            match result {
                Ok(notices) => {
                    setup.set_opened(opened);
                    if opened && notices.is_empty() {
                        slint::Timer::single_shot(READ_DONE, || {
                            let _ = slint::quit_event_loop();
                        });
                    }
                    show_notices(&setup, notices);
                    setup.set_page(Page::Done);
                }
                Err(e) => {
                    setup.set_error(e.to_string().into());
                    setup.set_page(Page::Failed);
                }
            }
        });
    });
}

fn show_notices(setup: &Setup, notices: Vec<String>) {
    let notices: Vec<slint::SharedString> = notices.into_iter().map(Into::into).collect();
    setup.set_notices(ModelRc::new(VecModel::from(notices)));
}

/// The driver is never offered on laptops. Asking Windows takes a moment.
fn mainboard_choice(window: &SetupWindow) {
    if !cfg!(windows) {
        return;
    }
    window
        .global::<Setup>()
        .set_mainboard_blocked(t("setup.mainboard.checking").into());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let portable = platform::is_portable();
        let _ = weak.upgrade_in_event_loop(move |w| {
            let setup = w.global::<Setup>();
            let reason = if portable {
                setup.set_mainboard(false);
                t("setup.mainboard.laptop")
            } else {
                String::new()
            };
            setup.set_mainboard_blocked(reason.into());
        });
    });
}

/// Other RGB programs. Nothing is preselected and nothing happens unasked.
fn other_apps(window: &SetupWindow) {
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let found = platform::scan_competitors();
        if !found.is_empty() {
            let _ = weak.upgrade_in_event_loop(move |w| show_others(&w, found));
        }
    });
}

fn show_others(window: &SetupWindow, found: Vec<Competitor>) {
    let rows: Vec<OtherApp> = found
        .iter()
        .map(|c| OtherApp {
            name: c.name.as_str().into(),
            publisher: c.publisher.as_str().into(),
            selected: false,
            note: c.note.as_str().into(),
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    let apps = Rc::new(RefCell::new(found));
    let setup = window.global::<Setup>();
    setup.set_others(model.clone().into());
    setup.set_others_selected(0);

    let weak = window.as_weak();
    setup.on_toggle_other({
        let (apps, weak) = (apps.clone(), weak.clone());
        move |index, on| {
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            if let Some(app) = apps.borrow_mut().get_mut(index) {
                app.selected = on;
            }
            if let Some(mut row) = model.row_data(index) {
                row.selected = on;
                model.set_row_data(index, row);
            }
            if let Some(w) = weak.upgrade() {
                let count = apps.borrow().iter().filter(|a| a.selected).count();
                let setup = w.global::<Setup>();
                setup.set_others_selected(count as i32);
                setup.set_others_confirm(false);
            }
        }
    });
    setup.on_run_others(move || {
        let Some(w) = weak.upgrade() else { return };
        w.global::<Setup>().set_others_busy(true);
        let (mut list, weak) = (apps.borrow().clone(), weak.clone());
        std::thread::spawn(move || {
            for app in list.iter_mut().filter(|a| a.selected) {
                app.note = platform::uninstall_competitor(app).unwrap_or_else(|e| e);
                app.selected = false;
            }
            let _ = weak.upgrade_in_event_loop(move |w| {
                w.global::<Setup>().set_others_busy(false);
                show_others(&w, list);
            });
        });
    });
}

fn newer_release(window: &SetupWindow) {
    let weak = window.as_weak();
    update_check::check(move |update| {
        let Some(update) = update else { return };
        let _ = weak.upgrade_in_event_loop(move |w| {
            let setup = w.global::<Setup>();
            setup.set_newer_version(update.version.as_str().into());
            setup.set_newer_state("available".into());
            let weak = w.as_weak();
            setup.on_get_newer(move || {
                let Some(w) = weak.upgrade() else { return };
                w.global::<Setup>().set_newer_state("loading".into());
                let weak = weak.clone();
                update_check::fetch(update.clone(), move |result| {
                    let _ = weak.upgrade_in_event_loop(move |w| match result {
                        // The newer setup is running now.
                        Ok(()) => {
                            let _ = slint::quit_event_loop();
                        }
                        Err(_) => w.global::<Setup>().set_newer_state("failed".into()),
                    });
                });
            });
        });
    });
}

/// `FREERGB_SETUP_PREVIEW=<page>` shows a page with sample data, for screenshots.
#[cfg(debug_assertions)]
fn preview(window: &SetupWindow) {
    let Ok(page) = std::env::var("FREERGB_SETUP_PREVIEW") else {
        return;
    };
    let setup = window.global::<Setup>();
    setup.set_has_payload(true);
    setup.set_windows(true);
    setup.set_mainboard(true);
    setup.set_folder("C:\\Program Files\\freeRGB".into());
    setup.set_log("freergbd.exe\nfreergb-gui.exe\nfreergb-launcher.exe\n".into());
    match page.as_str() {
        "install" => setup.set_accepted(true),
        "notices" => {
            setup.set_newer_version("0.1.0-beta.10".into());
            setup.set_newer_state("available".into());
            show_others(window, sample_apps());
        }
        "update" => {
            setup.set_mode(Mode::Update);
            setup.set_installed_version("0.1.0-beta.7".into());
            setup.set_mainboard(false);
            setup.set_offer_mainboard(true);
        }
        "repair" => setup.set_mode(Mode::Repair),
        "options" => setup.set_page(Page::Options),
        "options-off" => {
            setup.set_mainboard(false);
            setup.set_page(Page::Options);
        }
        "fresh-laptop" => {
            setup.set_mainboard(false);
            setup.set_mainboard_blocked(t("setup.mainboard.laptop").into());
        }
        "not-opened" => {
            show_notices(
                &setup,
                vec![tf(
                    "notice.not_opened",
                    "C:\\Program Files\\freeRGB\\setup.log",
                )],
            );
            setup.set_page(Page::Done);
        }
        "driver-failed" => {
            setup.set_opened(true);
            show_notices(&setup, vec![t("notice.mainboard_driver")]);
            setup.set_page(Page::Done);
        }
        "options-laptop" => {
            setup.set_mainboard(false);
            setup.set_mainboard_blocked(t("setup.mainboard.laptop").into());
            setup.set_page(Page::Options);
        }
        "terms" => setup.set_page(Page::Terms),
        "others" => {
            show_others(window, sample_apps());
            setup.set_page(Page::Others);
        }
        "remove" => {
            setup.set_driver_present(true);
            setup.set_page(Page::Remove);
        }
        "working" => {
            setup.set_progress(0.46);
            setup.set_status(tf("step.unpack", "freergb-gui.exe").into());
            setup.set_page(Page::Working);
        }
        "done" => {
            setup.set_opened(true);
            setup.set_page(Page::Done);
        }
        "done-closed" => setup.set_page(Page::Done),
        "failed" => {
            setup.set_error(t("error.daemon").into());
            setup.set_page(Page::Failed);
        }
        _ => {}
    }
}

#[cfg(debug_assertions)]
fn sample_apps() -> Vec<Competitor> {
    [
        ("Corsair iCUE 5 Software", "Corsair"),
        ("SignalRgb", "WhirlwindFX"),
    ]
    .map(|(name, publisher)| Competitor {
        hive: "HKLM".into(),
        key: String::new(),
        name: name.into(),
        publisher: publisher.into(),
        command: String::new(),
        selected: false,
        note: String::new(),
    })
    .to_vec()
}
