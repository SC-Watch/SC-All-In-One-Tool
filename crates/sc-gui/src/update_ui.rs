//! The update banner and the Updates section of Settings. Checking and
//! downloading run on background threads; the window only shows progress.

use crate::theme::*;
use crate::{App, Tone};
use eframe::egui::{self, Align, Layout, RichText, Ui, Vec2};
use sc_core::update::{self, Release};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        done: u64,
        total: Option<u64>,
    },
    /// Installed in `dir`; takes effect on restart.
    Installed {
        release: Release,
        dir: PathBuf,
    },
    Failed {
        message: String,
        release: Option<Release>,
    },
}

#[derive(Default)]
pub struct Updater {
    state: Arc<Mutex<UpdateState>>,
    /// The banner was closed for this run.
    hidden: bool,
}

impl Updater {
    pub fn state(&self) -> UpdateState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn set(state: &Arc<Mutex<UpdateState>>, new: UpdateState) {
        if let Ok(mut s) = state.lock() {
            *s = new;
        }
    }

    fn busy(&self) -> bool {
        matches!(self.state(), UpdateState::Checking | UpdateState::Downloading { .. })
    }

    pub fn check(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        self.hidden = false;
        let state = self.state.clone();
        let ctx = ctx.clone();
        Self::set(&state, UpdateState::Checking);
        std::thread::spawn(move || {
            let new = match update::check() {
                Ok(Some(r)) => UpdateState::Available(r),
                Ok(None) => UpdateState::UpToDate,
                Err(e) => UpdateState::Failed { message: format!("{e:#}"), release: None },
            };
            Self::set(&state, new);
            ctx.request_repaint();
        });
    }

    pub fn install(&mut self, ctx: &egui::Context, release: Release) {
        if self.busy() {
            return;
        }
        let state = self.state.clone();
        let ctx = ctx.clone();
        Self::set(&state, UpdateState::Downloading { release: release.clone(), done: 0, total: None });
        std::thread::spawn(move || {
            let progress = |done: u64, total: Option<u64>| {
                Self::set(&state, UpdateState::Downloading { release: release.clone(), done, total });
                ctx.request_repaint_after(Duration::from_millis(100));
            };
            let new = match update::install(&release, progress) {
                Ok(dir) => UpdateState::Installed { release: release.clone(), dir },
                Err(e) => UpdateState::Failed { message: format!("{e:#}"), release: Some(release.clone()) },
            };
            Self::set(&state, new);
            ctx.request_repaint();
        });
    }
}

/// Remove files a previous update left behind. The old program may still be
/// closing just after a restart, so try a few times.
pub fn clean_up_in_background() {
    let Ok(dir) = update::install_dir() else { return };
    std::thread::spawn(move || {
        for _ in 0..5 {
            update::clean_up(&dir);
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

enum Do {
    Install(Box<Release>),
    Dismiss(String),
    Hide,
    Restart(PathBuf),
    Open(String),
}

impl App {
    /// The banner at the top of every page, when there is something to say.
    pub fn update_banner(&mut self, ui: &mut Ui) {
        if self.updater.hidden {
            return;
        }
        let state = self.updater.state();
        let mut todo = None;
        let shown = match &state {
            UpdateState::Available(r) => {
                if self.config.update_dismissed.as_deref() == Some(r.version.to_string().as_str()) {
                    false
                } else {
                    banner_frame(ui, ACCENT, |ui| {
                        ui.label(RichText::new("⬆").color(ACCENT).size(18.0));
                        ui.label(RichText::new(format!("Version {} is available", r.version)).family(bold()));
                        ui.label(weak(format!("(you have {})", update::current_version())));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .small_button("✕")
                                .on_hover_text("Not now: ask again for the next version")
                                .clicked()
                            {
                                todo = Some(Do::Dismiss(r.version.to_string()));
                            }
                            if primary_button(ui, "Update now").clicked() {
                                todo = Some(Do::Install(Box::new(r.clone())));
                            }
                            if ui.button("What's new").clicked() {
                                todo = Some(Do::Open(r.page_url.clone()));
                            }
                        });
                    });
                    true
                }
            }
            UpdateState::Downloading { release, done, total } => {
                banner_frame(ui, ACCENT, |ui| {
                    ui.label(
                        RichText::new(format!("Downloading version {}…", release.version)).family(bold()),
                    );
                    let fraction = total.map(|t| *done as f32 / t.max(1) as f32);
                    let bar = egui::ProgressBar::new(fraction.unwrap_or(0.0)).desired_width(240.0);
                    ui.add(match fraction {
                        Some(f) => bar.text(format!("{:.0}%", f * 100.0)),
                        None => bar.text(format!("{:.1} MB", *done as f32 / 1_048_576.0)),
                    });
                });
                true
            }
            UpdateState::Installed { release, dir } => {
                banner_frame(ui, GREEN, |ui| {
                    ui.label(RichText::new("✔").color(GREEN).size(18.0));
                    ui.label(
                        RichText::new(format!(
                            "Version {} is installed. Restart to use it.",
                            release.version
                        ))
                        .family(bold()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("✕").on_hover_text("Restart later").clicked() {
                            todo = Some(Do::Hide);
                        }
                        if primary_button(ui, "Restart now").clicked() {
                            todo = Some(Do::Restart(dir.clone()));
                        }
                    });
                });
                true
            }
            UpdateState::Failed { message, release: Some(release) } => {
                banner_frame(ui, RED, |ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width(ui.available_width() - 260.0);
                        ui.label(
                            RichText::new("The update did not finish. Your current version is unchanged.")
                                .family(bold()),
                        );
                        ui.label(weak(message).small());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("✕").clicked() {
                            todo = Some(Do::Hide);
                        }
                        if ui.button("Try again").clicked() {
                            todo = Some(Do::Install(Box::new(release.clone())));
                        }
                        if ui.button("Download page").clicked() {
                            todo = Some(Do::Open(release.page_url.clone()));
                        }
                    });
                });
                true
            }
            _ => false,
        };
        if shown {
            ui.add_space(14.0);
        }
        match todo {
            Some(Do::Install(r)) => {
                let ctx = ui.ctx().clone();
                self.updater.install(&ctx, *r);
            }
            Some(Do::Dismiss(v)) => {
                self.config.update_dismissed = Some(v);
                self.save_config();
            }
            Some(Do::Hide) => self.updater.hidden = true,
            Some(Do::Open(url)) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            Some(Do::Restart(dir)) => self.restart_into(ui.ctx(), &dir),
            None => {}
        }
    }

    fn restart_into(&mut self, ctx: &egui::Context, dir: &std::path::Path) {
        // Let go of any keys held by key mapping before handing over.
        self.keys.runner = None;
        self.keys.watcher = None;
        self.save_config();
        match update::relaunch(dir) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.say(format!("{e:#}. Close the app and start it again."), Tone::Bad),
        }
    }

    /// The Updates card on the Settings page.
    pub fn updates_card(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            section_title(ui, "Updates");
            ui.label(format!("You have version {}.", update::current_version()));
            let status = match self.updater.state() {
                UpdateState::Idle => weak("Not checked yet."),
                UpdateState::Checking => weak("Checking…"),
                UpdateState::UpToDate => RichText::new("This is the newest version.").color(GREEN),
                UpdateState::Available(r) => {
                    RichText::new(format!("Version {} is available.", r.version)).color(ACCENT)
                }
                UpdateState::Downloading { release, .. } => {
                    weak(format!("Downloading version {}…", release.version))
                }
                UpdateState::Installed { release, .. } => {
                    RichText::new(format!("Version {} is installed; restart to use it.", release.version))
                        .color(GREEN)
                }
                UpdateState::Failed { message, .. } => RichText::new(message).color(RED),
            };
            ui.label(status);
            ui.horizontal(|ui| {
                if button(ui, "Check now").clicked() {
                    // A check asked for by hand shows the banner even for a
                    // version that was dismissed.
                    self.config.update_dismissed = None;
                    self.save_config();
                    let ctx = ui.ctx().clone();
                    self.updater.check(&ctx);
                }
                let mut on = !self.config.skip_update_check;
                if ui.checkbox(&mut on, "Check when the app starts").changed() {
                    self.config.skip_update_check = !on;
                    self.save_config();
                }
            });
            ui.label(
                weak(
                    "Updates come from this tool's releases on GitHub. Updating replaces only the program files: your settings, profiles, key mappings and backups in the data folder are kept.",
                )
                .small(),
            );
        });
    }
}

fn banner_frame(ui: &mut Ui, color: egui::Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.10))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.55)))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                add(ui);
            });
        });
}
