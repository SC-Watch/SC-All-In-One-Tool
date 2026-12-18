//! Named snapshots of a game version's settings: bindings (with each
//! device's saturation, deadzones, curves and invert settings),
//! `attributes.xml` and `user.cfg`.
//!
//! A profile leaves out the game's telemetry passphrase and the other
//! settings of its Telemetry API ([`attributes::is_telemetry`],
//! [`user_cfg::is_telemetry_line`]).

use crate::data::DataDir;
use crate::fsutil::{TextFile, safe_file_name, write_atomic};
use crate::install::Channel;
use crate::{attributes, user_cfg};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const META: &str = "profile.toml";
pub const CONTROLS_FILE: &str = "actionmaps.xml";
pub const ATTRIBUTES_FILE: &str = "attributes.xml";
pub const USER_CFG_FILE: &str = "user.cfg";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileMeta {
    pub name: String,
    pub created: String,
    /// The game version it was saved from.
    pub from_channel: String,
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub meta: ProfileMeta,
    pub dir: PathBuf,
}

impl Profile {
    pub fn name(&self) -> &str {
        &self.meta.name
    }
    pub fn controls(&self) -> PathBuf {
        self.dir.join(CONTROLS_FILE)
    }
    pub fn attributes(&self) -> PathBuf {
        self.dir.join(ATTRIBUTES_FILE)
    }
    pub fn user_cfg(&self) -> PathBuf {
        self.dir.join(USER_CFG_FILE)
    }
    pub fn has_controls(&self) -> bool {
        self.controls().is_file()
    }
    pub fn has_attributes(&self) -> bool {
        self.attributes().is_file()
    }
    pub fn has_user_cfg(&self) -> bool {
        self.user_cfg().is_file()
    }
}

/// The saved profiles, by name. A profile saved by an older version may hold
/// the telemetry passphrase: it is removed from it here.
pub fn list(data: &DataDir) -> Result<Vec<Profile>> {
    let dir = data.profiles_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("could not read {}", dir.display()))? {
        let path = entry?.path();
        let meta_path = path.join(META);
        let Ok(text) = std::fs::read_to_string(&meta_path) else { continue };
        if let Ok(meta) = toml::from_str::<ProfileMeta>(&text) {
            let profile = Profile { meta, dir: path };
            // A file that cannot be cleaned (not valid XML, say) stays as it
            // is: the profile still lists, and a restore never writes its
            // telemetry settings back.
            let _ = remove_telemetry(&profile);
            out.push(profile);
        }
    }
    out.sort_by_key(|p| p.meta.name.to_lowercase());
    Ok(out)
}

pub fn find(data: &DataDir, name: &str) -> Result<Profile> {
    list(data)?
        .into_iter()
        .find(|p| p.meta.name.eq_ignore_ascii_case(name.trim()))
        .with_context(|| format!("there is no profile called \"{}\"", name.trim()))
}

/// Save the channel's current settings under `name`.
pub fn save(data: &DataDir, name: &str, channel: &Channel, overwrite: bool) -> Result<Profile> {
    let name = name.trim();
    if name.is_empty() {
        bail!("give the profile a name");
    }
    let sources = [
        (channel.actionmaps(), CONTROLS_FILE),
        (channel.attributes(), ATTRIBUTES_FILE),
        (channel.user_cfg(), USER_CFG_FILE),
    ];
    // Read everything first, so a file that cannot be read leaves any
    // profile being replaced as it was.
    let mut files = Vec::new();
    for (src, file) in sources {
        if src.is_file() {
            files.push((file, profile_copy(&src, file)?));
        }
    }
    if files.is_empty() {
        bail!(
            "{} has no settings files yet. Start the game once and change a setting, then save.",
            channel.name
        );
    }
    // Names are unique ignoring case, on Linux as on Windows.
    if let Ok(existing) = find(data, name) {
        if !overwrite {
            bail!("a profile called \"{}\" already exists", existing.meta.name);
        }
        std::fs::remove_dir_all(&existing.dir)
            .with_context(|| format!("could not replace {}", existing.dir.display()))?;
    }
    let mut dir = data.profiles_dir().join(safe_file_name(name));
    let mut n = 2;
    while dir.exists() {
        // Two names can clean up to the same folder name ("a/b" and "a_b").
        dir = data.profiles_dir().join(format!("{}-{n}", safe_file_name(name)));
        n += 1;
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    for (file, bytes) in files {
        write_atomic(&dir.join(file), &bytes)?;
    }
    let meta = ProfileMeta {
        name: name.to_string(),
        created: crate::now_string(),
        from_channel: channel.name.clone(),
    };
    write_atomic(&dir.join(META), toml::to_string_pretty(&meta)?.as_bytes())?;
    Ok(Profile { meta, dir })
}

/// A settings file's contents as a profile keeps them: without the
/// telemetry settings.
fn profile_copy(src: &Path, file: &str) -> Result<Vec<u8>> {
    let bytes = std::fs::read(src).with_context(|| format!("could not read {}", src.display()))?;
    without_telemetry(bytes, file).with_context(|| format!("could not read {}", src.display()))
}

fn without_telemetry(bytes: Vec<u8>, file: &str) -> Result<Vec<u8>> {
    Ok(match file {
        ATTRIBUTES_FILE => {
            let xml = TextFile::from_string(std::str::from_utf8(&bytes)?.to_string());
            match attributes::without_telemetry(&xml.text)? {
                Some(text) => xml.with_text(text).into_bytes(),
                None => bytes,
            }
        }
        USER_CFG_FILE => user_cfg::without_telemetry(&bytes).unwrap_or(bytes),
        _ => bytes,
    })
}

/// Take the telemetry settings out of a profile saved by an older version.
/// Returns whether anything was removed.
pub fn remove_telemetry(profile: &Profile) -> Result<bool> {
    let attrs = remove_telemetry_from(&profile.attributes(), ATTRIBUTES_FILE);
    let cfg = remove_telemetry_from(&profile.user_cfg(), USER_CFG_FILE);
    Ok(attrs? | cfg?)
}

fn remove_telemetry_from(path: &Path, file: &str) -> Result<bool> {
    let Ok(bytes) = std::fs::read(path) else { return Ok(false) };
    let clean = without_telemetry(bytes.clone(), file)
        .with_context(|| format!("could not read {}", path.display()))?;
    if clean == bytes {
        return Ok(false);
    }
    write_atomic(path, &clean)?;
    Ok(true)
}

pub fn delete(data: &DataDir, name: &str) -> Result<()> {
    let profile = find(data, name)?;
    std::fs::remove_dir_all(&profile.dir)
        .with_context(|| format!("could not delete {}", profile.dir.display()))
}
