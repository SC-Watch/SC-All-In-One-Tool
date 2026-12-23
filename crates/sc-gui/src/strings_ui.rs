//! StarStrings: its line in Settings' Modules card, its page, and
//! downloading and installing it on a background thread. Unlike the
//! modules it is no program: it is text that goes into the game's own
//! folder, so its page works on the game version picked at the top.

use crate::modules_ui::NavItem;
use crate::pages::{page_header, path_label};
use crate::theme::*;
use crate::{App, Page, Tone};
use eframe::egui::{self, Align, Layout, RichText, Ui};
use sc_core::data::DataDir;
use sc_core::install::Channel;
use sc_core::starstrings::{self, Health, NAME, Pack, PackRelease, Record};
use sc_core::user_cfg::LanguageChange;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAGE_URL: &str = "https://github.com/MrKraken/StarStrings";

/// What GitHub said about a pack's newest release.
#[derive(Clone, Debug, Default)]
enum Newest {
    #[default]
    Unknown,
    Checking,
    /// `None`: none is published just now.
    Known(Option<PackRelease>),
    Failed(String),
}

/// An install under way in one game version.
#[derive(Clone, Copy, Debug)]
enum Job {
    Downloading { done: u64, total: Option<u64> },
    Installing,
}

struct Done {
    channel: Channel,
    result: Result<starstrings::Installed, String>,
    auto: bool,
}

pub struct StringsState {
    newest: HashMap<Pack, Arc<Mutex<Newest>>>,
    /// Installs under way, by game version folder.
    jobs: Arc<Mutex<HashMap<PathBuf, Job>>>,
    done_tx: Sender<Done>,
    done: Receiver<Done>,
    /// Where it is installed, read again after every change.
    records: Vec<Record>,
    /// How each install is doing, by game version folder, and when that
    /// was looked at.
    health: HashMap<PathBuf, Health>,
    health_read: Option<Instant>,
    /// The last install that failed, by game version folder.
    failed: HashMap<PathBuf, String>,
    /// Game versions already updated, or tried, since the app opened.
    auto_tried: HashSet<PathBuf>,
    confirm_remove: Option<Channel>,
}

impl StringsState {
    pub fn new(
        ctx: &egui::Context,
        data: &DataDir,
        config: &sc_core::data::Config,
    ) -> (Self, Option<String>) {
        let (done_tx, done) = mpsc::channel();
        let (records, error) = match starstrings::records(data) {
            Ok(r) => (r, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        };
        let mut state = StringsState {
            newest: Pack::ALL.iter().map(|p| (*p, Arc::default())).collect(),
            jobs: Arc::default(),
            done_tx,
            done,
            records,
            health: HashMap::new(),
            health_read: None,
            failed: HashMap::new(),
            auto_tried: HashSet::new(),
            confirm_remove: None,
        };
        if config.starstrings && !config.skip_update_check {
            let packs: HashSet<Pack> = state.records.iter().map(|r| r.pack).collect();
            for pack in packs {
                state.check(ctx, pack);
            }
        }
        (state, error)
    }

    fn newest(&self, pack: Pack) -> Newest {
        self.newest[&pack].lock().map(|n| n.clone()).unwrap_or_default()
    }

    fn job(&self, channel: &Channel) -> Option<Job> {
        self.jobs.lock().ok()?.get(&channel.dir).copied()
    }

    fn record(&self, channel: &Channel) -> Option<&Record> {
        self.records.iter().find(|r| r.game_dir == channel.dir)
    }

    /// A newer pack than the one in this install, if one is known.
    fn update_for(&self, record: &Record) -> Option<PackRelease> {
        match self.newest(record.pack) {
            Newest::Known(Some(r)) if r.id != record.id => Some(r),
            _ => None,
        }
    }

    fn check(&mut self, ctx: &egui::Context, pack: Pack) {
        let newest = self.newest[&pack].clone();
        if let Ok(mut n) = newest.lock() {
            if matches!(*n, Newest::Checking) {
                return;
            }
            *n = Newest::Checking;
        }
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let answer = match starstrings::latest(pack) {
                Ok(r) => Newest::Known(r),
                Err(e) => Newest::Failed(format!("{e:#}")),
            };
            if let Ok(mut n) = newest.lock() {
                *n = answer;
            }
            ctx.request_repaint();
        });
    }

    /// Download `release` and put it into `channel`.
    fn begin(
        &mut self,
        ctx: &egui::Context,
        data: &DataDir,
        channel: &Channel,
        release: PackRelease,
        auto: bool,
    ) {
        let jobs = self.jobs.clone();
        if let Ok(mut j) = jobs.lock() {
            if j.contains_key(&channel.dir) {
                return;
            }
            j.insert(channel.dir.clone(), Job::Downloading { done: 0, total: release.size });
        }
        self.failed.remove(&channel.dir);
        let (data, channel, tx, ctx) = (data.clone(), channel.clone(), self.done_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let set = |job: Job| {
                if let Ok(mut j) = jobs.lock() {
                    j.insert(channel.dir.clone(), job);
                }
                ctx.request_repaint_after(Duration::from_millis(100));
            };
            let result = starstrings::download(&release, |done, total| {
                set(Job::Downloading { done, total: total.or(release.size) })
            })
            .and_then(|zip| {
                set(Job::Installing);
                starstrings::install(&data, &channel, &release, &zip)
            })
            .map_err(|e| format!("{e:#}"));
            if let Ok(mut j) = jobs.lock() {
                j.remove(&channel.dir);
            }
            let _ = tx.send(Done { channel, result, auto });
            ctx.request_repaint();
        });
    }

    fn reload(&mut self, data: &DataDir) {
        if let Ok(r) = starstrings::records(data) {
            self.records = r;
        }
        self.health_read = None;
    }
}

/// The game version's name for an install, from its folder.
fn channel_name(record: &Record) -> String {
    record.game_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

/// What installing does to `user.cfg`, said before it is done.
fn cfg_plan_text(plan: &LanguageChange) -> String {
    match plan {
        LanguageChange::Already => "Your user.cfg already chooses English, so it is left as it is.".into(),
        LanguageChange::Replaced { previous } => format!(
            "Your user.cfg chooses {previous}: that line is changed to English, the language StarStrings is in. Removing StarStrings puts {previous} back."
        ),
        LanguageChange::Added => "Your user.cfg chooses no language, so the line g_language = english is added to it. Everything else in it stays as it is.".into(),
        LanguageChange::Created => "There is no user.cfg yet, so StarStrings' own goes in: one line, g_language = english.".into(),
    }
}

/// What an install did to `user.cfg`, said after.
fn cfg_done_text(change: &LanguageChange) -> &'static str {
    match change {
        LanguageChange::Already => "",
        LanguageChange::Replaced { .. } => " user.cfg now chooses English.",
        LanguageChange::Added => " g_language = english was added to user.cfg.",
        LanguageChange::Created => " user.cfg was made with g_language = english.",
    }
}

/// What a click on the page asks for, done after drawing.
enum Do {
    Check(Pack),
    Install(PackRelease),
    Open(String),
    AutoUpdate(bool),
    Remove,
}

impl App {
    pub fn strings_nav_item(&self) -> Option<NavItem> {
        if !self.config.starstrings {
            return None;
        }
        let s = &self.strings;
        let busy = s.jobs.lock().is_ok_and(|j| !j.is_empty());
        let unwell = s.health.values().any(|h| *h != Health::Good);
        let badge = if busy {
            Some(("…".to_string(), AMBER))
        } else if unwell {
            Some(("!".to_string(), AMBER))
        } else if s.records.iter().any(|r| s.update_for(r).is_some()) {
            Some(("NEW".to_string(), ACCENT))
        } else {
            None
        };
        Some((Page::StarStrings, "🔤", NAME, badge))
    }

    /// Its line in Settings' Modules card.
    pub fn strings_settings_line(&mut self, ui: &mut Ui) {
        let mut on = self.config.starstrings;
        let mut open = false;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut on, RichText::new(NAME).family(bold())).changed() {
                self.config.starstrings = on;
                if on {
                    self.strings.reload(&self.data);
                } else {
                    if self.page == Page::StarStrings {
                        self.page = Page::Settings;
                    }
                    if !self.strings.records.is_empty() {
                        self.say(
                            "StarStrings stays in the game's folder, but is no longer kept up to date. To take it out, turn it back on and use Remove on its page.",
                            Tone::Info,
                        );
                    }
                }
                self.save_config();
            }
            let places: Vec<String> = self.strings.records.iter().map(channel_name).collect();
            ui.label(if places.is_empty() {
                weak("not installed")
            } else {
                weak(format!("in {}", places.join(", ")))
            });
            if self.config.starstrings {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Open").clicked() {
                        open = true;
                    }
                });
            }
        });
        ui.label(
            weak("MrKraken's community text for the game: contracts name the blueprints they can award, components show size and grade, and more. It goes into the game's own folder rather than under modules.")
                .small(),
        );
        ui.add_space(6.0);
        if open {
            self.page = Page::StarStrings;
        }
    }

    /// Every frame: finish installs, keep an eye on each install, and
    /// update when the app opens.
    pub fn strings_housekeeping(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.strings.done.try_recv() {
            self.strings.reload(&self.data);
            let name = &done.channel.name;
            match done.result {
                Ok(out) => {
                    let label = &out.record.label;
                    let text = if !out.changed {
                        format!("StarStrings in {name} is up to date ({label}).")
                    } else if done.auto {
                        format!("StarStrings in {name} was updated to the pack from {label}.")
                    } else {
                        format!(
                            "StarStrings ({label}) is in {name}.{} The game shows it the next time it starts.",
                            if out.cfg_changed { cfg_done_text(&out.record.cfg) } else { "" }
                        )
                    };
                    let kept = out
                        .backup
                        .map(|b| format!(" What it changed was backed up to {} first.", b.display()))
                        .unwrap_or_default();
                    self.say(format!("{text}{kept}"), Tone::Good);
                }
                Err(e) => {
                    self.say(format!("StarStrings was not put into {name}: {e}"), Tone::Bad);
                    self.strings.failed.insert(done.channel.dir, e);
                }
            }
        }
        if !self.config.starstrings {
            return;
        }
        let stale = self.strings.health_read.is_none_or(|t| t.elapsed() > Duration::from_secs(3));
        if stale {
            self.strings.health =
                self.strings.records.iter().map(|r| (r.game_dir.clone(), starstrings::health(r))).collect();
            self.strings.health_read = Some(Instant::now());
        }

        // Updates when the app opens: only into installs that are as they
        // were left, or whose files a game update took away. One changed by
        // hand, or switched to another language, is left for the page.
        if self.config.starstrings_skip_auto_update || self.config.skip_update_check || self.game_running() {
            return;
        }
        let mut due = Vec::new();
        for record in &self.strings.records {
            let dir = &record.game_dir;
            if self.strings.auto_tried.contains(dir) {
                continue;
            }
            let newest = match self.strings.newest(record.pack) {
                // Not asked yet, or the answer is not in: wait for it.
                Newest::Unknown | Newest::Checking => continue,
                Newest::Known(Some(r)) => Some(r),
                Newest::Known(None) | Newest::Failed(_) => None,
            };
            self.strings.auto_tried.insert(dir.clone());
            let Some(newest) = newest else { continue };
            let wanted = match self.strings.health.get(dir) {
                Some(Health::Good) => newest.id != record.id,
                Some(Health::Gone) => true,
                _ => false,
            };
            if wanted {
                due.push((dir.clone(), newest));
            }
        }
        for (dir, release) in due {
            let Some(channel) = self.all_channels().into_iter().find(|c| c.dir == dir) else { continue };
            let data = self.data.clone();
            self.strings.begin(ctx, &data, &channel, release, true);
        }
    }

    pub fn strings_page(&mut self, ui: &mut Ui) {
        page_header(
            ui,
            NAME,
            "MrKraken's community text for Star Citizen: contracts name the blueprints they can award and the reputation they give, components show their size and grade, mining names are shorter, and more.",
        );
        let mut todo = None;
        let channel = self.channel.clone();
        card(ui, |ui| {
            let Some(channel) = &channel else {
                section_title(ui, "Star Citizen was not found");
                ui.label(weak("Add its folder in Settings, then come back here."));
                return;
            };
            section_title(ui, &format!("In {}", channel.name));
            path_label(ui, &channel.dir);
            ui.add_space(6.0);
            let Some(pack) = Pack::for_channel(&channel.name) else {
                ui.label(RichText::new(format!(
                    "StarStrings has text for LIVE and the PTU only, and none follows {}'s builds. Pick LIVE or PTU at the top.",
                    channel.name
                )).color(AMBER));
                return;
            };
            if pack == Pack::Ptu {
                ui.label(RichText::new("MrKraken does not recommend it on the PTU: each new build adds text, which shows blank until the pack catches up.").color(AMBER).small());
                ui.add_space(4.0);
            }
            let newest = self.strings.newest(pack);
            if matches!(newest, Newest::Unknown) {
                todo = Some(Do::Check(pack));
            }
            let job = self.strings.job(channel);
            match job {
                Some(Job::Downloading { done, total }) => {
                    ui.label(RichText::new("Downloading StarStrings…").family(bold()));
                    let fraction = total.map(|t| done as f32 / t.max(1) as f32);
                    let bar = egui::ProgressBar::new(fraction.unwrap_or(0.0)).desired_width(320.0);
                    ui.add(bar.text(match total {
                        Some(t) => format!("{} of {}", megabytes(done), megabytes(t)),
                        None => megabytes(done),
                    }));
                    ui.add_space(8.0);
                }
                Some(Job::Installing) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Putting it into the game's folder…");
                    });
                    ui.add_space(8.0);
                }
                None => {}
            }
            if let Some(message) = self.strings.failed.get(&channel.dir) {
                ui.label(
                    RichText::new("It was not installed. What was there is unchanged.")
                        .color(RED)
                        .family(bold()),
                );
                ui.label(weak(message).small());
                ui.add_space(8.0);
            }
            let busy = job.is_some();

            let Some(record) = self.strings.record(channel).cloned() else {
                ui.label(RichText::new(format!("Not installed in {}.", channel.name)).family(bold()));
                let ini = sc_core::install::resolve(
                    &channel.dir,
                    &["Data", "Localization", starstrings::LANGUAGE, "global.ini"],
                );
                ui.label(weak(format!("Its text goes in {}.", ini.display())));
                ui.label(weak(cfg_plan_text(&starstrings::cfg_plan(channel))));
                ui.add_space(6.0);
                match &newest {
                    Newest::Unknown | Newest::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(weak("Looking for the newest pack…"));
                        });
                    }
                    Newest::Known(Some(r)) => {
                        ui.horizontal(|ui| {
                            let size = r.size.map(|s| format!(", {}", megabytes(s))).unwrap_or_default();
                            let install = ui.add_enabled(
                                !busy,
                                egui::Button::new(
                                    RichText::new(format!("Install the pack from {}{size}", r.label))
                                        .color(ON_ACCENT)
                                        .family(bold()),
                                )
                                .fill(ACCENT),
                            );
                            if install.clicked() {
                                todo = Some(Do::Install(r.clone()));
                            }
                            if ui.button("What's in it").clicked() {
                                todo = Some(Do::Open(PAGE_URL.into()));
                            }
                        });
                    }
                    Newest::Known(None) => {
                        ui.label(RichText::new("No pack is published just now. MrKraken replaces it after each game patch, so try again in a few minutes.").color(AMBER));
                        if ui.button("Look again").clicked() {
                            todo = Some(Do::Check(pack));
                        }
                    }
                    Newest::Failed(message) => {
                        ui.label(RichText::new(message).color(RED));
                        if ui.button("Try again").clicked() {
                            todo = Some(Do::Check(pack));
                        }
                    }
                }
                return;
            };

            let health = self.strings.health.get(&channel.dir).cloned().unwrap_or(Health::Good);
            ui.horizontal(|ui| {
                if health == Health::Good {
                    pill(ui, "●  Installed", GREEN);
                } else {
                    pill(ui, "●  Needs a look", AMBER);
                }
                ui.label(weak(format!("Pack from {} · installed {}", record.label, record.installed)));
            });
            let problem = match &health {
                Health::Good => None,
                Health::Gone => Some("Its text is gone from the game's folder, perhaps taken out by a game update. Install it again to have it back.".to_string()),
                Health::Replaced => Some("Its global.ini was replaced since, by another pack or by hand. Installing again puts StarStrings back; what is there now is backed up first.".to_string()),
                Health::LanguageOff(lang) => Some(format!(
                    "Your user.cfg now chooses {}, so the game does not show this text. Installing again chooses English.",
                    lang.as_deref().unwrap_or("no language")
                )),
            };
            if let Some(problem) = problem {
                ui.label(RichText::new(problem).color(AMBER));
                if let Newest::Known(Some(r)) = &newest
                    && ui
                        .add_enabled(
                            !busy,
                            egui::Button::new(RichText::new("Install again").color(ON_ACCENT).family(bold()))
                                .fill(ACCENT),
                        )
                        .clicked()
                {
                    todo = Some(Do::Install(r.clone()));
                }
            }
            ui.add_space(4.0);
            ui.separator();
            ui.horizontal(|ui| {
                match &newest {
                    Newest::Known(Some(r)) if r.id != record.id => {
                        ui.label(
                            RichText::new(format!("A newer pack is out, from {}.", r.label))
                                .color(ACCENT)
                                .family(bold()),
                        );
                        let update = ui.add_enabled(
                            !busy,
                            egui::Button::new(RichText::new("Update").color(ON_ACCENT).family(bold()))
                                .fill(ACCENT),
                        );
                        if update.clicked() {
                            todo = Some(Do::Install(r.clone()));
                        }
                        if ui.button("What changed").clicked() {
                            todo = Some(Do::Open(format!("{PAGE_URL}/commits")));
                        }
                    }
                    Newest::Known(Some(_)) => {
                        ui.label(RichText::new("This is the newest pack.").color(GREEN));
                    }
                    Newest::Known(None) => {
                        ui.label(weak(
                            "No pack is published just now; MrKraken replaces it after each game patch.",
                        ));
                    }
                    Newest::Checking => {
                        ui.spinner();
                        ui.label(weak("Checking for a newer pack…"));
                    }
                    Newest::Failed(message) => {
                        ui.label(RichText::new(message).color(RED));
                    }
                    Newest::Unknown => {
                        ui.label(weak("Not checked for a newer pack yet."));
                    }
                }
                if !matches!(newest, Newest::Checking) {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Check now").clicked() {
                            todo = Some(Do::Check(pack));
                        }
                    });
                }
            });
            let mut auto = !self.config.starstrings_skip_auto_update;
            if ui.checkbox(&mut auto, "Update it when SC All-In-One opens").changed() {
                todo = Some(Do::AutoUpdate(auto));
            }
            ui.label(weak("MrKraken puts out a new pack after each game patch: with an older one, new text can show blank. Your user.cfg is not touched again by an update.").small());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Show its folder").clicked()
                    && let Some(dir) = record.files.first().and_then(|f| f.path.parent())
                {
                    todo = Some(Do::Open(dir.to_string_lossy().into_owned()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!busy, egui::Button::new("Remove…")).clicked() {
                        todo = Some(Do::Remove);
                    }
                });
            });
        });

        let elsewhere: Vec<String> = self
            .strings
            .records
            .iter()
            .filter(|r| channel.as_ref().is_none_or(|c| c.dir != r.game_dir))
            .map(|r| format!("{} ({})", channel_name(r), r.label))
            .collect();
        if !elsewhere.is_empty() {
            ui.add_space(8.0);
            ui.label(weak(format!(
                "Also installed in {}. Pick it at the top to see it.",
                elsewhere.join(", ")
            )));
        }

        ui.add_space(16.0);
        card(ui, |ui| {
            section_title(ui, "About it");
            ui.label(weak("StarStrings is made by MrKraken, from the game's own text. It is a community project, not made or endorsed by Cloud Imperium: use it at your own discretion. The game reads it from its own folder, the way CIG allows community translations to work."));
            ui.add_space(4.0);
            if ui.button("Its page on GitHub").clicked() {
                todo = Some(Do::Open(PAGE_URL.into()));
            }
        });

        let ctx = ui.ctx().clone();
        match todo {
            Some(Do::Check(pack)) => self.strings.check(&ctx, pack),
            Some(Do::Install(release)) => {
                if let Some(channel) = &channel {
                    let data = self.data.clone();
                    self.strings.auto_tried.insert(channel.dir.clone());
                    self.strings.begin(&ctx, &data, channel, release, false);
                }
            }
            Some(Do::Open(target)) => {
                if target.starts_with("http") {
                    ctx.open_url(egui::OpenUrl::new_tab(target));
                } else if let Err(e) = sc_core::launch::open_path(&target) {
                    self.say(format!("{e:#}"), Tone::Bad);
                }
            }
            Some(Do::AutoUpdate(on)) => {
                self.config.starstrings_skip_auto_update = !on;
                self.save_config();
            }
            Some(Do::Remove) => self.strings.confirm_remove = channel,
            None => {}
        }
    }

    /// Asks before StarStrings is taken out of a game version.
    pub fn strings_dialogs(&mut self, ctx: &egui::Context) {
        let Some(channel) = self.strings.confirm_remove.clone() else { return };
        let Some(record) = self.strings.record(&channel).cloned() else {
            self.strings.confirm_remove = None;
            return;
        };
        let mut close = false;
        let mut remove = false;
        egui::Modal::new(egui::Id::unique("remove-starstrings")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(format!("Remove StarStrings from {}?", channel.name));
            ui.label("Its global.ini is deleted from the game's folder, so the game shows its own text again.");
            ui.label(match &record.cfg {
                LanguageChange::Already => "user.cfg stays as it is: it chose English before StarStrings.".to_string(),
                LanguageChange::Replaced { previous } => format!("user.cfg chooses {previous} again, as it did before."),
                LanguageChange::Added => "The g_language line it added to user.cfg is taken out.".to_string(),
                LanguageChange::Created => "The user.cfg it made is deleted, unless you have added to it since: then only its line is taken out.".to_string(),
            });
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
            match starstrings::remove(&self.data, &channel) {
                Ok(out) => {
                    let mut text = format!("StarStrings was removed from {}.", channel.name);
                    if let Some(lang) = out.language {
                        text.push_str(&format!(" user.cfg chooses {lang} again."));
                    }
                    if !out.kept.is_empty() {
                        text.push_str(" Its global.ini was replaced since, so it was left where it is.");
                    }
                    self.say(text, Tone::Good);
                }
                Err(e) => self.say(format!("{e:#}"), Tone::Bad),
            }
            self.strings.reload(&self.data);
            close = true;
        }
        if close {
            self.strings.confirm_remove = None;
        }
    }
}
