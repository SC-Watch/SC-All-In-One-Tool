//! Where the tool keeps its own things: settings, profiles, remembered
//! joysticks and backups.
//!
//! Portable by default, like the release folder it ships in: if
//! `portable.txt` sits next to the program, everything goes in `data` beside
//! it, so the whole tool is one folder you can move or copy. Without that
//! file it uses the usual per-user folder (`%APPDATA%\sc-aio` on Windows,
//! `~/.local/share/sc-aio` on Linux).

use crate::launch::LaunchItem;
use crate::modules::ModuleId;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const PORTABLE_MARKER: &str = "portable.txt";
const APP_DIR: &str = "sc-aio";

#[derive(Clone, Debug)]
pub struct DataDir {
    pub root: PathBuf,
    pub portable: bool,
}

impl DataDir {
    /// Work out where data lives for this run.
    pub fn locate() -> Result<Self> {
        if let Some(dir) = std::env::var_os("SC_AIO_DATA") {
            return Ok(DataDir { root: PathBuf::from(dir), portable: true });
        }
        if let Some(dir) = program_dir()
            && dir.join(PORTABLE_MARKER).exists()
        {
            return Ok(DataDir { root: dir.join("data"), portable: true });
        }
        let base = dirs::data_dir().context("could not find your user data folder")?;
        Ok(DataDir { root: base.join(APP_DIR), portable: false })
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        DataDir { root: root.into(), portable: true }
    }

    pub fn config_file(&self) -> PathBuf {
        self.root.join("settings.toml")
    }
    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }
    /// The remembered joystick setup for one game version.
    pub fn joystick_file(&self, channel: &crate::install::Channel) -> PathBuf {
        let id = crate::fsutil::short_hash(&channel.dir.to_string_lossy());
        self.root
            .join("joysticks")
            .join(format!("{}-{id}.toml", crate::fsutil::safe_file_name(&channel.name)))
    }
}

/// The folder the user sees the program in. For an AppImage that is the
/// folder holding the `.AppImage` file, not its read-only mount.
pub(crate) fn program_dir() -> Option<PathBuf> {
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        return Path::new(&appimage).parent().map(Path::to_path_buf);
    }
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// Settings the user chooses.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `StarCitizen` folders added by hand.
    pub installs: Vec<PathBuf>,
    /// The game version last picked.
    pub selected_install: Option<PathBuf>,
    pub selected_channel: Option<String>,
    /// Programs to start with "Launch all".
    pub launch: Vec<LaunchItem>,
    /// The key mapping in use.
    pub key_mapping: Option<String>,
    /// Start key mapping when the app opens.
    pub key_mapping_autostart: bool,
    /// Do not ask GitHub for new versions when the app starts.
    pub skip_update_check: bool,
    /// A version whose update banner was closed; it is not offered again.
    pub update_dismissed: Option<String>,
    /// Modules turned on in Settings, by key: each has its own page.
    pub modules: Vec<String>,
    /// Modules started when the app opens, by key.
    pub modules_autostart: Vec<String>,
    /// Modules started with "Launch all", by key. Set it with
    /// [`Config::set_module_launch`], which keeps SC Watch and the Mining
    /// overlay from both being in it.
    pub modules_launch: Vec<String>,
    /// StarStrings is turned on in Settings: it has its own page.
    pub starstrings: bool,
    /// Do not update StarStrings when the app opens.
    pub starstrings_skip_auto_update: bool,
}

impl Config {
    pub fn load(data: &DataDir) -> Result<Self> {
        let path = data.config_file();
        if !path.exists() {
            return Ok(Config::default());
        }
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("could not read {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("{} could not be read", path.display()))
    }

    pub fn save(&self, data: &DataDir) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        crate::fsutil::write_atomic(&data.config_file(), text.as_bytes())
    }

    /// The modules "Launch all" starts: of those turned on, the ones put in
    /// it, and never both SC Watch and the Mining overlay.
    pub fn modules_to_launch(&self) -> Vec<ModuleId> {
        let has = |list: &[String], id: ModuleId| list.iter().any(|k| k == id.key());
        let mut ids: Vec<ModuleId> = ModuleId::ALL
            .into_iter()
            .filter(|id| has(&self.modules, *id) && has(&self.modules_launch, *id))
            .collect();
        // Only a settings file changed by hand says both.
        if ids.contains(&ModuleId::ScWatch) {
            ids.retain(|id| *id != ModuleId::MiningOverlay);
        }
        ids
    }

    /// Put a module in "Launch all" or take it out. SC Watch has the Mining
    /// overlay's work built in and the two never run together, so putting in
    /// one takes out the other, which is returned.
    pub fn set_module_launch(&mut self, id: ModuleId, on: bool) -> Option<ModuleId> {
        let before = self.modules_to_launch();
        self.modules_launch.retain(|k| k != id.key());
        if !on {
            return None;
        }
        self.modules_launch.push(id.key().to_string());
        let other = match id {
            ModuleId::ScWatch => ModuleId::MiningOverlay,
            ModuleId::MiningOverlay => ModuleId::ScWatch,
            ModuleId::Mfd => return None,
        };
        self.modules_launch.retain(|k| k != other.key());
        before.contains(&other).then_some(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ModuleId::*;

    fn all_on() -> Config {
        Config { modules: ModuleId::ALL.map(|id| id.key().to_string()).to_vec(), ..Default::default() }
    }

    #[test]
    fn launch_all_never_has_both_sc_watch_and_the_overlay() {
        let mut c = all_on();
        assert!(c.modules_to_launch().is_empty(), "off until turned on");
        assert_eq!(c.set_module_launch(Mfd, true), None);
        assert_eq!(c.set_module_launch(MiningOverlay, true), None);
        assert_eq!(c.modules_to_launch(), [MiningOverlay, Mfd]);
        assert_eq!(c.set_module_launch(ScWatch, true), Some(MiningOverlay));
        assert_eq!(c.modules_to_launch(), [ScWatch, Mfd]);
        assert_eq!(c.set_module_launch(MiningOverlay, true), Some(ScWatch));
        assert_eq!(c.modules_to_launch(), [MiningOverlay, Mfd]);
        assert_eq!(c.set_module_launch(MiningOverlay, false), None);
        assert_eq!(c.set_module_launch(Mfd, false), None);
        assert!(c.modules_launch.is_empty());
        // Both, written into the file by hand.
        c.modules_launch = vec!["mining-overlay".into(), "sc-watch".into()];
        assert_eq!(c.modules_to_launch(), [ScWatch]);
    }

    #[test]
    fn launch_all_leaves_out_modules_turned_off() {
        let mut c = all_on();
        c.set_module_launch(ScWatch, true);
        c.modules.retain(|k| k != "sc-watch");
        assert!(c.modules_to_launch().is_empty());
        // Nothing the user saw in it was taken out.
        assert_eq!(c.set_module_launch(MiningOverlay, true), None);
        assert_eq!(c.modules_to_launch(), [MiningOverlay]);
    }

    #[test]
    fn settings_of_an_older_version_are_read() {
        let c: Config = toml::from_str("modules = [\"mfd\"]\n").unwrap();
        assert!(c.modules_launch.is_empty());
    }
}
