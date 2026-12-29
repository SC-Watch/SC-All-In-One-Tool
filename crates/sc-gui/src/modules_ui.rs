//! The modules - SC Watch, the Mining overlay and SC Watch MFD: their card in
//! Settings, their part of "Launch with", their own pages, and installing,
//! updating, starting and stopping them.
//! Asking GitHub, downloading, installing and looking for running programs
//! happen on background threads; the window only shows where they are.

use crate::pages::{page_header, path_label};
use crate::picker::{Kind, Purpose};
use crate::theme::*;
use crate::{App, Page, Tone};
use eframe::egui::{self, Align, Layout, RichText, Ui};
use sc_core::modules::{self, Installed, Launched, ModuleId, Modules, Scan, State, Supervisor};
use sc_core::update::{self, Release};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What GitHub said about a module's newest release.
#[derive(Clone, Debug, Default)]
enum Latest {
    #[default]
    Unknown,
    Checking,
    /// `None`: no published release for this system yet.
    Known(Option<Box<Release>>),
    Failed(String),
}

/// An install or update under way.
#[derive(Clone, Default)]
enum Job {
    #[default]
    Idle,
    Downloading {
        release: Release,
        done: u64,
        total: Option<u64>,
    },
    /// Downloaded and checked; it goes in once the module has stopped.
    Ready {
        release: Release,
        package: Arc<Vec<u8>>,
    },
    Installing {
        release: Release,
    },
    Failed {
        message: String,
        release: Release,
    },
}

type Shared<T> = Arc<Mutex<T>>;

fn get<T: Clone + Default>(s: &Shared<T>) -> T {
    s.lock().map(|v| v.clone()).unwrap_or_default()
}

fn put<T>(s: &Shared<T>, value: T) {
    if let Ok(mut v) = s.lock() {
        *v = value;
    }
}

type Finished = (ModuleId, Result<Installed, String>);

/// A sidebar entry: page, icon, name and badge.
pub type NavItem = (Page, &'static str, &'static str, Option<(String, egui::Color32)>);

pub struct ModulesState {
    pub sup: Supervisor,
    /// What is installed, read again after every change.
    installed: HashMap<ModuleId, Option<Installed>>,
    latest: HashMap<ModuleId, Shared<Latest>>,
    jobs: HashMap<ModuleId, Shared<Job>>,
    finished_tx: Sender<Finished>,
    finished: Receiver<Finished>,
    scans: Receiver<Scan>,
    /// Look for running modules only while any is turned on.
    scanning: Arc<AtomicBool>,
    /// Start these once the first look at what runs is in.
    autostart: Option<Vec<ModuleId>>,
    /// Modules stopped for an update, to start again after it.
    restart_after: HashSet<ModuleId>,
    /// The output shown, and when it was read.
    output: HashMap<ModuleId, (String, Instant)>,
    confirm_remove: Option<ModuleId>,
    /// SC Watch's page and whether its own mining overlay is on, and when
    /// they were read from its settings.
    watch_info: Option<(String, bool, Instant)>,
}

impl ModulesState {
    pub fn new(ctx: &egui::Context, config: &sc_core::data::Config) -> Self {
        let modules = Modules::locate().unwrap_or_else(|_| Modules::at("modules"));
        let enabled = enabled_ids(&config.modules);
        let scanning = Arc::new(AtomicBool::new(!enabled.is_empty()));
        let (scan_tx, scans) = mpsc::channel();
        {
            let scanning = scanning.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                loop {
                    if scanning.load(Ordering::Relaxed) {
                        if scan_tx.send(Scan::now()).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            });
        }
        let (finished_tx, finished) = mpsc::channel();
        let autostart: Vec<ModuleId> =
            enabled_ids(&config.modules_autostart).into_iter().filter(|id| enabled.contains(id)).collect();
        let mut state = ModulesState {
            installed: ModuleId::ALL.iter().map(|id| (*id, modules.installed(*id))).collect(),
            sup: Supervisor::new(modules),
            latest: ModuleId::ALL.iter().map(|id| (*id, Shared::default())).collect(),
            jobs: ModuleId::ALL.iter().map(|id| (*id, Shared::default())).collect(),
            finished_tx,
            finished,
            scans,
            scanning,
            autostart: Some(autostart),
            restart_after: HashSet::new(),
            output: HashMap::new(),
            confirm_remove: None,
            watch_info: None,
        };
        if !config.skip_update_check {
            for id in enabled {
                state.check(ctx, id);
            }
        }
        state
    }

    pub fn installed(&self, id: ModuleId) -> Option<Installed> {
        self.installed.get(&id).cloned().flatten()
    }

    fn refresh_installed(&mut self, id: ModuleId) {
        self.installed.insert(id, self.sup.modules.installed(id));
    }

    /// SC Watch's page address and whether its own mining overlay is on,
    /// read from its settings at most every two seconds.
    fn watch_info(&mut self) -> (String, bool) {
        if self.watch_info.as_ref().is_none_or(|(_, _, at)| at.elapsed() > Duration::from_secs(2)) {
            let m = &self.sup.modules;
            self.watch_info = Some((m.sc_watch_page(), m.sc_watch_mining_overlay_on(), Instant::now()));
        }
        let (page, on, _) = self.watch_info.clone().expect("just read");
        (page, on)
    }

    fn latest(&self, id: ModuleId) -> Latest {
        get(&self.latest[&id])
    }

    fn job(&self, id: ModuleId) -> Job {
        get(&self.jobs[&id])
    }

    /// Whether an install or update of it is under way: its files may be
    /// changing.
    fn busy(&self, id: ModuleId) -> bool {
        !matches!(self.job(id), Job::Idle | Job::Failed { .. })
    }

    /// Whether a newer release than the installed one is known.
    pub fn update_available(&self, id: ModuleId) -> Option<Release> {
        let installed = self.installed(id)?;
        match self.latest(id) {
            Latest::Known(Some(r)) if installed.outdated_by(&r) => Some(*r),
            _ => None,
        }
    }

    /// Ask GitHub for the module's newest release.
    fn check(&mut self, ctx: &egui::Context, id: ModuleId) {
        let latest = self.latest[&id].clone();
        if matches!(get(&latest), Latest::Checking) {
            return;
        }
        put(&latest, Latest::Checking);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let answer = match modules::latest(id) {
                Ok(r) => Latest::Known(r.map(Box::new)),
                Err(e) => Latest::Failed(format!("{e:#}")),
            };
            put(&latest, answer);
            ctx.request_repaint();
        });
    }

    /// Download and check `release`; it is installed once the module is not
    /// running (see [`App::modules_housekeeping`]).
    fn begin_install(&mut self, ctx: &egui::Context, id: ModuleId, release: Release) {
        let job = self.jobs[&id].clone();
        if !matches!(get(&job), Job::Idle | Job::Failed { .. }) {
            return;
        }
        put(&job, Job::Downloading { release: release.clone(), done: 0, total: release.package_size });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let progress = |done: u64, total: Option<u64>| {
                put(
                    &job,
                    Job::Downloading {
                        release: release.clone(),
                        done,
                        total: total.or(release.package_size),
                    },
                );
                ctx.request_repaint_after(Duration::from_millis(100));
            };
            let next = match update::download(&release, progress) {
                Ok(bytes) => Job::Ready { release: release.clone(), package: Arc::new(bytes) },
                Err(e) => Job::Failed { message: format!("{e:#}"), release: release.clone() },
            };
            put(&job, next);
            ctx.request_repaint();
        });
    }

    fn install_now(&mut self, ctx: &egui::Context, id: ModuleId, release: Release, package: Arc<Vec<u8>>) {
        let job = self.jobs[&id].clone();
        put(&job, Job::Installing { release: release.clone() });
        let modules = self.sup.modules.clone();
        let tx = self.finished_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = modules.install_package(id, &package, &release.package_name, &release.tag);
            match &result {
                Ok(_) => put(&job, Job::Idle),
                Err(e) => put(&job, Job::Failed { message: format!("{e:#}"), release: release.clone() }),
            }
            let _ = tx.send((id, result.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }
}

fn enabled_ids(keys: &[String]) -> Vec<ModuleId> {
    ModuleId::ALL.into_iter().filter(|id| keys.iter().any(|k| k == id.key())).collect()
}

fn megabytes(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / 1_048_576.0)
}

fn icon(id: ModuleId) -> &'static str {
    match id {
        ModuleId::ScWatch => "👁",
        ModuleId::MiningOverlay => "⛏",
        ModuleId::Mfd => "🖥",
    }
}

/// What a click on a module's page asks for, done after drawing.
enum Do {
    Check,
    Install(Release),
    Start(&'static [&'static str]),
    Stop,
    Open(String),
    Autostart(bool),
    WithLaunchAll(bool),
    ImportData,
    Remove,
    Retry(Release),
}

impl App {
    pub fn module_enabled(&self, id: ModuleId) -> bool {
        self.config.modules.iter().any(|k| k == id.key())
    }

    /// Modules with a page in the sidebar: (page, icon, name, badge).
    pub fn module_nav_items(&self) -> Vec<NavItem> {
        ModuleId::ALL
            .into_iter()
            .filter(|id| self.module_enabled(*id))
            .map(|id| {
                let badge = match self.mods.sup.state(id) {
                    State::Running { .. } => Some(("ON".to_string(), GREEN)),
                    State::Stopping => Some(("…".to_string(), AMBER)),
                    State::Stopped if self.mods.update_available(id).is_some() => {
                        Some(("NEW".to_string(), ACCENT))
                    }
                    State::Stopped => None,
                };
                (Page::Module(id), icon(id), id.name(), badge)
            })
            .collect()
    }

    fn set_module_enabled(&mut self, ctx: &egui::Context, id: ModuleId, on: bool) {
        self.config.modules.retain(|k| k != id.key());
        if on {
            self.config.modules.push(id.key().to_string());
            self.mods.refresh_installed(id);
            if !matches!(self.mods.latest(id), Latest::Known(_)) {
                self.mods.check(ctx, id);
            }
        } else {
            if self.mods.sup.running_from_folder(id) {
                self.mods.sup.stop(id);
            }
            if self.page == Page::Module(id) {
                self.page = Page::Settings;
            }
        }
        self.mods.scanning.store(!self.config.modules.is_empty(), Ordering::Relaxed);
        self.save_config();
    }

    /// Every frame: see what runs, keep the overlay rule, finish installs.
    pub fn modules_housekeeping(&mut self, ctx: &egui::Context) {
        let mut newest = None;
        while let Ok(scan) = self.mods.scans.try_recv() {
            newest = Some(scan);
        }
        let first_look = newest.is_some();
        if let Some(scan) = newest {
            self.mods.sup.set_scan(scan);
            // Pick up changes made outside the app, too.
            for id in ModuleId::ALL {
                if matches!(self.mods.job(id), Job::Idle | Job::Failed { .. }) {
                    self.mods.refresh_installed(id);
                }
            }
        }
        let rule = self.module_enabled(ModuleId::MiningOverlay);
        for note in self.mods.sup.tick(rule) {
            self.say(note, Tone::Info);
        }
        if first_look && let Some(ids) = self.mods.autostart.take() {
            for id in ids {
                if self.mods.sup.running(id) || self.mods.installed(id).is_none() {
                    continue;
                }
                if let Err(e) = self.mods.sup.start(id, &[]) {
                    self.say(format!("{id} was not started: {e:#}"), Tone::Info);
                }
            }
        }

        // Downloaded updates go in once the module has stopped; one that
        // runs from its folder is stopped for it and started again after.
        for id in ModuleId::ALL {
            let Job::Ready { release, package } = self.mods.job(id) else { continue };
            if self.mods.sup.running_from_folder(id) {
                if self.mods.sup.state(id) != State::Stopping {
                    self.mods.restart_after.insert(id);
                    self.mods.sup.stop(id);
                }
                ctx.request_repaint_after(Duration::from_millis(250));
            } else {
                self.mods.install_now(ctx, id, release, package);
            }
        }
        while let Ok((id, result)) = self.mods.finished.try_recv() {
            self.mods.refresh_installed(id);
            match result {
                Ok(installed) => {
                    self.say(format!("{id} {} is installed.", installed.label()), Tone::Good);
                    #[cfg(target_os = "linux")]
                    self.refresh_desktop();
                    if self.mods.restart_after.remove(&id)
                        && let Err(e) = self.mods.sup.start(id, &[])
                    {
                        self.say(format!("{id} was updated but did not start again: {e:#}"), Tone::Bad);
                    }
                }
                Err(e) => {
                    self.mods.restart_after.remove(&id);
                    self.say(format!("{id} was not installed: {e}"), Tone::Bad);
                }
            }
        }

        // Keep the open module's output fresh while it runs.
        if let Page::Module(id) = self.page {
            let stale =
                self.mods.output.get(&id).is_none_or(|(_, at)| at.elapsed() > Duration::from_millis(500));
            if stale {
                let text = self.mods.sup.modules.output_tail(id, 64 * 1024);
                self.mods.output.insert(id, (text, Instant::now()));
            }
            if self.mods.sup.running(id) {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
    }

    /// When the app closes: modules started from here stop with it.
    pub fn stop_modules(&mut self) {
        // An install under way finishes first: stopping halfway through the
        // swap would leave the module's folder half old, half new.
        let until = Instant::now() + Duration::from_secs(30);
        while Instant::now() < until
            && ModuleId::ALL.iter().any(|id| matches!(self.mods.job(*id), Job::Installing { .. }))
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.mods.sup.stop_all_here(Duration::from_secs(3));
    }

    /// The modules "Launch all" starts: those put in it and installed.
    pub fn modules_to_launch(&self) -> Vec<ModuleId> {
        let mut ids = self.config.modules_to_launch();
        ids.retain(|id| self.mods.installed(*id).is_some());
        ids
    }

    /// Start a module as part of "Launch all".
    pub fn launch_module(&mut self, id: ModuleId) -> Launched {
        if self.mods.busy(id) && !self.mods.sup.running(id) {
            return Launched::Failed("it is being updated; try again in a moment".to_string());
        }
        self.mods.output.remove(&id);
        self.mods.sup.launch(id)
    }

    /// Put a module in "Launch all" or take it out, and say so when that
    /// takes another one out.
    fn set_module_launch(&mut self, id: ModuleId, on: bool) {
        if let Some(other) = self.config.set_module_launch(id, on) {
            self.say(
                format!(
                    "Launch all: {id} on, {other} off. SC Watch has the same overlay, so only one of the two runs at a time."
                ),
                Tone::Info,
            );
        }
        self.save_config();
    }

    /// The modules on the "Launch with" page, each with a switch for
    /// "Launch all".
    pub fn launch_modules_card(&mut self, ui: &mut Ui) {
        let ids: Vec<ModuleId> = ModuleId::ALL.into_iter().filter(|id| self.module_enabled(*id)).collect();
        if ids.is_empty() {
            ui.label(
                weak("SC Watch, the Mining overlay and the MFD can start with Launch all too: turn them on under Settings, Modules.")
                    .small(),
            );
            ui.add_space(12.0);
            return;
        }
        let launched = self.modules_to_launch();
        let mut set = None;
        let mut start = None;
        let mut open = None;
        card(ui, |ui| {
            section_title(ui, "Modules");
            ui.label(weak("Switched on, a module starts with Launch all.").small());
            for id in &ids {
                let id = *id;
                let installed = self.mods.installed(id).is_some();
                let state = self.mods.sup.state(id);
                ui.horizontal(|ui| {
                    let mut on = launched.contains(&id);
                    ui.add_enabled_ui(installed, |ui| {
                        toggle(ui, &mut on, &format!("Start {id} with Launch all"))
                            .on_hover_text("Start it with Launch all")
                            .on_disabled_hover_text("Install it first")
                            .clicked()
                            .then(|| set = Some((id, on)));
                    });
                    icon_image(ui, self.icons.module(id), 28.0);
                    ui.label(RichText::new(id.name()).family(bold()).size(15.0));
                    match state {
                        State::Running { .. } => pill(ui, "●  Running", GREEN),
                        State::Stopping => pill(ui, "●  Stopping…", AMBER),
                        State::Stopped if !installed => {
                            ui.label(weak("not installed"));
                        }
                        State::Stopped => {}
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Open").on_hover_text("Go to its page").clicked() {
                            open = Some(id);
                        }
                        if installed && state == State::Stopped {
                            let can = self.mods.sup.can_start(id);
                            let ready = can.is_ok() && !self.mods.busy(id);
                            let button = ui.add_enabled(ready, egui::Button::new("▶ Start"));
                            let button = match &can {
                                Err(e) => button.on_disabled_hover_text(format!("{e:#}")),
                                Ok(()) => button,
                            };
                            if button.clicked() {
                                start = Some(id);
                            }
                        }
                    });
                });
            }
            if ids.contains(&ModuleId::ScWatch) && ids.contains(&ModuleId::MiningOverlay) {
                ui.label(
                    weak("SC Watch has the Mining overlay built in, so only one of the two can be in Launch all: turning one on turns the other off.")
                        .small(),
                );
            }
        });
        ui.add_space(10.0);
        if let Some((id, on)) = set {
            self.set_module_launch(id, on);
        }
        if let Some(id) = start {
            match self.launch_module(id) {
                Launched::Failed(e) => self.say(format!("{id} was not started: {e}"), Tone::Bad),
                _ => self.say(format!("Started {id}."), Tone::Good),
            }
        }
        if let Some(id) = open {
            self.page = Page::Module(id);
        }
    }

    pub fn import_module_data(&mut self, id: ModuleId, from: &std::path::Path) {
        match self.mods.sup.modules.import_data(id, from) {
            Ok(aside) => {
                let kept =
                    aside.map(|p| format!(" What was there is kept in {}.", p.display())).unwrap_or_default();
                self.say(format!("{id}'s data was copied from {}.{kept}", from.display()), Tone::Good);
            }
            Err(e) => self.say(format!("{e:#}"), Tone::Bad),
        }
    }

    /// The Modules card on the Settings page: which modules have a page.
    pub fn modules_card(&mut self, ui: &mut Ui) {
        let mut toggle = None;
        let mut open = None;
        card(ui, |ui| {
            section_title(ui, "Modules");
            ui.label(weak(
                "Your other SC-Watch tools, run from here. Each one turned on gets its own page in the sidebar, where it is installed, updated, started and stopped. Each lives in its own folder under modules beside this program.",
            ));
            ui.add_space(6.0);
            for id in ModuleId::ALL {
                let mut on = self.module_enabled(id);
                ui.horizontal(|ui| {
                    // No wider than its box, in line with the one below.
                    ui.spacing_mut().interact_size.x = 0.0;
                    if ui.checkbox(&mut on, "").changed() {
                        toggle = Some((id, on));
                    }
                    icon_image(ui, self.icons.module(id), 28.0);
                    let name = egui::Label::new(RichText::new(id.name()).family(bold()));
                    if ui.add(name.sense(egui::Sense::click())).clicked() {
                        toggle = Some((id, !on));
                    }
                    let installed = self.mods.installed(id);
                    let status = match (&installed, self.mods.sup.state(id)) {
                        (_, State::Running { .. }) => RichText::new("running").color(GREEN),
                        (Some(i), _) => weak(format!("{} installed", i.label())),
                        (None, _) => weak("not installed"),
                    };
                    ui.label(status);
                    if on {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Open").clicked() {
                                open = Some(id);
                            }
                        });
                    }
                });
                ui.label(weak(id.spec().summary).small());
                ui.add_space(6.0);
            }
            self.strings_settings_line(ui);
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(weak("Folder:"));
                let root = self.mods.sup.modules.root.clone();
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() - 120.0);
                    path_label(ui, &root);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Show").clicked() {
                        let _ = std::fs::create_dir_all(&root);
                        if let Err(e) = sc_core::launch::open_path(&root.to_string_lossy()) {
                            self.say(format!("{e:#}"), Tone::Bad);
                        }
                    }
                });
            });
        });
        if let Some((id, on)) = toggle {
            let ctx = ui.ctx().clone();
            self.set_module_enabled(&ctx, id, on);
        }
        if let Some(id) = open {
            self.page = Page::Module(id);
        }
    }

    /// A module's own page.
    pub fn module_page(&mut self, ui: &mut Ui, id: ModuleId) {
        let spec = id.spec();
        ui.horizontal_top(|ui| {
            icon_image(ui, self.icons.module(id), 48.0);
            ui.add_space(4.0);
            ui.vertical(|ui| page_header(ui, spec.name, spec.summary));
        });
        let installed = self.mods.installed(id);
        let latest = self.mods.latest(id);
        let job = self.mods.job(id);
        let state = self.mods.sup.state(id);
        if installed.is_none() && matches!(latest, Latest::Unknown) {
            let ctx = ui.ctx().clone();
            self.mods.check(&ctx, id);
        }
        let (watch_page, watch_overlay_on) = self.mods.watch_info();
        let mut todo: Option<Do> = None;
        let busy = self.mods.busy(id);

        card(ui, |ui| {
            match &job {
                Job::Downloading { release, done, total } => {
                    ui.label(
                        RichText::new(format!("Downloading {} {}…", spec.name, release.tag)).family(bold()),
                    );
                    let fraction = total.map(|t| *done as f32 / t.max(1) as f32);
                    let bar = egui::ProgressBar::new(fraction.unwrap_or(0.0)).desired_width(320.0);
                    ui.add(match fraction {
                        Some(f) => {
                            bar.text(format!("{:.0}% of {}", f * 100.0, megabytes(total.unwrap_or(0))))
                        }
                        None => bar.text(megabytes(*done)),
                    });
                    ui.add_space(8.0);
                }
                Job::Ready { release, .. } => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!(
                            "{} is downloaded. Waiting for {} to stop…",
                            release.tag, spec.name
                        ));
                    });
                    ui.add_space(8.0);
                }
                Job::Installing { release } => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("Installing {}…", release.tag));
                    });
                    ui.add_space(8.0);
                }
                Job::Failed { message, release } => {
                    ui.label(
                        RichText::new(format!(
                            "{} was not installed. What was there is unchanged.",
                            release.tag
                        ))
                        .color(RED)
                        .family(bold()),
                    );
                    ui.label(weak(message).small());
                    if ui.button("Try again").clicked() {
                        todo = Some(Do::Retry(release.clone()));
                    }
                    ui.add_space(8.0);
                }
                Job::Idle => {}
            }

            let Some(installed) = &installed else {
                section_title(ui, "Not installed");
                match &latest {
                    Latest::Unknown | Latest::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(weak("Looking for its newest release…"));
                        });
                    }
                    Latest::Known(Some(r)) => {
                        let size = r.package_size.map(|s| format!(" ({})", megabytes(s))).unwrap_or_default();
                        let dir = self.mods.sup.modules.dir(id);
                        ui.label(if spec.shares_data() {
                            let data = self.mods.sup.modules.data_dir(id);
                            format!("It goes in {}, and keeps its data in {}.", dir.display(), data.display())
                        } else {
                            format!("It goes in {}, with its own data folder.", dir.display())
                        });
                        ui.horizontal(|ui| {
                            let install = ui.add_enabled(
                                !busy,
                                egui::Button::new(
                                    RichText::new(format!("Install {}{size}", r.tag))
                                        .color(ON_ACCENT)
                                        .family(bold()),
                                )
                                .fill(ACCENT),
                            );
                            if install.clicked() {
                                todo = Some(Do::Install((**r).clone()));
                            }
                            if ui.button("What's in it").clicked() {
                                todo = Some(Do::Open(r.page_url.clone()));
                            }
                        });
                    }
                    Latest::Known(None) => {
                        ui.label(RichText::new(format!(
                            "{} has no published release for {} yet, so it cannot be installed from here.",
                            spec.name,
                            if cfg!(windows) { "Windows" } else { "Linux" }
                        )).color(AMBER));
                        ui.horizontal(|ui| {
                            if ui.button("Look again").clicked() {
                                todo = Some(Do::Check);
                            }
                            if ui.button("Its releases").clicked() {
                                todo = Some(Do::Open(format!("https://github.com/{}/releases", spec.repo)));
                            }
                        });
                    }
                    Latest::Failed(message) => {
                        ui.label(RichText::new(message).color(RED));
                        if ui.button("Try again").clicked() {
                            todo = Some(Do::Check);
                        }
                    }
                }
                return;
            };

            ui.horizontal(|ui| {
                match state {
                    State::Running { here: true, .. } => pill(ui, "●  Running", GREEN),
                    State::Running { here: false, .. } => {
                        pill(ui, "●  Running (started outside SC All-In-One)", GREEN)
                    }
                    State::Stopping => pill(ui, "●  Stopping…", AMBER),
                    State::Stopped => pill(ui, "●  Stopped", WEAK),
                }
                ui.label(weak(if installed.tag.is_empty() {
                    "Put here by hand: version unknown".to_string()
                } else {
                    format!("Version {} · installed {}", installed.label(), installed.installed)
                }));
            });
            ui.add_space(6.0);
            let can_start = self.mods.sup.can_start(id);
            ui.horizontal(|ui| {
                match state {
                    State::Stopped => {
                        let start = ui.add_enabled(can_start.is_ok() && !busy, egui::Button::new(
                            RichText::new("▶  Start").color(ON_ACCENT).family(bold()),
                        ).fill(ACCENT));
                        let start = match &can_start {
                            Err(e) => start.on_disabled_hover_text(format!("{e:#}")),
                            Ok(()) => start,
                        };
                        if start.clicked() {
                            todo = Some(Do::Start(&[]));
                        }
                    }
                    State::Running { .. } => {
                        if ui.button("■  Stop").clicked() {
                            todo = Some(Do::Stop);
                        }
                    }
                    State::Stopping => {
                        ui.add_enabled(false, egui::Button::new("■  Stop"));
                    }
                }
                if id == ModuleId::ScWatch {
                    let page = watch_page.clone();
                    let open = ui.add_enabled(matches!(state, State::Running { .. }), egui::Button::new("🌐  Open its page"));
                    if open.on_hover_text(&page).on_disabled_hover_text("Start it first").clicked() {
                        todo = Some(Do::Open(page));
                    }
                }
                if ui.button("Show folder").clicked() {
                    todo = Some(Do::Open(self.mods.sup.modules.dir(id).to_string_lossy().into_owned()));
                }
                if cfg!(target_os = "linux") && id == ModuleId::MiningOverlay {
                    let setup = ui.add_enabled(can_start.is_ok() && !busy, egui::Button::new("Allow keyboard keys…"));
                    if setup
                        .on_hover_text("Only for a keyboard pause key: adds you to the input group so it can read keys. The desktop asks for your password; log out and back in after. Joystick buttons need nothing.")
                        .clicked()
                    {
                        todo = Some(Do::Start(&["--setup-keys"]));
                    }
                }
            });
            if let Err(e) = &can_start
                && state == State::Stopped
                && id == ModuleId::MiningOverlay
            {
                ui.label(RichText::new(format!("{e:#}.")).color(AMBER));
            }
            if state == State::Stopped
                && let Some(ended) = self.mods.sup.ended(id)
            {
                ui.label(weak(ended));
            }
            self.overlay_notes(ui, id, watch_overlay_on);

            let mut autostart = self.config.modules_autostart.iter().any(|k| k == id.key());
            if ui.checkbox(&mut autostart, "Start it when SC All-In-One opens").changed() {
                todo = Some(Do::Autostart(autostart));
            }
            let mut with_all = self.config.modules_to_launch().contains(&id);
            if ui.checkbox(&mut with_all, "Start it with Launch all (on the Launch with page)").changed() {
                todo = Some(Do::WithLaunchAll(with_all));
            }

            ui.add_space(4.0);
            ui.separator();
            ui.horizontal(|ui| {
                match &latest {
                    Latest::Known(Some(r)) if installed.outdated_by(r) => {
                        ui.label(
                            RichText::new(format!("Version {} is available.", r.tag))
                                .color(ACCENT)
                                .family(bold()),
                        );
                        let label = if self.mods.sup.running_from_folder(id) {
                            "Update and restart it"
                        } else {
                            "Update"
                        };
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new(RichText::new(label).color(ON_ACCENT).family(bold()))
                                    .fill(ACCENT),
                            )
                            .clicked()
                        {
                            todo = Some(Do::Install((**r).clone()));
                        }
                        if ui.button("What's new").clicked() {
                            todo = Some(Do::Open(r.page_url.clone()));
                        }
                    }
                    Latest::Known(Some(_)) => {
                        ui.label(RichText::new("This is its newest version.").color(GREEN));
                    }
                    Latest::Known(None) => {
                        ui.label(weak("No published release to update to."));
                    }
                    Latest::Checking => {
                        ui.spinner();
                        ui.label(weak("Checking for updates…"));
                    }
                    Latest::Failed(message) => {
                        ui.label(RichText::new(message).color(RED));
                    }
                    Latest::Unknown => {
                        ui.label(weak("Not checked for updates yet."));
                    }
                }
                if !matches!(latest, Latest::Checking) {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Check now").clicked() {
                            todo = Some(Do::Check);
                        }
                    });
                }
            });
            ui.label(weak("Updates come from its own releases on GitHub. They replace its programs only: its data folder is kept.").small());
        });

        if installed.is_some() {
            ui.add_space(16.0);
            card(ui, |ui| {
                section_title(ui, "Output");
                if let State::Running { here: false, .. } = state {
                    ui.label(weak(
                        "It was started outside SC All-In-One, so what it says is in its own window.",
                    ));
                }
                let text = self.mods.output.get(&id).map(|(t, _)| t.as_str()).unwrap_or("");
                if text.trim().is_empty() {
                    ui.label(weak(
                        "Nothing yet. What it prints shows here when it is started from this page.",
                    ));
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt(("module-output", id.key()))
                        .max_height(300.0)
                        .stick_to_bottom(true)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(text).monospace().size(12.5)).wrap());
                        });
                }
            });

            ui.add_space(16.0);
            card(ui, |ui| {
                section_title(ui, "Its data");
                let data = self.mods.sup.modules.data_dir(id);
                path_label(ui, &data);
                ui.label(weak("Its settings and everything it keeps. Updating or removing it leaves this folder alone.").small());
                ui.horizontal(|ui| {
                    if ui.button("Show").clicked() {
                        let _ = std::fs::create_dir_all(&data);
                        todo = Some(Do::Open(data.to_string_lossy().into_owned()));
                    }
                    let stopped = state == State::Stopped && !busy;
                    if !spec.shares_data() {
                        let import = ui.add_enabled(stopped, egui::Button::new("Copy in from another copy…"));
                        if import
                            .on_hover_text(format!("Already used {} on its own? Pick its folder to bring its data here. What is here now is kept aside.", spec.name))
                            .on_disabled_hover_text("Stop it first")
                            .clicked()
                        {
                            todo = Some(Do::ImportData);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let remove = ui.add_enabled(stopped && !self.mods.sup.running_from_folder(id), egui::Button::new("Remove…"));
                        if remove.on_disabled_hover_text("Stop it first").clicked() {
                            todo = Some(Do::Remove);
                        }
                    });
                });
            });
        }

        let ctx = ui.ctx().clone();
        match todo {
            Some(Do::Check) => self.mods.check(&ctx, id),
            Some(Do::Install(r)) | Some(Do::Retry(r)) => {
                put(&self.mods.jobs[&id], Job::Idle);
                self.mods.begin_install(&ctx, id, r);
            }
            Some(Do::Start(args)) => match self.mods.sup.start(id, args) {
                Ok(()) => {
                    self.mods.output.remove(&id);
                }
                Err(e) => self.say(format!("{e:#}"), Tone::Bad),
            },
            Some(Do::Stop) => self.mods.sup.stop(id),
            Some(Do::Open(target)) => {
                if target.starts_with("http") {
                    ctx.open_url(egui::OpenUrl::new_tab(target));
                } else if let Err(e) = sc_core::launch::open_path(&target) {
                    self.say(format!("{e:#}"), Tone::Bad);
                }
            }
            Some(Do::Autostart(on)) => {
                self.config.modules_autostart.retain(|k| k != id.key());
                if on {
                    self.config.modules_autostart.push(id.key().to_string());
                }
                self.save_config();
            }
            Some(Do::WithLaunchAll(on)) => self.set_module_launch(id, on),
            Some(Do::ImportData) => self.pick(
                Purpose::ImportModuleData(id),
                &format!("Choose the folder of the {} you used before", spec.name),
                Kind::Folder,
            ),
            Some(Do::Remove) => self.mods.confirm_remove = Some(id),
            None => {}
        }
    }

    /// The overlay rule, said where it matters.
    fn overlay_notes(&self, ui: &mut Ui, id: ModuleId, watch_overlay_on: bool) {
        let both = self.module_enabled(ModuleId::MiningOverlay);
        let watch_installed = self.mods.installed(ModuleId::ScWatch).is_some();
        match id {
            ModuleId::MiningOverlay if watch_installed && !watch_overlay_on => {
                ui.label(weak("While SC Watch runs this overlay is closed, and SC Watch's own mining overlay is off: turn on \"Mining overlay\" in SC Watch's settings to keep one then.").small());
            }
            ModuleId::ScWatch if both && !watch_overlay_on => {
                ui.label(weak("While SC Watch runs, the Mining overlay module is closed. SC Watch's own mining overlay is off: turn on \"Mining overlay\" in its settings to keep one.").small());
            }
            ModuleId::ScWatch if both => {
                ui.label(weak("While SC Watch runs, the Mining overlay module is closed: SC Watch's own mining overlay is on.").small());
            }
            _ => {}
        }
    }

    /// Asks before a module is removed.
    pub fn modules_dialogs(&mut self, ctx: &egui::Context) {
        let Some(id) = self.mods.confirm_remove else { return };
        let mut close = false;
        let mut remove = false;
        egui::Modal::new(egui::Id::unique("remove-module")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading(format!("Remove {id}?"));
            let dir = self.mods.sup.modules.dir(id);
            ui.label(format!(
                "Its programs are deleted from {}. Its data folder stays, so installing it again carries on where it was.",
                dir.display()
            ));
            if id.spec().users_files_beside {
                ui.label("Files you put in its folder yourself, such as ship models, stay too.");
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("Remove").color(egui::Color32::WHITE)).fill(RED)).clicked() {
                    remove = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if remove {
            match self.mods.sup.modules.remove(id) {
                Ok(true) => self.say(format!("{id} was removed; its data is kept."), Tone::Good),
                Ok(false) => self.say(format!("{id} was removed."), Tone::Good),
                Err(e) => self.say(format!("{e:#}"), Tone::Bad),
            }
            self.mods.refresh_installed(id);
            self.mods.output.remove(&id);
            #[cfg(target_os = "linux")]
            self.refresh_desktop();
            close = true;
        }
        if close {
            self.mods.confirm_remove = None;
        }
    }
}
