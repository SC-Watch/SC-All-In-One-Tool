//! The Settings card for the app menu and the desktop icon, on Linux. See
//! [`sc_core::desktop`] for what it writes.

use crate::pages::path_label;
use crate::theme::*;
use crate::{App, Tone};
use eframe::egui::{RichText, Ui};
use sc_core::desktop::{Desktop, Shown};
use sc_core::modules::Modules;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct DesktopState {
    place: Option<Desktop>,
    /// What is turned on and the other copy it starts, and when that was read.
    now: Option<(Shown, Option<PathBuf>, Instant)>,
}

impl DesktopState {
    pub fn new(modules: &Modules) -> Self {
        DesktopState { place: Desktop::locate(modules).ok(), now: None }
    }

    /// Read again at most every two seconds: files can go by hand.
    fn now(&mut self) -> (Shown, Option<PathBuf>) {
        let Some(place) = &self.place else { return Default::default() };
        if self.now.as_ref().is_none_or(|(_, _, at)| at.elapsed() > Duration::from_secs(2)) {
            self.now = Some((place.shown(), place.other_copy(), Instant::now()));
        }
        let (shown, other, _) = self.now.clone().expect("just read");
        (shown, other)
    }
}

impl App {
    /// Bring the entries up to date, if there are any: when the app opens,
    /// and when the MFD was installed or removed.
    pub fn refresh_desktop(&mut self) {
        let done = self.desktop.place.as_ref().map(Desktop::refresh);
        self.desktop.now = None;
        if let Some(Err(e)) = done {
            self.say(format!("The app menu entry was not brought up to date: {e:#}"), Tone::Info);
        }
    }

    pub fn desktop_card(&mut self, ui: &mut Ui) {
        let Some(place) = &self.desktop.place else { return };
        let has_desktop = place.has_desktop();
        let (shown, other) = self.desktop.now();
        let mut want = None;
        ui.add_space(16.0);
        card(ui, |ui| {
            section_title(ui, "App menu and desktop icon");
            let mut menu = shown.menu;
            ui.horizontal(|ui| {
                if toggle(ui, &mut menu, "Show in the app menu").clicked() {
                    want = Some(Shown { menu, ..shown });
                }
                ui.label("Show in the app menu");
            });
            let mut desktop = shown.desktop;
            ui.horizontal(|ui| {
                ui.add_enabled_ui(has_desktop || desktop, |ui| {
                    if toggle(ui, &mut desktop, "Icon on the desktop").clicked() {
                        want = Some(Shown { desktop, ..shown });
                    }
                    ui.label("Icon on the desktop");
                });
                if !has_desktop {
                    ui.label(weak("There is no desktop folder here."));
                }
            });
            ui.label(weak(
                "With either one on, SC All-In-One and the MFD also have their own icons in the taskbar, from the next time each opens.",
            ));
            if let Some(other) = &other {
                ui.add_space(4.0);
                ui.label(RichText::new("These start another copy of SC All-In-One:").color(AMBER));
                path_label(ui, other);
                if ui.button("Start this copy instead").clicked() {
                    want = Some(shown);
                }
            }
            ui.label(
                weak("A few small files go into ~/.local/share/applications and ~/.local/share/icons, and nothing else outside this folder. Turning both off removes them. If you move this folder, open SC All-In-One from its new place once and they follow.")
                    .small(),
            );
        });
        let Some(want) = want else { return };
        let done = self.desktop.place.as_ref().expect("checked").show(want);
        self.desktop.now = None;
        match done {
            Ok(()) if want.menu && !shown.menu => {
                self.say("SC All-In-One is in the app menu, under Games.", Tone::Good)
            }
            Ok(()) if want.desktop && !shown.desktop => {
                self.say("SC All-In-One has an icon on the desktop.", Tone::Good)
            }
            Ok(()) if want == shown => self.say("They start this copy now.", Tone::Good),
            Ok(()) => {}
            Err(e) => self.say(format!("{e:#}"), Tone::Bad),
        }
    }
}
