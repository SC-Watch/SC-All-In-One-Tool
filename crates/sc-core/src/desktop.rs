//! On Linux: an entry in the app menu, an icon on the desktop and icons of
//! our own in the taskbar.
//!
//! On Wayland a window cannot bring its own icon. The desktop looks for an
//! entry (`.desktop` file) named after the window's app id in
//! `~/.local/share/applications`, and shows that entry's icon, or a logo of
//! its own when there is none. So with the menu entry or the desktop icon
//! turned on, there is an entry for this program's window and for the MFD's
//! too; those not meant for the menu are hidden from it. The Mining overlay
//! and SC Watch have no window in the taskbar.
//!
//! The entries name their icons by path, not by a name in an icon theme: a
//! KDE that is running does not notice a theme folder made since it started,
//! and shows its own logo until the next login.
//!
//! Nothing is written until one of them is turned on, every entry carries
//! [`MARK`], and an entry without it is left alone. Turning both off removes
//! all of it.

use crate::icons::{self, Icon};
use crate::modules::{ModuleId, Modules};
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};

/// This program's window's app id, and the name of its entry.
pub const APP_ID: &str = "sc-aio";
/// The app ids the MFD's window has: its title up to 0.8.0, which sets none,
/// and the one meant for it.
const MFD_IDS: [&str; 2] = ["SC Watch MFD", "sc-watch-mfd"];
/// In every entry written here.
const MARK: &str = "X-SC-All-In-One=true";
const HIDDEN: &str = "NoDisplay=true";

/// Which of the two are turned on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub menu: bool,
    pub desktop: bool,
}

impl Shown {
    fn any(self) -> bool {
        self.menu || self.desktop
    }
}

#[derive(Clone, Debug)]
pub struct Desktop {
    /// The user's data folder, `~/.local/share`.
    data: PathBuf,
    /// The folder shown on the desktop, if there is one.
    desktop: Option<PathBuf>,
    /// This program, as it was when it started: an update moves it aside.
    program: PathBuf,
    modules: Modules,
}

impl Desktop {
    pub fn locate(modules: &Modules) -> Result<Self> {
        let program = match std::env::var_os("APPIMAGE") {
            Some(file) => PathBuf::from(file),
            None => std::env::current_exe().context("the program's own file could not be found")?,
        };
        let home = dirs::home_dir();
        // Where there is no desktop folder, the setting names the home folder.
        let desktop = dirs::desktop_dir()
            .or_else(|| Some(home.as_ref()?.join("Desktop")))
            .filter(|d| Some(d) != home.as_ref() && d.is_dir());
        Ok(Desktop {
            data: dirs::data_dir().context("could not find your user data folder")?,
            desktop,
            program,
            modules: modules.clone(),
        })
    }

    /// Whether this system has a folder for icons on the desktop.
    pub fn has_desktop(&self) -> bool {
        self.desktop.is_some()
    }

    fn applications(&self) -> PathBuf {
        self.data.join("applications")
    }
    fn menu_entry(&self) -> PathBuf {
        self.applications().join(format!("{APP_ID}.desktop"))
    }
    fn desktop_entry(&self) -> Option<PathBuf> {
        Some(self.desktop.as_ref()?.join(format!("{APP_ID}.desktop")))
    }
    fn mfd_entries(&self) -> [PathBuf; 2] {
        MFD_IDS.map(|id| self.applications().join(format!("{id}.desktop")))
    }
    fn icon_file(&self, icon: &Icon) -> PathBuf {
        self.data.join("icons").join(format!("{}.png", icon.name))
    }

    /// What is turned on now.
    pub fn shown(&self) -> Shown {
        Shown {
            menu: ours(&self.menu_entry()).is_some_and(|text| !text.lines().any(|l| l == HIDDEN)),
            desktop: self.desktop_entry().is_some_and(|p| ours(&p).is_some()),
        }
    }

    /// Another copy of this program that the entries start, if it is still
    /// there. (Of a folder that was moved, nothing is there any more.)
    pub fn other_copy(&self) -> Option<PathBuf> {
        [Some(self.menu_entry()), self.desktop_entry()]
            .into_iter()
            .flatten()
            .filter_map(|p| program_of(&ours(&p)?))
            .find(|p| *p != self.program && p.is_file())
    }

    /// Put things as they are turned on: write what is missing or out of
    /// date, and remove what is not wanted any more.
    pub fn show(&self, shown: Shown) -> Result<()> {
        let menu = self.menu_entry();
        if shown.any() {
            free(&menu)?;
            write(&self.icon_file(&icons::APP), icons::APP.png, false)?;
            write(&menu, self.app_entry(!shown.menu)?.as_bytes(), true)?;
        }
        if shown.desktop {
            let Some(file) = self.desktop_entry() else { bail!("there is no desktop folder to put it in") };
            free(&file)?;
            // KDE asks before it starts one that is not marked as a program.
            write(&file, self.app_entry(false)?.as_bytes(), true)?;
        } else if let Some(file) = self.desktop_entry() {
            remove_ours(&file)?;
        }

        let icon = icons::module(ModuleId::Mfd);
        let program = self.modules.program(ModuleId::Mfd);
        let program = std::path::absolute(&program).unwrap_or(program);
        if shown.any() && program.is_file() {
            write(&self.icon_file(icon), icon.png, false)?;
            for (file, id) in self.mfd_entries().iter().zip(MFD_IDS) {
                // One the user made does the same job.
                if free(file).is_ok() {
                    let text = entry(ModuleId::Mfd.name(), &program, &self.icon_file(icon), id, &[HIDDEN])?;
                    write(file, text.as_bytes(), true)?;
                }
            }
        } else {
            for file in self.mfd_entries() {
                remove_ours(&file)?;
            }
            remove(&self.icon_file(icon))?;
        }

        if !shown.any() {
            remove_ours(&menu)?;
            remove(&self.icon_file(&icons::APP))?;
        }
        Ok(())
    }

    /// Bring what is turned on up to date: after the program's folder was
    /// moved, an update changed something, or the MFD was installed or
    /// removed. Leaves things alone while they start another copy.
    pub fn refresh(&self) -> Result<()> {
        // Our entry is there, hidden, when the desktop icon was thrown away
        // by hand: then the rest goes too.
        if (ours(&self.menu_entry()).is_none() && !self.shown().any()) || self.other_copy().is_some() {
            return Ok(());
        }
        self.show(self.shown())
    }

    fn app_entry(&self, hidden: bool) -> Result<String> {
        let mut more = vec![
            "Comment=Profiles, joysticks, key mapping and companion tools for Star Citizen",
            "Categories=Game;",
            "Keywords=Star Citizen;SC Watch;MFD;mining;joystick;",
        ];
        if hidden {
            more.push(HIDDEN);
        }
        entry("SC All-In-One", &self.program, &self.icon_file(&icons::APP), APP_ID, &more)
    }
}

/// An entry's text, if it is there and one of ours.
fn ours(file: &Path) -> Option<String> {
    fs::read_to_string(file).ok().filter(|text| text.lines().any(|l| l == MARK))
}

/// Whether `file` can be written: nothing is there, or one of ours.
fn free(file: &Path) -> Result<()> {
    if fs::symlink_metadata(file).is_ok() && ours(file).is_none() {
        bail!(
            "{} is there already and was not made by SC All-In-One, so it was left alone; move it away first",
            file.display()
        );
    }
    Ok(())
}

/// Write `file` unless it says that already.
fn write(file: &Path, contents: &[u8], program: bool) -> Result<()> {
    if fs::read(file).is_ok_and(|now| now == contents) {
        return Ok(());
    }
    crate::fsutil::write_atomic(file, contents)?;
    if program {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(file, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("could not mark {} as a program", file.display()))?;
    }
    Ok(())
}

fn remove(file: &Path) -> Result<()> {
    if !file.exists() {
        return Ok(());
    }
    fs::remove_file(file).with_context(|| format!("could not remove {}", file.display()))
}

fn remove_ours(file: &Path) -> Result<()> {
    if ours(file).is_some() { remove(file) } else { Ok(()) }
}

fn entry(name: &str, program: &Path, icon: &Path, app_id: &str, more: &[&str]) -> Result<String> {
    let text = |path: &Path| match path.to_str().filter(|p| !p.chars().any(char::is_control)) {
        Some(p) => Ok(p.to_string()),
        None => bail!("{} has characters in its path that a menu entry cannot hold", path.display()),
    };
    let path = &text(program)?;
    let folder = program.parent().and_then(Path::to_str).unwrap_or("/");
    let mut lines = vec![
        "[Desktop Entry]".to_string(),
        "Type=Application".to_string(),
        format!("Name={name}"),
        format!("Exec={}", escape(&quote(path))),
        // Hides the entry when the program is gone, and says which copy it starts.
        format!("TryExec={}", escape(path)),
        format!("Path={}", escape(folder)),
        format!("Icon={}", escape(&text(icon)?)),
        "Terminal=false".to_string(),
        "StartupNotify=true".to_string(),
        format!("StartupWMClass={app_id}"),
    ];
    lines.extend(more.iter().map(|l| l.to_string()));
    lines.push(MARK.to_string());
    Ok(lines.join("\n") + "\n")
}

/// A program's path as an argument of `Exec`.
fn quote(path: &str) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' | '\\' => out.extend(['\\', c]),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Text as a value in an entry.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
}

/// The program an entry of ours starts.
fn program_of(text: &str) -> Option<PathBuf> {
    let path = text.lines().find_map(|l| l.strip_prefix("TryExec="))?;
    Some(PathBuf::from(path.replace("\\\\", "\\")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Home {
        tmp: tempfile::TempDir,
    }

    impl Home {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            fs::create_dir_all(tmp.path().join("Desktop")).unwrap();
            Home { tmp }
        }
        fn path(&self, rel: &str) -> PathBuf {
            self.tmp.path().join(rel)
        }
        /// A copy of the program in `folder`, with the MFD if asked.
        fn copy(&self, folder: &str, mfd: bool) -> Desktop {
            let dir = self.path(folder);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("sc-aio"), "").unwrap();
            let modules = Modules::at(dir.join("modules"));
            if mfd {
                fs::create_dir_all(modules.dir(ModuleId::Mfd)).unwrap();
                fs::write(modules.program(ModuleId::Mfd), "").unwrap();
            }
            Desktop {
                data: self.path("share"),
                desktop: Some(self.path("Desktop")),
                program: dir.join("sc-aio"),
                modules,
            }
        }
        fn files(&self) -> Vec<String> {
            fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
                for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                    if e.path().is_dir() {
                        walk(&e.path(), root, out);
                    } else {
                        out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned());
                    }
                }
            }
            let mut out = Vec::new();
            for dir in ["share", "Desktop"] {
                walk(&self.path(dir), self.tmp.path(), &mut out);
            }
            out.sort();
            out
        }
        fn read(&self, rel: &str) -> String {
            fs::read_to_string(self.path(rel)).unwrap()
        }
    }

    const MENU: Shown = Shown { menu: true, desktop: false };
    const DESKTOP: Shown = Shown { menu: false, desktop: true };
    const BOTH: Shown = Shown { menu: true, desktop: true };
    const NONE: Shown = Shown { menu: false, desktop: false };

    #[test]
    fn nothing_is_written_unless_asked() {
        let home = Home::new();
        let d = home.copy("aio", true);
        assert_eq!(d.shown(), NONE);
        d.refresh().unwrap();
        d.show(NONE).unwrap();
        assert!(home.files().is_empty());
    }

    #[test]
    fn the_menu_and_the_desktop_are_separate() {
        let home = Home::new();
        let d = home.copy("aio", false);
        for shown in [MENU, DESKTOP, BOTH, NONE, BOTH, DESKTOP, MENU] {
            d.show(shown).unwrap();
            assert_eq!(d.shown(), shown);
            let menu = home.path("share/applications/sc-aio.desktop");
            // Either way the window has an entry, for its icon in the taskbar.
            assert_eq!(menu.exists(), shown.any());
            if shown.any() {
                assert_eq!(fs::read_to_string(menu).unwrap().contains(HIDDEN), !shown.menu);
            }
        }
        d.show(BOTH).unwrap();
        assert!(!home.read("Desktop/sc-aio.desktop").contains(HIDDEN));
        let mode = fs::metadata(home.path("Desktop/sc-aio.desktop")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        d.show(NONE).unwrap();
        assert!(home.files().is_empty(), "{:?}", home.files());
    }

    #[test]
    fn the_mfd_gets_its_icon_while_it_is_installed() {
        let home = Home::new();
        let d = home.copy("aio", true);
        d.show(MENU).unwrap();
        for id in MFD_IDS {
            let text = home.read(&format!("share/applications/{id}.desktop"));
            let icon = home.path("share/icons/sc-watch-mfd.png");
            assert!(text.contains(&format!("\nIcon={}\n", icon.display())), "{text}");
            assert!(icon.is_file());
            assert!(text.contains(&format!("\nStartupWMClass={id}\n")), "{text}");
            assert!(text.contains(HIDDEN), "it is started from the app");
        }
        fs::remove_file(d.modules.program(ModuleId::Mfd)).unwrap();
        d.refresh().unwrap();
        assert!(!home.files().iter().any(|f| f.to_lowercase().contains("mfd")), "{:?}", home.files());
        assert_eq!(d.shown(), MENU);
    }

    #[test]
    fn a_moved_folder_is_followed_and_another_copy_is_not() {
        let home = Home::new();
        let d = home.copy("aio", true);
        d.show(BOTH).unwrap();
        fs::rename(home.path("aio"), home.path("apps")).unwrap();
        let moved = home.copy("apps", true);
        assert_eq!(moved.other_copy(), None);
        moved.refresh().unwrap();
        for f in ["Desktop/sc-aio.desktop", "share/applications/sc-aio.desktop"] {
            assert_eq!(program_of(&home.read(f)), Some(home.path("apps/sc-aio")), "{f}");
        }
        let mfd = program_of(&home.read("share/applications/SC Watch MFD.desktop"));
        assert_eq!(mfd, Some(home.path("apps/modules/mfd/sc-watch-mfd")));

        // A second copy leaves them be until it is asked to take over.
        let second = home.copy("second", false);
        assert_eq!(second.other_copy(), Some(home.path("apps/sc-aio")));
        second.refresh().unwrap();
        assert_eq!(moved.other_copy(), None);
        second.show(BOTH).unwrap();
        assert_eq!(second.other_copy(), None);
        assert_eq!(moved.other_copy(), Some(home.path("second/sc-aio")));
    }

    #[test]
    fn an_old_entry_is_brought_up_to_date() {
        let home = Home::new();
        let d = home.copy("aio", false);
        d.show(MENU).unwrap();
        let file = home.path("share/applications/sc-aio.desktop");
        let good = fs::read_to_string(&file).unwrap();
        fs::write(&file, good.replace("Categories=Game;\n", "")).unwrap();
        fs::remove_file(home.path("share/icons/sc-aio.png")).unwrap();
        d.refresh().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), good);
        assert!(home.path("share/icons/sc-aio.png").is_file());
    }

    #[test]
    fn a_desktop_icon_thrown_away_by_hand_takes_the_rest_along() {
        let home = Home::new();
        let d = home.copy("aio", true);
        d.show(DESKTOP).unwrap();
        fs::remove_file(home.path("Desktop/sc-aio.desktop")).unwrap();
        d.refresh().unwrap();
        assert!(home.files().is_empty(), "{:?}", home.files());
    }

    #[test]
    fn entries_of_the_users_own_are_left_alone() {
        let home = Home::new();
        let d = home.copy("aio", true);
        let apps = home.path("share/applications");
        fs::create_dir_all(&apps).unwrap();
        let own = "[Desktop Entry]\nName=Mine\n";
        fs::write(apps.join("SC Watch MFD.desktop"), own).unwrap();
        d.show(MENU).unwrap();
        d.show(NONE).unwrap();
        assert_eq!(home.files(), ["share/applications/SC Watch MFD.desktop"]);
        fs::write(apps.join("sc-aio.desktop"), own).unwrap();
        let why = d.show(MENU).unwrap_err().to_string();
        assert!(why.contains("was not made by SC All-In-One"), "{why}");
        assert_eq!(d.shown(), NONE);
        d.refresh().unwrap();
        assert_eq!(home.read("share/applications/sc-aio.desktop"), own);
        assert_eq!(home.read("share/applications/SC Watch MFD.desktop"), own);
    }

    #[test]
    fn paths_are_written_as_the_desktop_reads_them() {
        let text = entry("X", Path::new("/home/a b/100%/$x\\y/sc-aio"), Path::new("/i"), "id", &[]).unwrap();
        assert!(text.contains("\nExec=\"/home/a b/100%%/\\\\$x\\\\\\\\y/sc-aio\"\n"), "{text}");
        assert!(text.contains("\nPath=/home/a b/100%/$x\\\\y\n"), "{text}");
        assert_eq!(program_of(&text), Some(PathBuf::from("/home/a b/100%/$x\\y/sc-aio")));
        assert!(entry("X", Path::new("/a\nb/sc-aio"), Path::new("/i"), "id", &[]).is_err());
    }
}
