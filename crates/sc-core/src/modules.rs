//! Modules: the other SC-Watch projects, SC Watch, the Mining overlay and
//! SC Watch MFD, installed into this tool's own folder and run from it.
//!
//! Each lives in `modules/<key>/` beside the program, unpacked from its own
//! project's release package, so the tool stays one folder: a module's
//! `data` folder sits in its own folder (the MFD's is in the user's own data
//! folder: [`Data`]). Installing and updating use the same steps as this
//! program's own updater: the package is checked against GitHub's sha256 of
//! it, unpacked into a staging folder and swapped in, and `data` and the
//! user's `portable.txt` choice are never touched. A small
//! `sc-aio-module.toml` records which release is installed and its files.
//!
//! Started from here, a module runs without a terminal or console window of
//! its own; what it prints goes to `sc-aio-output.log` in its folder, which
//! the app shows. To stop, SC Watch gets Ctrl+C on Linux and, on Windows,
//! where there is no console to send it to, its stop file (`sc-aio-stop`,
//! named to it in `SCW_STOP_FILE`); the others are ended. Either way it is
//! ended outright if it has not stopped within a few seconds.
//!
//! SC Watch has its own mining overlay, so the separate Mining overlay is
//! redundant while SC Watch runs: [`Supervisor::tick`] closes it, and it
//! cannot be started until SC Watch has stopped, wherever SC Watch was
//! started from.

use crate::update::{self, Release, StageRules};
use anyhow::{Context, Result, bail};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, Signal, System, UpdateKind};

/// What is installed, in each module's folder.
pub const MANIFEST: &str = "sc-aio-module.toml";
/// What a module started from here printed, in its folder.
pub const OUTPUT_LOG: &str = "sc-aio-output.log";
/// Made in its folder to ask a module started from here to stop, for one
/// that watches for it ([`Spec::stop_file_env`]).
pub const STOP_FILE: &str = "sc-aio-stop";
const STAGING: &str = ".sc-aio-update";
/// Names another folder for the modules, for testing.
const DIR_OVERRIDE: &str = "SC_AIO_MODULES";
/// How long a module gets to stop by itself before it is ended outright.
const STOP_GRACE: Duration = Duration::from_secs(6);
/// Linux cuts process names to this many bytes.
const SHORT_NAME: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ModuleId {
    ScWatch,
    MiningOverlay,
    Mfd,
}

/// Where a module keeps its settings and everything else of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Data {
    /// In `data` beside its program.
    Beside,
    /// In `data` beside its program while `portable.txt` is there, else in
    /// this folder under the user's own data folder.
    BesideIfPortable(&'static str),
    /// Always in this folder under the user's own data folder, so every copy
    /// of it uses the same.
    Shared(&'static str),
}

/// What the tool knows about one module.
#[derive(Debug)]
pub struct Spec {
    pub id: ModuleId,
    /// Its folder under `modules/`, and its name in settings and on the
    /// command line.
    pub key: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    /// Its GitHub repository, `owner/name`.
    pub repo: &'static str,
    /// The program to start, without `.exe`.
    pub program: &'static str,
    /// Its programs that count as it running, without `.exe`.
    pub processes: &'static [&'static str],
    /// Set when it is started from here: it then never opens a terminal
    /// window for itself on Linux.
    pub terminal_env: &'static str,
    pub data: Data,
    /// Files only its data folder has, to recognise one when importing. None
    /// where every copy uses the same data: there is nothing to import.
    pub data_markers: &'static [&'static str],
    /// Whether the user may have put files of their own beside its program.
    /// Removing it then takes only what came with it.
    pub users_files_beside: bool,
    /// Whether it finishes its work on Ctrl+C (SC Watch closes its session
    /// cleanly). One that does not is simply ended.
    pub handles_ctrl_c: bool,
    /// Set to the path of [`STOP_FILE`] when it is started from here, for a
    /// module that stops cleanly, as on Ctrl+C, once that file appears. The
    /// way to ask it to stop on Windows, where a program without a console
    /// cannot be sent Ctrl+C.
    pub stop_file_env: Option<&'static str>,
    /// The option that names a Star Citizen folder to it, for a module that
    /// reads the game's profile. It is given [`Supervisor::game_folders`].
    pub game_folder_arg: Option<&'static str>,
}

impl Spec {
    /// Whether every copy of it uses the same data, so there is none of
    /// another copy to bring over.
    pub fn shares_data(&self) -> bool {
        matches!(self.data, Data::Shared(_))
    }
}

const SC_WATCH: Spec = Spec {
    id: ModuleId::ScWatch,
    key: "sc-watch",
    name: "SC Watch",
    summary: "Reads player handles off the flight HUD after a ping, checks them against a local \
              reputation database and RSI org data, announces them by audio and shows them in a \
              page in your browser. Has its own mining overlay (off until turned on in its settings).",
    repo: "SC-Watch/sc-watch-tool",
    program: "sc-watch",
    processes: &["sc-watch", "sc-watch-watcher"],
    terminal_env: "SCW_IN_TERMINAL",
    data: Data::BesideIfPortable("sc-watch"),
    data_markers: &["sc-watch.db", "settings.json"],
    users_files_beside: false,
    handles_ctrl_c: true,
    // From sc-watch 0.4.1; an older one is ended after STOP_GRACE.
    stop_file_env: Some("SCW_STOP_FILE"),
    game_folder_arg: None,
};

const MINING_OVERLAY: Spec = Spec {
    id: ModuleId::MiningOverlay,
    key: "mining-overlay",
    name: "Mining overlay",
    summary: "IRIS's mining overlay on its own: scan a rock and a label under the scanner's signal \
              says what it is, in a click-through window over the game. Not needed while SC Watch \
              runs, which has the same overlay.",
    repo: "SC-Watch/sc-watch-mining-overlay",
    program: "sc-mining-overlay",
    processes: &["sc-mining-overlay"],
    terminal_env: "SCMO_IN_TERMINAL",
    data: Data::Beside,
    data_markers: &["settings.txt"],
    users_files_beside: false,
    handles_ctrl_c: false,
    stop_file_env: None,
    game_folder_arg: None,
};

// Built on CIG's Star Citizen SDK, under CIG's own licence: it is a program
// of its own for that reason, and nothing of the SDK is in this one.
const MFD: Spec = Spec {
    id: ModuleId::Mfd,
    key: "mfd",
    name: "SC Watch MFD",
    summary: "A multi-function display for a second screen or a touchscreen, from Star Citizen's own \
              telemetry: your ship with buttons for its controls, navigation, your character, mining, \
              blueprints and where things are sold. Each press sends the game that one action, and \
              nothing else in it acts in the game. Turn on Game Telemetry in the game's options, and Game \
              Telemetry Actions for the buttons. It reads the passphrase from your game profile, and your \
              gear, injuries and blueprints from the game's log. Only its SHOPS page goes online, to \
              finder.cstone.space. An early prototype, unofficial and not endorsed by Cloud Imperium \
              Games.",
    repo: "SC-Watch/sc-watch-mfd",
    program: "sc-watch-mfd",
    processes: &["sc-watch-mfd"],
    terminal_env: "SCMFD_IN_TERMINAL",
    // Your lasers, targets, hold, refinery jobs and hunts, and what the shop
    // finder answered.
    data: Data::Shared("sc-watch-mfd"),
    data_markers: &[],
    // Ship models, in a `ships` folder or loose.
    users_files_beside: true,
    // It saves each change as it is made, so being ended is all the stopping
    // it needs.
    handles_ctrl_c: false,
    stop_file_env: None,
    game_folder_arg: Some("--game"),
};

impl ModuleId {
    pub const ALL: [ModuleId; 3] = [ModuleId::ScWatch, ModuleId::MiningOverlay, ModuleId::Mfd];

    pub fn spec(self) -> &'static Spec {
        match self {
            ModuleId::ScWatch => &SC_WATCH,
            ModuleId::MiningOverlay => &MINING_OVERLAY,
            ModuleId::Mfd => &MFD,
        }
    }
    pub fn key(self) -> &'static str {
        self.spec().key
    }
    pub fn name(self) -> &'static str {
        self.spec().name
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key().eq_ignore_ascii_case(key.trim()))
    }
}

impl std::fmt::Display for ModuleId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

fn exe_name(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.exe") } else { stem.to_string() }
}

/// What is installed in a module's folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Installed {
    /// The release's tag, e.g. `v0.4.0`; empty when the module was put there
    /// by hand.
    pub tag: String,
    /// The package it came from.
    pub package: String,
    /// When, as local time.
    pub installed: String,
    /// Its files, relative to its folder with `/`, so an update can remove
    /// the ones a new version no longer has.
    pub files: Vec<String>,
}

impl Installed {
    pub fn version(&self) -> Option<Version> {
        Version::parse(self.tag.trim_start_matches('v')).ok()
    }
    /// The version as shown to people.
    pub fn label(&self) -> String {
        if self.tag.is_empty() { "unknown version".to_string() } else { self.tag.clone() }
    }
    /// Whether `latest` is newer than this (always, when this one's version
    /// is unknown).
    pub fn outdated_by(&self, latest: &Release) -> bool {
        self.version().is_none_or(|v| latest.version > v)
    }
}

/// Ask GitHub for a module's latest release. `None` when its project has
/// published none yet, or none with a package for this system.
pub fn latest(id: ModuleId) -> Result<Option<Release>> {
    let repo = id.spec().repo;
    let url = match std::env::var(update::MODULE_URL_OVERRIDE) {
        Ok(u) => u.replace("{repo}", repo),
        Err(_) => format!("https://api.github.com/repos/{repo}/releases/latest"),
    };
    update::latest_release(&url, repo).with_context(|| format!("could not check {}'s releases", id.name()))
}

/// The folder the modules live in, and what is in it.
#[derive(Clone, Debug)]
pub struct Modules {
    pub root: PathBuf,
}

impl Modules {
    /// `modules` beside the program (beside the `.AppImage` for an AppImage).
    pub fn locate() -> Result<Self> {
        if let Some(dir) = std::env::var_os(DIR_OVERRIDE) {
            return Ok(Self::at(dir));
        }
        let dir = crate::data::program_dir().context("the program's folder could not be found")?;
        Ok(Self::at(dir.join("modules")))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Modules { root: root.into() }
    }

    pub fn dir(&self, id: ModuleId) -> PathBuf {
        self.root.join(id.key())
    }
    pub fn program(&self, id: ModuleId) -> PathBuf {
        self.dir(id).join(exe_name(id.spec().program))
    }
    pub fn output_log(&self, id: ModuleId) -> PathBuf {
        self.dir(id).join(OUTPUT_LOG)
    }
    /// Its [`STOP_FILE`], as a full path: the module runs in its own folder.
    pub fn stop_file(&self, id: ModuleId) -> PathBuf {
        let file = self.dir(id).join(STOP_FILE);
        std::path::absolute(&file).unwrap_or(file)
    }
    fn manifest(&self, id: ModuleId) -> PathBuf {
        self.dir(id).join(MANIFEST)
    }

    /// What is installed; `None` when the module's program is not there.
    pub fn installed(&self, id: ModuleId) -> Option<Installed> {
        if !self.program(id).is_file() {
            return None;
        }
        let text = std::fs::read_to_string(self.manifest(id)).unwrap_or_default();
        Some(toml::from_str(&text).unwrap_or_default())
    }

    /// Where the module keeps its data, as the module itself works it out.
    pub fn data_dir(&self, id: ModuleId) -> PathBuf {
        let dir = self.dir(id);
        match id.spec().data {
            Data::BesideIfPortable(name) if !dir.join(crate::data::PORTABLE_MARKER).exists() => {
                dirs::data_local_dir().unwrap_or(dir).join(name)
            }
            Data::Shared(name) => dirs::data_dir().unwrap_or(dir).join(name),
            _ => dir.join("data"),
        }
    }

    /// SC Watch's own settings, as far as they can be read.
    fn sc_watch_settings(&self) -> serde_json::Map<String, serde_json::Value> {
        let path = self.data_dir(ModuleId::ScWatch).join("settings.json");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    /// The address of SC Watch's page.
    pub fn sc_watch_page(&self) -> String {
        let port = self
            .sc_watch_settings()
            .get("port")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()))
            .filter(|p| (1..=65535).contains(p))
            .unwrap_or(8731);
        format!("http://127.0.0.1:{port}/")
    }

    /// Whether SC Watch's own mining overlay is turned on in its settings.
    pub fn sc_watch_mining_overlay_on(&self) -> bool {
        match self.sc_watch_settings().get("mining") {
            Some(serde_json::Value::String(s)) => s.trim().eq_ignore_ascii_case("on"),
            Some(serde_json::Value::Bool(b)) => *b,
            _ => false,
        }
    }

    /// The end of what the module printed when last started from here, for
    /// showing: at most about `max` bytes, without terminal colour codes.
    pub fn output_tail(&self, id: ModuleId, max: u64) -> String {
        let Ok(mut f) = std::fs::File::open(self.output_log(id)) else {
            return String::new();
        };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let from = len.saturating_sub(max);
        if f.seek(SeekFrom::Start(from)).is_err() {
            return String::new();
        }
        let mut bytes = Vec::new();
        let _ = f.read_to_end(&mut bytes);
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        if from > 0 {
            // Start at a whole line.
            if let Some(i) = text.find('\n') {
                text.drain(..=i);
            }
        }
        strip_ansi(&text.replace("\r\n", "\n"))
    }

    /// Download `release`, check it and install it. The module must not be
    /// running from its folder.
    pub fn install(
        &self,
        id: ModuleId,
        release: &Release,
        progress: impl FnMut(u64, Option<u64>),
    ) -> Result<Installed> {
        self.ensure_stopped(id)?;
        let bytes = update::download(release, progress)?;
        self.install_package(id, &bytes, &release.package_name, &release.tag)
    }

    /// Install a downloaded, checked package: the first install, or an
    /// update over what is there. Files the new version no longer has are
    /// removed; `data` and, on an update, `portable.txt` are kept.
    pub fn install_package(
        &self,
        id: ModuleId,
        package: &[u8],
        package_name: &str,
        tag: &str,
    ) -> Result<Installed> {
        self.ensure_stopped(id)?;
        let dir = self.dir(id);
        std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        let previous = self.installed(id);
        let program = exe_name(id.spec().program);
        let rules = StageRules { program: &program, keep_portable_choice: previous.is_some() };
        let staging = dir.join(STAGING);
        let files = update::stage_with(package, package_name, &staging, rules).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&staging);
        })?;
        update::apply(&dir, &staging, &files)?;
        // Its programs, not the user's: their choice of where data lives
        // (portable.txt) and the data are never recorded, so never removed.
        let files: Vec<String> = files.iter().map(|f| slash_path(f)).filter(|f| !users_own(f)).collect();
        if let Some(previous) = &previous {
            for gone in previous.files.iter().filter(|f| !files.contains(f) && !users_own(f)) {
                if let Some(rel) = safe_relative(gone) {
                    let _ = std::fs::remove_file(dir.join(rel));
                }
            }
        }
        // It is not running, so what the swap moved aside can go now.
        update::clean_up(&dir);
        let installed = Installed {
            tag: tag.to_string(),
            package: package_name.to_string(),
            installed: crate::now_string(),
            files,
        };
        crate::fsutil::write_atomic(&self.manifest(id), toml::to_string_pretty(&installed)?.as_bytes())
            .context("it was installed, but which version could not be recorded")?;
        Ok(installed)
    }

    /// Remove a module's programs. Its `data` folder (and any data kept
    /// aside by an import) stays, so installing it again carries on where it
    /// was, and so do files of the user's own beside it
    /// ([`Spec::users_files_beside`]). Returns whether any data was kept.
    pub fn remove(&self, id: ModuleId) -> Result<bool> {
        self.ensure_stopped(id)?;
        let dir = self.dir(id);
        if id.spec().users_files_beside {
            self.remove_its_files(id)?;
            return Ok(self.data_dir(id).exists());
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(false);
        };
        let mut kept = false;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if name == "data" || name.starts_with("data-before-import") {
                kept = true;
                continue;
            }
            let path = e.path();
            let gone =
                if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            gone.with_context(|| format!("could not remove {}", path.display()))?;
        }
        if !kept {
            let _ = std::fs::remove_dir(&dir);
        }
        Ok(kept)
    }

    /// Remove what came with a module or was put in its folder from here,
    /// then the folders left empty.
    fn remove_its_files(&self, id: ModuleId) -> Result<()> {
        let dir = self.dir(id);
        let program = exe_name(id.spec().program);
        let recorded = self.installed(id).unwrap_or_default().files;
        let own = [&program, MANIFEST, OUTPUT_LOG, STOP_FILE].map(str::to_string);
        for file in recorded.iter().chain(&own).filter_map(|f| safe_relative(f)) {
            let path = dir.join(&file);
            if std::fs::symlink_metadata(&path).is_ok() {
                std::fs::remove_file(&path)
                    .with_context(|| format!("could not remove {}", path.display()))?;
            }
            for folder in file.ancestors().skip(1) {
                let _ = std::fs::remove_dir(dir.join(folder));
            }
        }
        Ok(())
    }

    /// Copy the data of another copy of the module (its folder, or its data
    /// folder itself) into this one's data folder. Data already there is kept
    /// aside beside it as `data-before-import-<time>`, which is returned.
    pub fn import_data(&self, id: ModuleId, from: &Path) -> Result<Option<PathBuf>> {
        let spec = id.spec();
        if spec.shares_data() {
            bail!("every copy of {} uses the same data, so there is none to copy in", spec.name);
        }
        if Scan::now().running(id) {
            bail!(
                "{} is running; stop it first, wherever it runs from, so its data is not changing",
                spec.name
            );
        }
        let source = if from.join("data").is_dir() { from.join("data") } else { from.to_path_buf() };
        if !spec.data_markers.iter().any(|m| source.join(m).exists()) {
            bail!(
                "{} does not look like {}'s data: it has none of {}",
                source.display(),
                spec.name,
                spec.data_markers.join(", ")
            );
        }
        let target = self.data_dir(id);
        if let (Ok(a), Ok(b)) = (source.canonicalize(), target.canonicalize())
            && a == b
        {
            bail!("that is already the data this copy uses");
        }
        let mut aside = None;
        if target.read_dir().is_ok_and(|mut d| d.next().is_some()) {
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            // Beside it, on the same drive: `data-before-import-<time>`.
            let base = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let to = (1..)
                .map(|n| match n {
                    1 => target.with_file_name(format!("{base}-before-import-{stamp}")),
                    n => target.with_file_name(format!("{base}-before-import-{stamp}-{n}")),
                })
                .find(|p| !p.exists())
                .expect("a free name");
            std::fs::rename(&target, &to)
                .with_context(|| format!("could not move {} aside", target.display()))?;
            aside = Some(to);
        }
        if let Err(e) = copy_dir(&source, &target) {
            let _ = std::fs::remove_dir_all(&target);
            if let Some(to) = &aside {
                let _ = std::fs::rename(to, &target);
            }
            return Err(e.context("the data was not imported; what was there is unchanged"));
        }
        Ok(aside)
    }

    fn ensure_stopped(&self, id: ModuleId) -> Result<()> {
        let dir = self.dir(id);
        if Scan::now().of(id).any(|p| p.runs_from(&dir)) {
            bail!("{} is running; stop it first", id.name());
        }
        Ok(())
    }
}

/// A file in a module's folder that belongs to the user, not the module:
/// its data and `portable.txt`.
fn users_own(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower == crate::data::PORTABLE_MARKER || lower == "data" || lower.starts_with("data/")
}

fn slash_path(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// A recorded relative path, if it stays inside the folder.
fn safe_relative(rel: &str) -> Option<PathBuf> {
    let p = PathBuf::from(rel);
    let ok = !rel.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
    ok.then_some(p)
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("could not create {}", to.display()))?;
    for e in std::fs::read_dir(from).with_context(|| format!("could not read {}", from.display()))? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).with_context(|| format!("could not copy {}", src.display()))?;
        }
    }
    Ok(())
}

/// Text without terminal colour and cursor codes.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            // Parameters, then one final letter.
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        } else {
            chars.next();
        }
    }
    out
}

/// A running program that may belong to a module.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: u32,
    /// Its file name, lower case, without `.exe`.
    pub program: String,
    pub exe: Option<PathBuf>,
}

impl Proc {
    /// Whether it runs from (somewhere inside) `dir`.
    pub fn runs_from(&self, dir: &Path) -> bool {
        let Some(exe) = &self.exe else { return false };
        let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        // Windows lists a program by the path it was started with, which may
        // have short names in it (`C:\Users\SOMEBO~1\...`).
        inside(exe, &dir, cfg!(windows))
            || exe.canonicalize().is_ok_and(|exe| inside(&exe, &dir, cfg!(windows)))
    }

    fn is(&self, program: &str) -> bool {
        self.program == program
            || (self.exe.is_none() && self.program.len() == SHORT_NAME && program.starts_with(&self.program))
    }

    /// Whether it is any module's program.
    fn is_a_module(&self) -> bool {
        ModuleId::ALL.iter().any(|m| m.spec().processes.iter().any(|n| self.is(n)))
    }
}

/// Whether `path` is inside `dir`. Windows writes a folder made absolute as
/// `\\?\C:\...` and the process list as `C:\...`, in any letter case.
fn inside(path: &Path, dir: &Path, windows: bool) -> bool {
    let plain = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        let s = s.strip_prefix("//?/").map(str::to_string).unwrap_or(s);
        if windows { s.to_lowercase() } else { s }
    };
    let (path, dir) = (plain(path), plain(dir));
    let dir = dir.trim_end_matches('/');
    path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

/// A program's name as it is compared: lower case, without `.exe`, and
/// without what Linux adds to a program file replaced while it runs.
fn program_name(name: &str) -> String {
    let n = name.trim_end_matches(" (deleted)").to_ascii_lowercase();
    let n = n.strip_suffix(".sc-aio-old").unwrap_or(&n);
    n.strip_suffix(".exe").unwrap_or(n).to_string()
}

/// The modules' programs running at one moment.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    procs: Vec<Proc>,
}

impl Scan {
    /// Look now. Takes a few milliseconds, so the app does it off its own
    /// thread. The programs are picked by name first, and only those are
    /// looked at closer: no other process is opened (see [`crate::procs`]).
    pub fn now() -> Scan {
        let ours: Vec<Pid> = crate::procs::named()
            .into_iter()
            .filter(|p| !p.thread)
            .map(|p| Proc { pid: p.pid, program: program_name(&p.name), exe: None })
            .filter(Proc::is_a_module)
            .map(|p| Pid::from_u32(p.pid))
            .collect();
        if ours.is_empty() {
            return Scan::default();
        }
        let Ok(mut sys) = System::new() else {
            return Scan::default();
        };
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&ours),
            true,
            // Programs, not each of their threads: a stop is asked once.
            ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet).without_tasks(),
        );
        let procs = sys
            .processes()
            .iter()
            .filter(|(_, p)| p.thread_kind().is_none())
            .filter(|(_, p)| !matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead))
            .map(|(pid, p)| {
                let exe = p.exe().filter(|e| !e.as_os_str().is_empty()).map(Path::to_path_buf);
                let file = exe.as_ref().and_then(|e| e.file_name()).map(|n| n.to_string_lossy().into_owned());
                let program = program_name(&file.unwrap_or_else(|| p.name().to_string_lossy().into_owned()));
                Proc { pid: pid.as_u32(), program, exe }
            })
            .filter(Proc::is_a_module)
            .collect();
        Scan { procs }
    }

    pub fn from_procs(procs: Vec<Proc>) -> Scan {
        Scan { procs }
    }

    /// The module's programs, wherever they run from.
    pub fn of(&self, id: ModuleId) -> impl Iterator<Item = &Proc> {
        self.procs.iter().filter(move |p| id.spec().processes.iter().any(|n| p.is(n)))
    }

    pub fn running(&self, id: ModuleId) -> bool {
        self.of(id).next().is_some()
    }
}

/// Is a module running, and who started it?
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Stopped,
    /// `here`: started by this app, so its output is in its log.
    Running {
        pid: u32,
        here: bool,
    },
    /// Asked to stop, and not gone yet.
    Stopping,
}

/// What came of starting a module with "Launch all".
#[derive(Clone, Debug, PartialEq)]
pub enum Launched {
    Started,
    AlreadyRunning,
    /// The Mining overlay, while SC Watch runs.
    LeftOut,
    Failed(String),
}

/// Starts and stops the modules and keeps the rule that the Mining overlay
/// does not run alongside SC Watch.
pub struct Supervisor {
    pub modules: Modules,
    scan: Scan,
    children: HashMap<ModuleId, Child>,
    /// Programs asked to stop: when, and whether they were then ended outright.
    stopping: HashMap<u32, (Instant, bool)>,
    /// How each module started from here last ended.
    ended: HashMap<ModuleId, String>,
    /// The `StarCitizen` folders this app knows, for the modules that want
    /// them ([`Spec::game_folder_arg`]).
    pub game_folders: Vec<PathBuf>,
}

impl Supervisor {
    pub fn new(modules: Modules) -> Self {
        Supervisor {
            modules,
            scan: Scan::default(),
            children: HashMap::new(),
            stopping: HashMap::new(),
            ended: HashMap::new(),
            game_folders: Vec::new(),
        }
    }

    /// Take a fresh look at what runs (from [`Scan::now`]).
    pub fn set_scan(&mut self, scan: Scan) {
        self.scan = scan;
        self.reap();
    }

    fn reap(&mut self) {
        let mut gone = Vec::new();
        for (id, child) in self.children.iter_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                gone.push((*id, child.id(), status));
            }
        }
        for (id, pid, status) in gone {
            self.children.remove(&id);
            self.scan.procs.retain(|p| p.pid != pid);
            self.ended.insert(id, describe_exit(status));
            // Not picked up by one that does not watch for it.
            let _ = std::fs::remove_file(self.modules.stop_file(id));
        }
    }

    /// The module's programs: the one started here, and any the last scan saw.
    fn pids_of(&self, id: ModuleId) -> Vec<u32> {
        let mut pids: Vec<u32> = self.children.get(&id).map(Child::id).into_iter().collect();
        for p in self.scan.of(id) {
            if !pids.contains(&p.pid) {
                pids.push(p.pid);
            }
        }
        pids
    }

    pub fn state(&self, id: ModuleId) -> State {
        let pids = self.pids_of(id);
        if pids.is_empty() {
            return State::Stopped;
        }
        if pids.iter().any(|p| self.stopping.contains_key(p)) {
            return State::Stopping;
        }
        match self.children.get(&id) {
            Some(child) => State::Running { pid: child.id(), here: true },
            None => State::Running { pid: pids[0], here: false },
        }
    }

    /// Running or still stopping.
    pub fn running(&self, id: ModuleId) -> bool {
        self.state(id) != State::Stopped
    }

    /// Running from its folder under `modules`, so its files cannot be
    /// replaced now. A copy run from elsewhere does not count.
    pub fn running_from_folder(&self, id: ModuleId) -> bool {
        let dir = self.modules.dir(id);
        self.children.contains_key(&id) || self.scan.of(id).any(|p| p.runs_from(&dir))
    }

    /// How the module last ended, when it was started here and has stopped.
    pub fn ended(&self, id: ModuleId) -> Option<&str> {
        self.ended.get(&id).map(String::as_str)
    }

    /// Why the module cannot be started now, if it cannot.
    pub fn can_start(&self, id: ModuleId) -> Result<()> {
        if !self.modules.program(id).is_file() {
            bail!("{} is not installed", id.name());
        }
        match self.state(id) {
            State::Stopped => {}
            State::Running { .. } => bail!("{} is already running", id.name()),
            State::Stopping => bail!("{} is still stopping", id.name()),
        }
        if id == ModuleId::MiningOverlay && self.running(ModuleId::ScWatch) {
            bail!(
                "SC Watch is running, and it has the same mining overlay; this one can start once SC Watch stops"
            );
        }
        Ok(())
    }

    /// Start a module from its folder, with its output going to its log.
    pub fn start(&mut self, id: ModuleId, args: &[&str]) -> Result<()> {
        self.can_start(id)?;
        let spec = id.spec();
        let dir = self.modules.dir(id);
        let log_path = self.modules.output_log(id);
        let mut log = std::fs::File::create(&log_path)
            .with_context(|| format!("could not write {}", log_path.display()))?;
        let _ = writeln!(log, "Started by SC All-In-One at {}\n", crate::now_string());
        let mut cmd = Command::new(self.modules.program(id));
        if let Some(option) = spec.game_folder_arg {
            for folder in &self.game_folders {
                cmd.arg(option).arg(folder);
            }
        }
        cmd.current_dir(&dir)
            .args(args)
            .env(spec.terminal_env, "1")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        if let Some(var) = spec.stop_file_env {
            // One left from before is not a request to stop this start.
            let file = self.modules.stop_file(id);
            let _ = std::fs::remove_file(&file);
            cmd.env(var, file);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd.spawn().with_context(|| format!("could not start {}", spec.name))?;
        self.ended.remove(&id);
        self.children.insert(id, child);
        Ok(())
    }

    /// Start a module as part of "Launch all": one that runs already is left
    /// as it is, and the Mining overlay stays out while SC Watch runs.
    pub fn launch(&mut self, id: ModuleId) -> Launched {
        if matches!(self.state(id), State::Running { .. }) {
            return Launched::AlreadyRunning;
        }
        if id == ModuleId::MiningOverlay && self.running(ModuleId::ScWatch) {
            return Launched::LeftOut;
        }
        match self.start(id, &[]) {
            Ok(()) => Launched::Started,
            Err(e) => Launched::Failed(format!("{e:#}")),
        }
    }

    /// Ask the module to stop, wherever it was started from. It gets a few
    /// seconds to finish by itself (see [`first_stop`]) before it is ended
    /// outright; [`Supervisor::tick`] sees to that.
    pub fn stop(&mut self, id: ModuleId) {
        for pid in self.pids_of(id) {
            self.ask_to_stop(id, pid);
        }
    }

    /// Ask one of a module's programs to stop, once.
    fn ask_to_stop(&mut self, id: ModuleId, pid: u32) {
        if self.stopping.contains_key(&pid) {
            return;
        }
        let here = self.children.get(&id).is_some_and(|c| c.id() == pid);
        match first_stop(id, here, cfg!(windows)) {
            Stop::File => {
                if std::fs::write(self.modules.stop_file(id), b"").is_err() {
                    signal(pid, Signal::Kill);
                }
            }
            Stop::Signal(sig) => {
                signal(pid, sig);
            }
        }
        self.stopping.insert(pid, (Instant::now(), false));
    }

    /// Run often (the app does every second or two): notes who ended, ends
    /// modules that did not stop in time, and closes the Mining overlay while
    /// SC Watch runs when `overlay_rule` is on. Returns what was done that
    /// the user should hear about.
    pub fn tick(&mut self, overlay_rule: bool) -> Vec<String> {
        self.reap();
        let mut notes = Vec::new();
        let alive: HashSet<u32> = ModuleId::ALL.iter().flat_map(|id| self.pids_of(*id)).collect();
        self.stopping.retain(|pid, _| alive.contains(pid));
        for (pid, (since, ended)) in self.stopping.iter_mut() {
            if !*ended && since.elapsed() > STOP_GRACE {
                *ended = true;
                match self.children.values_mut().find(|c| c.id() == *pid) {
                    Some(child) => {
                        let _ = child.kill();
                    }
                    None => {
                        signal(*pid, Signal::Kill);
                    }
                }
            }
        }
        if overlay_rule
            && self.running(ModuleId::ScWatch)
            && matches!(self.state(ModuleId::MiningOverlay), State::Running { .. })
        {
            self.stop(ModuleId::MiningOverlay);
            notes.push(
                "The Mining overlay was closed: SC Watch is running, and it has the same overlay."
                    .to_string(),
            );
        }
        notes
    }

    /// Stop every module started here, waiting up to `wait` for them to
    /// finish before ending them outright. For when the app closes.
    pub fn stop_all_here(&mut self, wait: Duration) {
        let pids: Vec<(ModuleId, u32)> = self.children.iter().map(|(id, c)| (*id, c.id())).collect();
        for (id, pid) in pids {
            self.ask_to_stop(id, pid);
        }
        let deadline = Instant::now() + wait;
        while !self.children.is_empty() && Instant::now() < deadline {
            self.reap();
            std::thread::sleep(Duration::from_millis(50));
        }
        for (id, mut child) in self.children.drain() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(self.modules.stop_file(id));
        }
    }
}

/// How a module is first asked to stop.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    /// Make its [`STOP_FILE`].
    File,
    Signal(Signal),
}

/// How a module is first asked to stop: `here` when this program is one
/// started from here. On Linux: Ctrl+C for one that finishes its work on it,
/// else the usual request to end (which, unlike Ctrl+C, a program started in
/// the background does not ignore). Windows has no Ctrl+C for another
/// program's console, and these run without one: one started from here that
/// watches for its stop file is asked with that, others are ended. Both
/// keep their data safe when ended (SQLite's journal, files written whole).
fn first_stop(id: ModuleId, here: bool, windows: bool) -> Stop {
    let spec = id.spec();
    if windows {
        if here && spec.stop_file_env.is_some() { Stop::File } else { Stop::Signal(Signal::Kill) }
    } else if spec.handles_ctrl_c {
        Stop::Signal(Signal::Interrupt)
    } else {
        Stop::Signal(Signal::Term)
    }
}

fn signal(pid: u32, sig: Signal) -> bool {
    let Ok(mut sys) = System::new() else {
        return false;
    };
    let pid = Pid::from_u32(pid);
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), false);
    sys.process(pid).and_then(|p| p.kill_with(sig)).unwrap_or(false)
}

fn describe_exit(status: ExitStatus) -> String {
    match status.code() {
        Some(0) | Some(130) => "It stopped.".to_string(),
        Some(code) => format!("It stopped with exit code {code}; its output says why."),
        None => "It was stopped.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_modules_are_asked_to_stop() {
        use ModuleId::*;
        // Linux: Ctrl+C to SC Watch however it was started, the end request
        // to the overlay.
        for here in [true, false] {
            assert_eq!(first_stop(ScWatch, here, false), Stop::Signal(Signal::Interrupt));
            assert_eq!(first_stop(MiningOverlay, here, false), Stop::Signal(Signal::Term));
            assert_eq!(first_stop(Mfd, here, false), Stop::Signal(Signal::Term));
        }
        // Windows: the stop file to an SC Watch started from here, which
        // was told where it is; any other is ended.
        assert_eq!(first_stop(ScWatch, true, true), Stop::File);
        assert_eq!(first_stop(ScWatch, false, true), Stop::Signal(Signal::Kill));
        assert_eq!(first_stop(MiningOverlay, true, true), Stop::Signal(Signal::Kill));
        assert_eq!(first_stop(MiningOverlay, false, true), Stop::Signal(Signal::Kill));
        assert_eq!(first_stop(Mfd, true, true), Stop::Signal(Signal::Kill));
    }

    #[test]
    fn keys_and_names() {
        for id in ModuleId::ALL {
            assert_eq!(ModuleId::from_key(id.key()), Some(id));
            assert_eq!(ModuleId::from_key(&id.key().to_uppercase()), Some(id));
        }
        assert_eq!(ModuleId::from_key("nope"), None);
    }

    #[test]
    fn data_is_known_for_each_module() {
        for id in ModuleId::ALL {
            let spec = id.spec();
            assert_eq!(spec.shares_data(), spec.data_markers.is_empty(), "{id}");
        }
        let tmp = tempfile::tempdir().unwrap();
        let modules = Modules::at(tmp.path().join("modules"));
        let why = modules.import_data(ModuleId::Mfd, tmp.path()).unwrap_err().to_string();
        assert!(why.contains("uses the same data"), "{why}");
        // The MFD looks in the user's data folder, portable or not.
        let data = modules.data_dir(ModuleId::Mfd);
        assert_eq!(data, dirs::data_dir().unwrap().join("sc-watch-mfd"));
    }

    #[test]
    fn removing_the_mfd_leaves_the_users_ship_models() {
        let tmp = tempfile::tempdir().unwrap();
        let modules = Modules::at(tmp.path());
        let dir = modules.dir(ModuleId::Mfd);
        for f in ["licenses/a.html", "Ships/hornet.glb", "loose.glb", "README.md", OUTPUT_LOG] {
            let path = dir.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        let program = modules.program(ModuleId::Mfd);
        std::fs::write(&program, "x").unwrap();
        let files = ["licenses/a.html", "README.md", "../outside"].map(str::to_string).to_vec();
        let installed = Installed { tag: "v0.8.0".into(), files, ..Default::default() };
        std::fs::write(modules.manifest(ModuleId::Mfd), toml::to_string(&installed).unwrap()).unwrap();
        std::fs::write(tmp.path().join("outside"), "x").unwrap();
        modules.remove(ModuleId::Mfd).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["Ships", "loose.glb"]);
        assert!(dir.join("Ships/hornet.glb").exists() && tmp.path().join("outside").exists());

        // With none of the user's files, the folder goes.
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&program, "x").unwrap();
        modules.remove(ModuleId::Mfd).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn launch_all_leaves_running_modules_and_the_overlay_rule_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let modules = Modules::at(tmp.path());
        for id in ModuleId::ALL {
            std::fs::create_dir_all(modules.dir(id)).unwrap();
            std::fs::write(modules.program(id), b"").unwrap();
        }
        let mut sup = Supervisor::new(modules);
        let watch = Proc { pid: u32::MAX - 1, program: "sc-watch".into(), exe: None };
        sup.set_scan(Scan::from_procs(vec![watch]));
        assert_eq!(sup.launch(ModuleId::ScWatch), Launched::AlreadyRunning);
        assert_eq!(sup.launch(ModuleId::MiningOverlay), Launched::LeftOut);
        // An empty file is no program.
        assert!(matches!(sup.launch(ModuleId::Mfd), Launched::Failed(_)));
        sup.stop(ModuleId::ScWatch);
        assert_eq!(sup.launch(ModuleId::MiningOverlay), Launched::LeftOut, "not gone yet");
        let why = sup.can_start(ModuleId::ScWatch).unwrap_err().to_string();
        assert!(why.contains("still stopping"), "{why}");
    }

    #[test]
    fn program_names_compare_loosely() {
        assert_eq!(program_name("SC-Watch.EXE"), "sc-watch");
        assert_eq!(program_name("sc-watch (deleted)"), "sc-watch");
        assert_eq!(program_name("sc-mining-overlay.sc-aio-old (deleted)"), "sc-mining-overlay");
        let p = |program: &str, exe: Option<&str>| Proc {
            pid: 1,
            program: program.into(),
            exe: exe.map(PathBuf::from),
        };
        // Linux's short process name, when the program file cannot be read.
        assert!(p("sc-mining-overl", None).is("sc-mining-overlay"));
        assert!(!p("sc-mining-overl", Some("/x/sc-mining-overl")).is("sc-mining-overlay"));
        assert!(!p("sc-watch-ui", None).is("sc-watch"));
        let scan = Scan::from_procs(vec![p("sc-watch-watcher", None), p("sc-aio", None)]);
        assert!(scan.running(ModuleId::ScWatch));
        assert!(!scan.running(ModuleId::MiningOverlay));
        assert!(!scan.running(ModuleId::Mfd));
        // The MFD's name starts like SC Watch's, but is neither of its programs.
        let scan = Scan::from_procs(vec![p("sc-watch-mfd", Some("/m/mfd/sc-watch-mfd"))]);
        assert!(scan.running(ModuleId::Mfd));
        assert!(!scan.running(ModuleId::ScWatch));
    }

    #[test]
    fn versions() {
        let i = Installed { tag: "v0.4.0".into(), ..Default::default() };
        assert_eq!(i.version(), Some(Version::new(0, 4, 0)));
        let release = |v: &str| Release {
            repo: String::new(),
            version: Version::parse(v).unwrap(),
            tag: format!("v{v}"),
            page_url: String::new(),
            notes: String::new(),
            package_name: String::new(),
            package_url: String::new(),
            package_size: None,
            package_sha256: None,
            checksums_url: None,
        };
        assert!(i.outdated_by(&release("0.4.1")));
        assert!(!i.outdated_by(&release("0.4.0")));
        assert!(Installed::default().outdated_by(&release("0.1.0")), "unknown versions can update");
    }

    #[test]
    fn colour_codes_are_left_out() {
        assert_eq!(strip_ansi("\u{1b}[1;32mok\u{1b}[0m done"), "ok done");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn programs_inside_a_folder() {
        let p = Path::new;
        assert!(inside(p("/m/sc-watch/sc-watch"), p("/m/sc-watch"), false));
        assert!(inside(p("/m/sc-watch/sc-watch"), p("/m/sc-watch/"), false));
        assert!(!inside(p("/m/sc-watch-old/sc-watch"), p("/m/sc-watch"), false));
        assert!(!inside(p("/M/sc-watch/sc-watch"), p("/m/sc-watch"), false));
        assert!(inside(
            p(r"C:\Games\SC AIO\modules\sc-watch\sc-watch.exe"),
            p(r"\\?\C:\Games\sc aio\modules\sc-watch"),
            true
        ));
        assert!(!inside(p(r"C:\Games\other\sc-watch.exe"), p(r"\\?\C:\Games\SC AIO\modules\sc-watch"), true));
    }

    #[test]
    fn the_users_files_are_known() {
        assert!(users_own("portable.txt"));
        assert!(users_own("Portable.TXT"));
        assert!(users_own("data/sc-watch.db"));
        assert!(!users_own("sc-watch"));
        assert!(!users_own("licenses/data.html"));
        assert!(!users_own("database.txt"));
    }

    #[test]
    fn recorded_paths_stay_inside() {
        assert!(safe_relative("licenses/a.html").is_some());
        assert!(safe_relative("../x").is_none());
        assert!(safe_relative("/etc/x").is_none());
        assert!(safe_relative("").is_none());
    }

    #[test]
    fn the_overlay_cannot_start_beside_sc_watch() {
        let tmp = tempfile::tempdir().unwrap();
        let modules = Modules::at(tmp.path());
        for id in ModuleId::ALL {
            std::fs::create_dir_all(modules.dir(id)).unwrap();
            std::fs::write(modules.program(id), b"").unwrap();
        }
        let mut sup = Supervisor::new(modules);
        assert!(sup.can_start(ModuleId::MiningOverlay).is_ok());
        let watch = Proc { pid: u32::MAX - 1, program: "sc-watch".into(), exe: None };
        sup.set_scan(Scan::from_procs(vec![watch]));
        assert!(matches!(sup.state(ModuleId::ScWatch), State::Running { here: false, .. }));
        let why = sup.can_start(ModuleId::MiningOverlay).unwrap_err().to_string();
        assert!(why.contains("SC Watch is running"), "{why}");
        assert!(sup.can_start(ModuleId::ScWatch).is_err(), "already running");
    }

    #[test]
    fn the_overlay_is_closed_when_sc_watch_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let mut sup = Supervisor::new(Modules::at(tmp.path()));
        let watch = Proc { pid: u32::MAX - 1, program: "sc-watch".into(), exe: None };
        let overlay = Proc { pid: u32::MAX - 2, program: "sc-mining-overlay".into(), exe: None };
        sup.set_scan(Scan::from_procs(vec![overlay.clone()]));
        assert!(sup.tick(true).is_empty(), "the overlay alone is fine");
        sup.set_scan(Scan::from_procs(vec![watch.clone(), overlay.clone()]));
        assert!(sup.tick(false).is_empty(), "the rule is off");
        assert_eq!(sup.tick(true).len(), 1);
        assert_eq!(sup.state(ModuleId::MiningOverlay), State::Stopping);
        assert!(sup.tick(true).is_empty(), "asked once");
        sup.set_scan(Scan::from_procs(vec![watch]));
        sup.tick(true);
        assert_eq!(sup.state(ModuleId::MiningOverlay), State::Stopped);
    }

    #[test]
    fn sc_watch_settings_are_read() {
        let tmp = tempfile::tempdir().unwrap();
        let modules = Modules::at(tmp.path());
        let dir = modules.dir(ModuleId::ScWatch);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("portable.txt"), "").unwrap();
        assert_eq!(modules.data_dir(ModuleId::ScWatch), dir.join("data"));
        assert_eq!(modules.sc_watch_page(), "http://127.0.0.1:8731/");
        assert!(!modules.sc_watch_mining_overlay_on());
        std::fs::write(dir.join("data/settings.json"), r#"{"port": 8800, "mining": "on"}"#).unwrap();
        assert_eq!(modules.sc_watch_page(), "http://127.0.0.1:8800/");
        assert!(modules.sc_watch_mining_overlay_on());
        assert_eq!(
            modules.data_dir(ModuleId::MiningOverlay),
            modules.dir(ModuleId::MiningOverlay).join("data"),
            "the overlay keeps its data beside it"
        );
    }
}
