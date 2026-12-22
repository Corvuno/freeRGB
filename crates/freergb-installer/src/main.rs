//! freeRGB Setup: self-written installer and uninstaller in the app's design.
//!
//! Usage (Inno-compatible switches are accepted for scripts and CI):
//!   freergb-setup                               install wizard (payload must be attached)
//!   freergb-setup /VERYSILENT [/DIR="…"] [/TASKS=startmenu,desktopicon] [/LOG="…"] [/WITHMAINBOARD]
//!   unins000.exe | freergb-setup --uninstall    uninstall (add /VERYSILENT for no window)
//!   freergb-setup --pack <dir> <out>            attach `<dir>` as payload, write `<out>`

#![cfg_attr(windows, windows_subsystem = "windows")]

mod payload;
mod platform;
mod policy;
#[allow(dead_code)]
#[path = "../../freergb-gui/src/theme.rs"]
mod theme;
mod update_check;

use eframe::egui;
use platform::{Competitor, Options};
use std::path::PathBuf;
use std::sync::mpsc;

const LICENSE: &str = concat!(
    include_str!("../../../packaging/windows/disclaimer-de.txt"),
    "\n\n────────────────────────────────────────\n\n",
    include_str!("../../../LICENSE-MIT")
);

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.first().map(String::as_str) == Some("--pack") {
        let (Some(dir), Some(out)) = (args.get(1), args.get(2)) else {
            eprintln!("Aufruf: freergb-setup --pack <ordner> <ausgabe>");
            std::process::exit(2);
        };
        let stub = std::env::current_exe().expect("eigener Pfad");
        match payload::pack(&stub, dir.as_ref(), out.as_ref()) {
            Ok(n) => println!("{n} Dateien gepackt -> {out}"),
            Err(e) => {
                eprintln!("Fehler: {e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }

    let cli = policy::parse_cli(&args);
    let uninstall = cli.uninstall || platform::is_uninstaller_exe();

    #[cfg(windows)]
    if !platform::is_elevated() {
        // Silent runs never raise a UAC prompt; they fail like Inno's /VERYSILENT.
        if cli.silent {
            silent_log(&cli, "Fehler: Administratorrechte erforderlich.");
            std::process::exit(5);
        }
        if platform::relaunch_elevated() {
            return Ok(());
        }
    }

    if cli.silent {
        std::process::exit(run_silent(&cli, uninstall));
    }

    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icons/freergb-64.png"))
            .ok();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(if uninstall {
            "freeRGB deinstallieren"
        } else {
            "freeRGB Setup"
        })
        .with_inner_size([660.0, 460.0])
        .with_resizable(false);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    eframe::run_native(
        "freeRGB Setup",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            let mut setup = Setup::new(uninstall);
            if !uninstall {
                setup.update = Some(update_check::spawn_check(&cc.egui_ctx));
            }
            Ok(Box::new(setup))
        }),
    )
}

fn silent_log(cli: &policy::Cli, line: &str) {
    if let Some(path) = &cli.log {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
    println!("{line}");
}

fn run_silent(cli: &policy::Cli, uninstall: bool) -> i32 {
    let report = |_: f32, msg: String| silent_log(cli, &msg);
    silent_log(
        cli,
        &format!(
            "freeRGB Setup {} ({})",
            platform::VERSION,
            if uninstall {
                "Deinstallation"
            } else {
                "Installation"
            }
        ),
    );
    let result = if uninstall {
        platform::installed_dir()
            .ok_or_else(|| {
                std::io::Error::other("Keine freeRGB-Installation neben diesem Programm gefunden.")
            })
            .and_then(|d| platform::uninstall(&d, true, &report))
    } else {
        // Inno defaults: Start menu on, desktop off; /TASKS replaces the set.
        let tasks = cli
            .tasks
            .clone()
            .unwrap_or_else(|| vec!["startmenu".into()]);
        let opts = Options {
            dir: cli
                .dir
                .clone()
                .map(PathBuf::from)
                .unwrap_or_else(platform::default_dir),
            start_menu: tasks.iter().any(|t| t == "startmenu"),
            desktop: tasks.iter().any(|t| t == "desktopicon"),
            autostart: true,
            launch: false,
            mainboard: cli.with_mainboard,
            silent: true,
        };
        platform::install(&opts, &report)
    };
    match result {
        Ok(notices) => {
            for n in notices {
                silent_log(cli, &format!("Hinweis: {n}"));
            }
            0
        }
        Err(e) => {
            silent_log(cli, &format!("Fehler: {e}"));
            1
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Welcome,
    License,
    Competitors,
    Options,
    Working,
    Finished,
    Failed,
}

enum Msg {
    Progress(f32, String),
    Done(Result<platform::Notices, String>),
    Competitor(usize, Result<String, String>),
    CompetitorsDone,
}

struct Setup {
    uninstall: bool,
    page: Page,
    accepted: bool,
    opts: Options,
    dir_text: String,
    progress: f32,
    status: String,
    log: Vec<String>,
    error: String,
    notices: Vec<String>,
    rx: Option<mpsc::Receiver<Msg>>,
    has_payload: bool,
    competitors: Vec<Competitor>,
    confirm_competitors: bool,
    competitor_busy: bool,
    competitor_hint: String,
    update: Option<update_check::Shared>,
}

impl Setup {
    fn new(uninstall: bool) -> Self {
        let dir = if uninstall {
            platform::installed_dir().unwrap_or_else(platform::default_dir)
        } else {
            platform::default_dir()
        };
        let has_payload = std::env::current_exe()
            .ok()
            .and_then(|e| payload::read_index(&e).ok().flatten())
            .is_some();
        let competitors = if uninstall {
            Vec::new()
        } else {
            platform::scan_competitors()
        };
        Self {
            uninstall,
            page: Page::Welcome,
            accepted: false,
            dir_text: dir.display().to_string(),
            opts: Options {
                dir,
                start_menu: true,
                desktop: false,
                autostart: true,
                launch: true,
                // A kernel driver is the user's choice, never a default.
                mainboard: platform::mainboard_service_installed() && !platform::is_portable(),
                silent: false,
            },
            progress: 0.0,
            status: String::new(),
            log: Vec::new(),
            error: String::new(),
            notices: Vec::new(),
            rx: None,
            has_payload,
            competitors,
            confirm_competitors: false,
            competitor_busy: false,
            competitor_hint: String::new(),
            update: None,
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        self.opts.dir = PathBuf::from(self.dir_text.trim());
        let (tx, rx) = mpsc::channel();
        let opts = self.opts.clone();
        let uninstall = self.uninstall;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let report = |p: f32, m: String| {
                let _ = tx.send(Msg::Progress(p, m));
                ctx.request_repaint();
            };
            let result = if uninstall {
                platform::uninstall(&opts.dir, false, &report)
            } else {
                platform::install(&opts, &report)
            };
            let _ = tx.send(Msg::Done(result.map_err(|e| e.to_string())));
            ctx.request_repaint();
        });
        self.rx = Some(rx);
        self.page = Page::Working;
    }

    fn run_competitor_uninstallers(&mut self, ctx: &egui::Context) {
        let jobs: Vec<(usize, Competitor)> = self
            .competitors
            .iter()
            .enumerate()
            .filter(|(_, c)| c.selected && !c.attempted)
            .map(|(i, c)| (i, c.clone()))
            .collect();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for (i, c) in jobs {
                let _ = tx.send(Msg::Competitor(i, platform::uninstall_competitor(&c)));
                ctx.request_repaint();
            }
            let _ = tx.send(Msg::CompetitorsDone);
            ctx.request_repaint();
        });
        self.rx = Some(rx);
        self.competitor_busy = true;
        self.competitor_hint = "Hersteller-Deinstaller laufen …".into();
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Progress(p, m) => {
                    self.progress = p;
                    self.status = m.clone();
                    self.log.push(m);
                }
                Msg::Done(Ok(notices)) => {
                    self.notices = notices;
                    self.page = Page::Finished;
                }
                Msg::Done(Err(e)) => {
                    self.error = e;
                    self.page = Page::Failed;
                }
                Msg::Competitor(i, result) => {
                    if let Some(c) = self.competitors.get_mut(i) {
                        if result.is_ok() {
                            c.attempted = true;
                            c.selected = false;
                        }
                    }
                    self.log.push(result.unwrap_or_else(|e| e));
                }
                Msg::CompetitorsDone => {
                    self.competitor_busy = false;
                    self.competitor_hint = "Deinstaller beendet. Bitte in Windows-Apps prüfen, ob das Produkt entfernt \
                                            wurde. „Weiter“ installiert freeRGB."
                        .into();
                }
            }
        }
    }

    fn steps(&self) -> Vec<(&'static str, Page)> {
        if self.uninstall {
            return vec![
                ("Start", Page::Welcome),
                ("Entfernen", Page::Working),
                ("Fertig", Page::Finished),
            ];
        }
        let mut steps = vec![("Willkommen", Page::Welcome), ("Lizenz", Page::License)];
        if !self.competitors.is_empty() {
            steps.push(("Andere RGB-Programme", Page::Competitors));
        }
        steps.extend([
            ("Optionen", Page::Options),
            ("Installation", Page::Working),
            ("Fertig", Page::Finished),
        ]);
        steps
    }
}

impl eframe::App for Setup {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();

        // Left rail: logo + step list, like the app's navigation sidebar.
        egui::SidePanel::left("steps")
            .exact_width(180.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(theme::BG)
                    .inner_margin(egui::Margin::symmetric(16.0, 20.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                    ui.painter().circle_stroke(
                        rect.center(),
                        9.0_f32,
                        egui::Stroke::new(3.0_f32, theme::ACCENT),
                    );
                    ui.label(
                        egui::RichText::new("freeRGB")
                            .font(theme::semibold(18.0))
                            .color(theme::TEXT),
                    );
                });
                ui.label(
                    egui::RichText::new(format!("Version {}", platform::VERSION))
                        .small()
                        .weak(),
                );
                ui.add_space(22.0);
                let current = if self.page == Page::Failed {
                    Page::Working
                } else {
                    self.page
                };
                let steps = self.steps();
                let idx = steps.iter().position(|(_, p)| *p == current).unwrap_or(0);
                for (i, (name, _)) in steps.iter().enumerate() {
                    let (dot, color) = if i < idx {
                        ("✓", theme::GOOD)
                    } else if i == idx {
                        ("●", theme::ACCENT)
                    } else {
                        ("○", ui.visuals().weak_text_color())
                    };
                    // Sidebar item like the app's navigation (`h-9 rounded-control`).
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 36.0),
                        egui::Sense::hover(),
                    );
                    if i == idx {
                        ui.painter().rect_filled(
                            rect,
                            egui::Rounding::same(theme::RADIUS_CONTROL),
                            theme::SURFACE_RAISED,
                        );
                    }
                    ui.painter().text(
                        rect.left_center() + egui::vec2(12.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        dot,
                        egui::FontId::proportional(13.0),
                        color,
                    );
                    ui.painter().text(
                        rect.left_center() + egui::vec2(32.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        *name,
                        egui::FontId::proportional(14.0),
                        if i == idx {
                            theme::TEXT
                        } else {
                            theme::TEXT_MUTED
                        },
                    );
                    ui.add_space(2.0);
                }
            });

        egui::TopBottomPanel::bottom("buttons")
            .frame(
                egui::Frame::none()
                    .fill(theme::SURFACE)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(24.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.buttons(ui, ctx)
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::SURFACE)
                    .rounding(egui::Rounding {
                        nw: 20.0,
                        ..Default::default()
                    })
                    .inner_margin(egui::Margin::same(28.0)),
            )
            .show(ctx, |ui| self.body(ui, ctx));
    }
}

fn primary(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    let button = theme::primary(text).min_size(egui::vec2(110.0, 36.0));
    ui.add_enabled(enabled, button).clicked()
}

fn secondary(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        egui::Button::new(text).min_size(egui::vec2(90.0, 36.0)),
    )
    .clicked()
}

fn heading(ui: &mut egui::Ui, title: &str, sub: &str) {
    ui.label(
        egui::RichText::new(title)
            .font(theme::semibold(28.0))
            .color(theme::TEXT),
    );
    ui.add_space(4.0);
    ui.label(egui::RichText::new(sub).color(theme::TEXT_MUTED));
    ui.add_space(16.0);
}

fn dark_box(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    theme::card()
        .inner_margin(egui::Margin::same(14.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
}

impl Setup {
    fn after_license(&self) -> Page {
        if self.competitors.is_empty() {
            Page::Options
        } else {
            Page::Competitors
        }
    }

    fn update_banner(&mut self, ui: &mut egui::Ui) {
        use update_check::State;
        let Some(shared) = &self.update else { return };
        let state = update_check::get(shared);
        ui.add_space(14.0);
        match state {
            State::Checking => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Suche nach neuerer Version …").weak());
                });
            }
            State::Current => {}
            State::Available(update) => {
                theme::card().show(ui, |ui| {
                    ui.colored_label(
                        theme::ACCENT,
                        format!(
                            "Eine neuere Version ist verfügbar: {} (dieses Setup: {})",
                            update.version,
                            env!("CARGO_PKG_VERSION")
                        ),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if primary(ui, "Neueste Version installieren", true) {
                            update_check::spawn_update(shared, ui.ctx());
                        }
                        if secondary(ui, "Diese Version verwenden", true) {
                            *shared.lock().unwrap_or_else(|e| e.into_inner()) = State::Current;
                        }
                    });
                });
            }
            State::Downloading(version) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!(
                        "Lade freeRGB {version} herunter und prüfe die Signatur …"
                    ));
                });
            }
            State::Started => {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            State::Failed(error) => {
                ui.colored_label(
                    theme::WARN,
                    format!("Update fehlgeschlagen, es wird diese Version installiert: {error}"),
                );
            }
        }
    }

    fn buttons(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let close = |ctx: &egui::Context| ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        match self.page {
            Page::Welcome => {
                let label = if self.uninstall {
                    "Deinstallieren"
                } else {
                    "Weiter"
                };
                let ok = self.uninstall || self.has_payload;
                if primary(ui, label, ok) {
                    if self.uninstall {
                        self.start(ctx);
                    } else {
                        self.page = Page::License;
                    }
                }
                if secondary(ui, "Abbrechen", true) {
                    close(ctx);
                }
            }
            Page::License => {
                if primary(ui, "Weiter", self.accepted) {
                    self.page = self.after_license();
                }
                if secondary(ui, "Zurück", true) {
                    self.page = Page::Welcome;
                }
            }
            Page::Competitors => {
                let free = !self.competitor_busy;
                if primary(ui, "Weiter", free) {
                    self.page = Page::Options;
                }
                if secondary(ui, "Zurück", free) {
                    self.page = Page::License;
                }
            }
            Page::Options => {
                if primary(ui, "Installieren", !self.dir_text.trim().is_empty()) {
                    self.start(ctx);
                }
                if secondary(ui, "Zurück", true) {
                    self.page = self.after_license();
                }
            }
            Page::Working => {
                ui.add_enabled(
                    false,
                    egui::Button::new("Bitte warten …").min_size(egui::vec2(110.0, 32.0)),
                );
            }
            Page::Finished => {
                if primary(ui, "Schließen", true) {
                    if !self.uninstall && self.opts.launch {
                        platform::launch_app(&self.opts.dir);
                    }
                    close(ctx);
                }
            }
            Page::Failed => {
                if primary(ui, "Schließen", true) {
                    close(ctx);
                }
            }
        }
    }

    fn body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        match self.page {
            Page::Welcome if self.uninstall => {
                heading(
                    ui,
                    "freeRGB deinstallieren",
                    "freeRGB wird von diesem Computer entfernt.",
                );
                ui.label(format!("Installationsordner:\n{}", self.opts.dir.display()));
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("Deine Profile und Einstellungen bleiben erhalten.").weak(),
                );
            }
            Page::Welcome => {
                heading(
                    ui,
                    "Willkommen bei freeRGB",
                    "Freie RGB-Steuerung für alle deine Geräte.",
                );
                ui.label("Dieser Assistent installiert freeRGB auf deinem Computer.");
                ui.add_space(8.0);
                ui.label("Schließe vorher alle laufenden freeRGB-Fenster. Klicke auf „Weiter“, um fortzufahren.");
                self.update_banner(ui);
                if !self.has_payload {
                    ui.add_space(14.0);
                    ui.colored_label(theme::BAD, "Dieses Setup enthält keine Programmdateien. Es muss mit --pack erzeugt werden.");
                }
            }
            Page::License => {
                heading(
                    ui,
                    "Lizenz und Hinweise",
                    "Bitte lies die folgenden Bedingungen.",
                );
                dark_box(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(200.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(egui::RichText::new(LICENSE).small().monospace());
                        });
                });
                ui.add_space(10.0);
                ui.checkbox(&mut self.accepted, "Ich akzeptiere die Bedingungen");
            }
            Page::Competitors => self.competitors_page(ui, ctx),
            Page::Options => {
                heading(
                    ui,
                    "Optionen",
                    "Wo und wie soll freeRGB installiert werden?",
                );
                ui.label("Installationsordner");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.dir_text).desired_width(330.0));
                    if ui.button("Standard").clicked() {
                        self.dir_text = platform::default_dir().display().to_string();
                    }
                });
                ui.add_space(12.0);
                ui.checkbox(&mut self.opts.start_menu, "Startmenü-Eintrag anlegen");
                ui.checkbox(&mut self.opts.desktop, "Desktop-Verknüpfung anlegen");
                if platform::is_portable() {
                    ui.label("Die Mainboard-Lüftersteuerung gibt es auf Laptops nicht: Die Suche nach Lüfterchips kann dort Windows einfrieren.");
                } else if cfg!(windows) {
                    ui.checkbox(&mut self.opts.mainboard, "Mainboard-Lüfter- und Sensorunterstützung einrichten")
                        .on_hover_text(".NET 4.8, PawnIO-Treiber und den geschützten freeRGB-Dienst installieren, falls nötig. Der Dienst startet mit Windows und greift auf die Lüfterchips des Mainboards zu.");
                } else {
                    ui.checkbox(
                        &mut self.opts.autostart,
                        "freeRGB-Dienst beim Anmelden starten",
                    );
                }
                ui.checkbox(
                    &mut self.opts.launch,
                    "freeRGB nach der Installation öffnen",
                );
            }
            Page::Working => {
                let title = if self.uninstall {
                    "Wird entfernt …"
                } else {
                    "Wird installiert …"
                };
                heading(ui, title, &self.status.clone());
                ui.add(
                    egui::ProgressBar::new(self.progress)
                        .fill(theme::ACCENT)
                        .show_percentage(),
                );
                ui.add_space(10.0);
                self.log_box(ui);
            }
            Page::Finished => {
                let (title, sub) = if self.uninstall {
                    (
                        "freeRGB wurde entfernt",
                        "Danke, dass du freeRGB benutzt hast.",
                    )
                } else {
                    ("Installation abgeschlossen", "freeRGB ist bereit.")
                };
                heading(ui, title, sub);
                ui.colored_label(theme::GOOD, "✓ Alles erledigt.");
                for notice in &self.notices {
                    ui.add_space(8.0);
                    ui.colored_label(theme::WARN, notice);
                }
                if !self.uninstall && platform::needs_udev_hint(&self.opts) {
                    ui.add_space(10.0);
                    ui.colored_label(
                        theme::WARN,
                        "Hinweis: Für USB-Gerätezugriff ohne root das Setup einmal mit sudo starten (installiert die udev-Regeln).",
                    );
                }
            }
            Page::Failed => {
                heading(
                    ui,
                    "Das hat nicht geklappt",
                    "Die Aktion wurde abgebrochen.",
                );
                ui.colored_label(theme::BAD, &self.error);
                ui.add_space(10.0);
                self.log_box(ui);
            }
        }
    }

    fn competitors_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        heading(
            ui,
            "Andere RGB-Programme",
            "Optional: Konkurrenzprodukte deinstallieren. Nichts ist vorausgewählt; „Weiter“ allein entfernt nichts.",
        );
        dark_box(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(130.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for c in &mut self.competitors {
                        let label = format!("{} ({})", c.name, c.publisher);
                        if c.attempted {
                            ui.colored_label(theme::GOOD, format!("✓ {label}"));
                        } else {
                            ui.add_enabled(
                                !self.competitor_busy,
                                egui::Checkbox::new(&mut c.selected, label),
                            );
                        }
                    }
                });
        });
        ui.add_space(8.0);
        let any = self.competitors.iter().any(|c| c.selected && !c.attempted);
        if self.confirm_competitors {
            ui.colored_label(
                theme::WARN,
                "Einstellungen und Funktionen dieser Produkte können verloren gehen. Herstellerdialoge und ggf. eine \
                 Windows-Administratorabfrage folgen. freeRGB löscht keine Treiber oder Reste selbst.",
            );
            ui.horizontal(|ui| {
                if primary(ui, "Ja, Deinstaller starten", true) {
                    self.confirm_competitors = false;
                    self.run_competitor_uninstallers(ctx);
                }
                if secondary(ui, "Abbrechen", true) {
                    self.confirm_competitors = false;
                }
            });
        } else if ui
            .add_enabled(
                any && !self.competitor_busy,
                egui::Button::new("Ausgewählte Hersteller-Deinstaller starten"),
            )
            .clicked()
        {
            self.confirm_competitors = true;
        }
        ui.add_space(6.0);
        let hint = if self.competitor_hint.is_empty() {
            "SignalRGB, Razer Synapse/Chroma/Central, Corsair iCUE, OpenRGB und Logitech G HUB werden anhand ihrer \
             Windows-App-Einträge erkannt."
        } else {
            self.competitor_hint.as_str()
        };
        ui.label(egui::RichText::new(hint).small().weak());
        for line in self.log.iter().rev().take(3) {
            ui.label(egui::RichText::new(line).small());
        }
    }

    fn log_box(&self, ui: &mut egui::Ui) {
        dark_box(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(170.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for line in &self.log {
                        ui.label(egui::RichText::new(line).small().weak());
                    }
                });
        });
    }
}
