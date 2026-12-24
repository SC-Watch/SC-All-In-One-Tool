//! StarStrings: MrKraken's community text for Star Citizen
//! (<https://github.com/MrKraken/StarStrings>). Contracts name the
//! blueprints they can award, components show their size and grade, mining
//! names are shorter, and more.
//!
//! It is not a program but text the game reads when it starts:
//! `Data/Localization/english/global.ini` in a game version's folder, and a
//! `g_language = english` line in its `user.cfg` so the game uses it.
//! MrKraken publishes it again after each game patch, always under the same
//! release tags, so a pack is known by its download's checksum rather than
//! by a version number.
//!
//! The `user.cfg` line goes in without disturbing anything else there: a
//! line choosing another language is changed, a file without one has it
//! added, and only a game version with no `user.cfg` at all gets the pack's
//! own (see [`crate::user_cfg::set_language`]). Removing StarStrings undoes
//! both. What is installed where is kept in `starstrings.json` in the data
//! folder.

use crate::data::DataDir;
use crate::install::{Channel, resolve};
use crate::user_cfg::{self, LanguageChange};
use crate::{backup, fsutil, update};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const REPO: &str = "MrKraken/StarStrings";
pub const NAME: &str = "StarStrings";
/// A test server to ask instead of GitHub: `{tag}` in it is replaced by the
/// release tag, e.g. `http://127.0.0.1:8000/starstrings/{tag}.json`.
pub const URL_OVERRIDE: &str = "SC_AIO_STARSTRINGS_URL";
/// The language the packs are in, as far as is known before unpacking one.
pub const LANGUAGE: &str = "english";
const RECORDS: &str = "starstrings.json";
/// Far more than a pack holds (one is 12 MB unpacked).
const MAX_UNPACKED: u64 = 256 * 1024 * 1024;

/// MrKraken's two packs: one for the live game, one for the test servers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pack {
    Live,
    Ptu,
}

impl Pack {
    pub const ALL: [Pack; 2] = [Pack::Live, Pack::Ptu];

    pub fn name(self) -> &'static str {
        match self {
            Pack::Live => "LIVE",
            Pack::Ptu => "PTU",
        }
    }
    /// Its release tag; each new pack replaces the release under it.
    pub fn tag(self) -> &'static str {
        match self {
            Pack::Live => "latest",
            Pack::Ptu => "latest-ptu",
        }
    }
    fn asset(self) -> &'static str {
        match self {
            Pack::Live => "StarStrings-LIVE.zip",
            Pack::Ptu => "StarStrings-PTU.zip",
        }
    }
    /// The pack for a game version: LIVE's for LIVE, the PTU's for the test
    /// servers. None for others, such as TECH-PREVIEW, whose builds neither
    /// pack follows.
    pub fn for_channel(channel: &str) -> Option<Pack> {
        if channel.eq_ignore_ascii_case("LIVE") {
            Some(Pack::Live)
        } else if ["PTU", "EPTU"].iter().any(|c| c.eq_ignore_ascii_case(channel)) {
            Some(Pack::Ptu)
        } else {
            None
        }
    }
}

/// The newest pack on GitHub.
#[derive(Clone, Debug, PartialEq)]
pub struct PackRelease {
    pub pack: Pack,
    /// What tells it from the packs before it: its download's sha256.
    pub id: String,
    /// When it was made and from which change, e.g. `2026-12-19 (5fedd3b)`.
    pub label: String,
    pub page_url: String,
    pub url: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

#[derive(Deserialize)]
struct ApiRelease {
    #[serde(default)]
    name: Option<String>,
    html_url: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    digest: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

/// `2026-12-19 (5fedd3b)` from a release named
/// `SC LIVE Build (release-2026-12-19-5fedd3b)`, else the day it was
/// published.
fn label(name: &str, published: Option<&str>) -> String {
    let made = name.rsplit_once("release-").map(|(_, rest)| rest.trim_end_matches(')').trim());
    if let Some(made) = made
        && made.len() > 11
        && made.as_bytes()[10] == b'-'
        && made[..10].bytes().all(|b| b.is_ascii_digit() || b == b'-')
    {
        return format!("{} ({})", &made[..10], &made[11..]);
    }
    published.map(|p| p.chars().take(10).collect()).unwrap_or_else(|| "date unknown".into())
}

/// Read GitHub's answer about a pack's release. `None` when it holds no pack.
pub(crate) fn read_release(json: &str, pack: Pack) -> Result<Option<PackRelease>> {
    let r: ApiRelease = serde_json::from_str(json).context("GitHub's answer could not be read")?;
    if r.draft {
        return Ok(None);
    }
    let asset = r
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(pack.asset()))
        .or_else(|| r.assets.iter().find(|a| a.name.to_ascii_lowercase().ends_with(".zip")));
    let Some(asset) = asset else { return Ok(None) };
    let sha256 = asset.digest.as_deref().and_then(update::sha256_digest);
    let id = sha256.clone().unwrap_or_else(|| {
        format!(
            "{}|{}",
            asset.updated_at.as_deref().or(r.published_at.as_deref()).unwrap_or(""),
            asset.size.unwrap_or(0)
        )
    });
    Ok(Some(PackRelease {
        pack,
        id,
        label: label(r.name.as_deref().unwrap_or(""), r.published_at.as_deref()),
        page_url: r.html_url,
        url: asset.browser_download_url.clone(),
        size: asset.size,
        sha256,
    }))
}

/// Ask GitHub for the newest pack. `None` when none is published just now
/// (MrKraken's release is replaced, not added to, so there is a moment
/// without one).
pub fn latest(pack: Pack) -> Result<Option<PackRelease>> {
    let url = match std::env::var(URL_OVERRIDE) {
        Ok(u) => u.replace("{tag}", pack.tag()),
        Err(_) => format!("https://api.github.com/repos/{REPO}/releases/tags/{}", pack.tag()),
    };
    match update::get_api(&url).context("could not check StarStrings' releases")? {
        Some(json) => read_release(&json, pack),
        None => Ok(None),
    }
}

/// Download a pack and check it against GitHub's record of it.
pub fn download(release: &PackRelease, progress: impl FnMut(u64, Option<u64>)) -> Result<Vec<u8>> {
    let bytes = update::get_bytes(&release.url, REPO, progress)?;
    if let Some(expected) = &release.sha256
        && update::sha256_hex(&bytes) != *expected
    {
        bail!("the download did not match its checksum, so it was not used; try again");
    }
    Ok(bytes)
}

/// What a pack holds.
#[derive(Debug)]
pub struct Unpacked {
    /// The language folder its text is in: `english`.
    pub language: String,
    /// Its own `user.cfg`.
    pub cfg: Option<Vec<u8>>,
    /// Its files for `Data/Localization/<language>/`, by their path in it.
    pub files: Vec<(Vec<String>, Vec<u8>)>,
}

enum Entry {
    Cfg,
    Text { language: String, rest: Vec<String> },
    Other,
}

/// What a path in a pack is. Packs hold `USER.cfg` and `Data/...`, perhaps
/// under one top folder; nothing else is used.
fn classify(parts: &[String]) -> Entry {
    let is = |p: &String, name: &str| p.eq_ignore_ascii_case(name);
    if parts.len() <= 2 && parts.last().is_some_and(|p| is(p, "user.cfg")) {
        return Entry::Cfg;
    }
    for top in 0..=1 {
        if parts.len() > top + 3 && is(&parts[top], "data") && is(&parts[top + 1], "localization") {
            return Entry::Text { language: parts[top + 2].clone(), rest: parts[top + 3..].to_vec() };
        }
    }
    Entry::Other
}

/// Read a pack's zip. Only its `user.cfg` and its text are taken.
pub fn unpack(zip: &[u8]) -> Result<Unpacked> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip))
        .context("the StarStrings download is not a valid zip")?;
    let mut language: Option<String> = None;
    let mut cfg = None;
    let mut files = Vec::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let path = entry.enclosed_name().context("the StarStrings download contains an unsafe path")?;
        let parts: Vec<String> =
            path.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let kind = classify(&parts);
        if matches!(kind, Entry::Other) {
            continue;
        }
        let mut bytes = Vec::new();
        entry
            .take(MAX_UNPACKED - total + 1)
            .read_to_end(&mut bytes)
            .context("the StarStrings download is damaged")?;
        total += bytes.len() as u64;
        if total > MAX_UNPACKED {
            bail!("the StarStrings download is far bigger than a text pack");
        }
        match kind {
            Entry::Cfg => cfg = Some(bytes),
            Entry::Text { language: lang, rest } => {
                if lang.is_empty()
                    || !lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    bail!("the StarStrings download has a language folder named {lang:?}");
                }
                match &language {
                    Some(l) if !l.eq_ignore_ascii_case(&lang) => {
                        bail!("the StarStrings download holds more than one language ({l} and {lang})")
                    }
                    Some(_) => {}
                    None => language = Some(lang),
                }
                files.push((rest, bytes));
            }
            Entry::Other => unreachable!(),
        }
    }
    let has_text =
        files.iter().any(|(rest, _)| rest.last().is_some_and(|n| n.eq_ignore_ascii_case("global.ini")));
    let (Some(language), true) = (language, has_text) else {
        bail!("the StarStrings download has no global.ini in it");
    };
    Ok(Unpacked { language: language.to_ascii_lowercase(), cfg, files })
}

/// StarStrings as installed in one game version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The game version's folder, e.g. `.../StarCitizen/LIVE`.
    pub game_dir: PathBuf,
    pub pack: Pack,
    /// The pack's [`PackRelease::id`] and [`PackRelease::label`].
    pub id: String,
    pub label: String,
    /// When it was put there.
    pub installed: String,
    pub language: String,
    pub files: Vec<FileRecord>,
    /// What was done to `user.cfg`, to undo it on removal.
    pub cfg: LanguageChange,
}

/// A file put in the game's folder, to tell whether it is still ours.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileRecord {
    pub path: PathBuf,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub modified: Option<SystemTime>,
}

impl FileRecord {
    fn new(path: PathBuf, bytes: &[u8]) -> Self {
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        FileRecord { path, sha256: update::sha256_hex(bytes), size: bytes.len() as u64, modified }
    }

    /// Whether the file is there as it was written. Only read in full when
    /// its size or time has changed.
    fn unchanged(&self) -> Option<bool> {
        let meta = std::fs::metadata(&self.path).ok()?;
        if meta.len() != self.size {
            return Some(false);
        }
        if self.modified.is_some() && meta.modified().ok() == self.modified {
            return Some(true);
        }
        Some(std::fs::read(&self.path).is_ok_and(|b| update::sha256_hex(&b) == self.sha256))
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Records {
    #[serde(default)]
    installed: Vec<Record>,
}

fn records_file(data: &DataDir) -> PathBuf {
    data.root.join(RECORDS)
}

/// Every game version StarStrings is installed in.
pub fn records(data: &DataDir) -> Result<Vec<Record>> {
    let path = records_file(data);
    match std::fs::read(&path) {
        Ok(bytes) => Ok(serde_json::from_slice::<Records>(&bytes)
            .with_context(|| format!("{} could not be read", path.display()))?
            .installed),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(anyhow::Error::new(e).context(format!("could not read {}", path.display()))),
    }
}

fn save_records(data: &DataDir, installed: Vec<Record>) -> Result<()> {
    let json = serde_json::to_vec_pretty(&Records { installed })?;
    fsutil::write_atomic(&records_file(data), &json)
}

/// StarStrings in this game version, if it was installed from here.
pub fn record(data: &DataDir, channel: &Channel) -> Result<Option<Record>> {
    Ok(records(data)?.into_iter().find(|r| r.game_dir == channel.dir))
}

/// Whether an installed pack is still doing its job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    /// Its files are gone, perhaps removed by a game update or file check.
    Gone,
    /// Its files were replaced since, by another pack or by hand.
    Replaced,
    /// `user.cfg` no longer chooses its language: it chooses this one, or none.
    LanguageOff(Option<String>),
}

pub fn health(record: &Record) -> Health {
    let states: Vec<Option<bool>> = record.files.iter().map(FileRecord::unchanged).collect();
    if states.iter().any(Option::is_none) {
        return Health::Gone;
    }
    if states.contains(&Some(false)) {
        return Health::Replaced;
    }
    let cfg = std::fs::read(resolve(&record.game_dir, &["user.cfg"])).ok();
    match cfg.as_deref().and_then(user_cfg::language) {
        Some(l) if l.eq_ignore_ascii_case(&record.language) => Health::Good,
        other => Health::LanguageOff(other),
    }
}

/// What installing will do to `user.cfg`, before anything is downloaded.
pub fn cfg_plan(channel: &Channel) -> LanguageChange {
    match std::fs::read(channel.user_cfg()) {
        Ok(text) => user_cfg::set_language(&text, LANGUAGE).1,
        Err(_) => LanguageChange::Created,
    }
}

/// What an install did.
#[derive(Debug)]
pub struct Installed {
    pub record: Record,
    /// Where what it replaced was copied first, if it replaced anything.
    pub backup: Option<PathBuf>,
    /// Whether anything in the game's folder changed: a new pack can hold
    /// the same text as the one before.
    pub changed: bool,
    /// Whether `user.cfg` was changed this time; see the record's `cfg`
    /// for how.
    pub cfg_changed: bool,
}

/// Put a downloaded pack into a game version, or update the one there.
pub fn install(data: &DataDir, channel: &Channel, release: &PackRelease, zip: &[u8]) -> Result<Installed> {
    let pack = unpack(zip)?;
    let mut all = records(data)?;
    let before = all.iter().position(|r| r.game_dir == channel.dir).map(|i| all.remove(i));

    // Where each file goes, in whatever case the game's folders have.
    let base = resolve(&channel.dir, &["Data", "Localization", &pack.language]);
    let mut writes = Vec::new();
    let mut theirs = Vec::new();
    for (rest, bytes) in &pack.files {
        let parts: Vec<&str> = rest.iter().map(String::as_str).collect();
        let path = resolve(&base, &parts);
        match std::fs::read(&path) {
            Ok(now) if now == *bytes => continue,
            Ok(now) => {
                let sha = update::sha256_hex(&now);
                let ours = before.iter().flat_map(|r| &r.files).any(|f| f.path == path && f.sha256 == sha);
                if !ours {
                    theirs.push(path.clone());
                }
            }
            Err(_) => {}
        }
        writes.push((path, bytes));
    }

    let cfg_path = channel.user_cfg();
    let cfg_now = std::fs::read(&cfg_path).ok();
    let (cfg_new, change) = match &cfg_now {
        Some(text) => user_cfg::set_language(text, &pack.language),
        None => {
            let own = pack.cfg.clone().unwrap_or_default();
            (user_cfg::set_language(&own, &pack.language).0, LanguageChange::Created)
        }
    };
    let cfg_changes = cfg_now.as_deref() != Some(&cfg_new[..]);

    let backup = if !theirs.is_empty() || (cfg_changes && cfg_now.is_some()) {
        Some(backup::backup_channel_with(data, channel, NAME, &theirs)?)
    } else {
        None
    };
    let changed = !writes.is_empty() || cfg_changes;
    for (path, bytes) in &writes {
        fsutil::write_atomic(path, bytes)?;
    }
    if cfg_changes {
        fsutil::write_atomic(&cfg_path, &cfg_new)?;
    }

    // Files an older pack had and this one does not go, if still ours.
    let files: Vec<FileRecord> = pack
        .files
        .iter()
        .map(|(rest, bytes)| {
            let parts: Vec<&str> = rest.iter().map(String::as_str).collect();
            FileRecord::new(resolve(&base, &parts), bytes)
        })
        .collect();
    for old in before.iter().flat_map(|r| &r.files) {
        if !files.iter().any(|f| f.path == old.path) && old.unchanged() == Some(true) {
            let _ = std::fs::remove_file(&old.path);
        }
    }

    // On an update the language was set the first time: keep what that
    // found, so removing it still puts back what was there before.
    let cfg = match (change, &before) {
        (LanguageChange::Already, Some(b)) => b.cfg.clone(),
        (change, _) => change,
    };
    let record = Record {
        game_dir: channel.dir.clone(),
        pack: release.pack,
        id: release.id.clone(),
        label: release.label.clone(),
        installed: crate::now_string(),
        language: pack.language.clone(),
        files,
        cfg,
    };
    all.push(record.clone());
    save_records(data, all)?;
    Ok(Installed { record, backup, changed, cfg_changed: cfg_changes })
}

/// What removing did.
#[derive(Debug, Default)]
pub struct Removed {
    /// Files left in place because they were replaced since.
    pub kept: Vec<PathBuf>,
    /// The language `user.cfg` chooses again, if it chose another before.
    pub language: Option<String>,
    /// Whether the `user.cfg` StarStrings made was deleted.
    pub cfg_deleted: bool,
    pub backup: Option<PathBuf>,
}

/// Take StarStrings out of a game version and undo its `user.cfg` change.
pub fn remove(data: &DataDir, channel: &Channel) -> Result<Removed> {
    let mut all = records(data)?;
    let Some(i) = all.iter().position(|r| r.game_dir == channel.dir) else {
        bail!("{NAME} was not installed in {} from here", channel.name);
    };
    let record = all[i].clone();
    let mut out = Removed::default();

    let cfg_path = resolve(&record.game_dir, &["user.cfg"]);
    if let Ok(text) = std::fs::read(&cfg_path)
        && let Some(new) = user_cfg::undo_language(&text, &record.language, &record.cfg)
    {
        out.backup = Some(backup::backup_channel(data, channel, &format!("{NAME}-removed"))?);
        if record.cfg == LanguageChange::Created && user_cfg::is_empty(&new) {
            std::fs::remove_file(&cfg_path)
                .with_context(|| format!("could not delete {}", cfg_path.display()))?;
            out.cfg_deleted = true;
        } else {
            fsutil::write_atomic(&cfg_path, &new)?;
        }
        if let LanguageChange::Replaced { previous } = &record.cfg {
            out.language = Some(previous.clone());
        }
    }

    for file in &record.files {
        match file.unchanged() {
            Some(true) => {
                std::fs::remove_file(&file.path)
                    .with_context(|| format!("could not delete {}", file.path.display()))?;
                remove_empty_dirs(&file.path, &record.game_dir);
            }
            Some(false) => out.kept.push(file.path.clone()),
            None => {}
        }
    }
    all.remove(i);
    save_records(data, all)?;
    Ok(out)
}

/// Remove the folders above `file` that are left empty, up to `top`.
fn remove_empty_dirs(file: &Path, top: &Path) {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d == top || !d.starts_with(top) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const CFG: &[u8] = b"g_language = english";

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        out.into_inner()
    }

    fn pack(text: &[u8]) -> Vec<u8> {
        zip_of(&[("USER.cfg", CFG), ("Data/Localization/english/global.ini", text)])
    }

    fn release(id: &str) -> PackRelease {
        PackRelease {
            pack: Pack::Live,
            id: id.into(),
            label: format!("2026-12-19 ({id})"),
            page_url: String::new(),
            url: String::new(),
            size: None,
            sha256: None,
        }
    }

    /// How many entries in `dir` have this name, in any case. On Linux a
    /// `Data` can sit beside a `data`; on Windows they are one.
    fn named(dir: &Path, name: &str) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().eq_ignore_ascii_case(name))
            .count()
    }

    /// A game folder with a LIVE version in it, and a data folder.
    fn setup(name: &str) -> (PathBuf, Channel, DataDir) {
        let root = std::env::temp_dir().join(format!("sc-aio-strings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let live = root.join("StarCitizen").join("LIVE");
        std::fs::create_dir_all(live.join("Bin64")).unwrap();
        let channel = Channel { name: "LIVE".into(), dir: live };
        (root.clone(), channel, DataDir::at(root.join("data")))
    }

    #[test]
    fn reads_mrkrakens_release() {
        let json = r#"{"name":"SC LIVE Build (release-2026-12-19-5fedd3b)","tag_name":"latest",
            "html_url":"https://github.com/MrKraken/StarStrings/releases/tag/latest",
            "published_at":"2026-12-19T01:06:10Z","draft":false,"prerelease":false,
            "assets":[{"name":"StarStrings-LIVE.zip","size":2556231,
            "digest":"sha256:6c3571cb2f3583a68bc22008901cb8418024811400313f9b393b238bc3ca214a",
            "browser_download_url":"https://github.com/MrKraken/StarStrings/releases/download/latest/StarStrings-LIVE.zip"}]}"#;
        let r = read_release(json, Pack::Live).unwrap().unwrap();
        assert_eq!(r.label, "2026-12-19 (5fedd3b)");
        assert_eq!(r.id, "6c3571cb2f3583a68bc22008901cb8418024811400313f9b393b238bc3ca214a");
        assert_eq!(r.sha256.as_deref(), Some(r.id.as_str()));
        assert_eq!(r.size, Some(2556231));
        // The PTU's is a pre-release; that is still its pack.
        let ptu = json.replace("LIVE", "PTU").replace("\"prerelease\":false", "\"prerelease\":true");
        assert_eq!(read_release(&ptu, Pack::Ptu).unwrap().unwrap().label, "2026-12-19 (5fedd3b)");
        assert_eq!(label("Something else", Some("2026-12-20T00:00:00Z")), "2026-12-20");
        let none = r#"{"html_url":"x","assets":[{"name":"notes.txt","browser_download_url":"y"}]}"#;
        assert_eq!(read_release(none, Pack::Live).unwrap(), None);
        assert_eq!(Pack::for_channel("live"), Some(Pack::Live));
        assert_eq!(Pack::for_channel("EPTU"), Some(Pack::Ptu));
        assert_eq!(Pack::for_channel("TECH-PREVIEW"), None);
    }

    #[test]
    fn unpacks_only_the_text_and_its_cfg() {
        let zip = zip_of(&[
            ("USER.cfg", CFG),
            ("readme.md", b"hi"),
            ("Data/Localization/english/global.ini", b"\xef\xbb\xbfa=b\n"),
            ("Data/Objects/other.xml", b"no"),
        ]);
        let u = unpack(&zip).unwrap();
        assert_eq!(u.language, "english");
        assert_eq!(u.cfg.as_deref(), Some(CFG));
        assert_eq!(u.files, vec![(vec!["global.ini".to_string()], b"\xef\xbb\xbfa=b\n".to_vec())]);
        // Under one top folder too.
        let u = unpack(&zip_of(&[("StarStrings/Data/Localization/English/global.ini", b"x")])).unwrap();
        assert_eq!((u.language.as_str(), u.cfg), ("english", None));
        assert!(unpack(&zip_of(&[("USER.cfg", CFG)])).is_err(), "no text");
        assert!(unpack(b"not a zip").is_err());
    }

    #[test]
    fn installs_updates_and_removes_with_no_user_cfg() {
        let (root, ch, data) = setup("fresh");
        let out = install(&data, &ch, &release("a"), &pack(b"one")).unwrap();
        let ini = ch.dir.join("Data/Localization/english/global.ini");
        assert_eq!(std::fs::read(&ini).unwrap(), b"one");
        // No user.cfg: MrKraken's own goes in.
        assert_eq!(std::fs::read(ch.dir.join("user.cfg")).unwrap(), CFG);
        assert_eq!(out.record.cfg, LanguageChange::Created);
        assert!(out.backup.is_none() && out.changed && out.cfg_changed);
        assert_eq!(health(&out.record), Health::Good);
        assert_eq!(record(&data, &ch).unwrap(), Some(out.record.clone()));

        // A newer pack: the text is replaced, user.cfg left alone.
        let out = install(&data, &ch, &release("b"), &pack(b"two")).unwrap();
        assert_eq!(std::fs::read(&ini).unwrap(), b"two");
        assert_eq!((out.record.id.as_str(), out.backup.is_none()), ("b", true));
        assert_eq!(out.record.cfg, LanguageChange::Created, "what the first install found is kept");
        assert!(!out.cfg_changed);
        let again = install(&data, &ch, &release("c"), &pack(b"two")).unwrap();
        assert!(!again.changed, "the same text again changes nothing");
        assert_eq!(records(&data).unwrap().len(), 1);

        let removed = remove(&data, &ch).unwrap();
        assert!(removed.cfg_deleted && removed.kept.is_empty());
        assert!(!ch.dir.join("user.cfg").exists());
        assert!(!ch.dir.join("Data").exists(), "the folders it made go too");
        assert_eq!(record(&data, &ch).unwrap(), None);
        assert!(remove(&data, &ch).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn another_language_is_switched_and_put_back() {
        let (root, ch, data) = setup("german");
        let cfg =
            b"r_DisplayInfo = 0\r\ng_language = german\r\nserver.game.telemetry.passphrase = Secret\r\n";
        std::fs::write(ch.dir.join("user.cfg"), cfg).unwrap();
        // The game's own folder is spelled in lower case here.
        std::fs::create_dir_all(ch.dir.join("data/Localization/german")).unwrap();
        std::fs::write(ch.dir.join("data/Localization/german/global.ini"), b"deutsch").unwrap();

        assert_eq!(cfg_plan(&ch), LanguageChange::Replaced { previous: "german".into() });
        let out = install(&data, &ch, &release("a"), &pack(b"one")).unwrap();
        assert_eq!(
            std::fs::read(ch.dir.join("user.cfg")).unwrap(),
            b"r_DisplayInfo = 0\r\ng_language = english\r\nserver.game.telemetry.passphrase = Secret\r\n"
        );
        assert_eq!(std::fs::read(ch.dir.join("data/Localization/english/global.ini")).unwrap(), b"one");
        assert_eq!(named(&ch.dir, "data"), 1, "no second Data folder beside data");
        let backup = out.backup.expect("user.cfg changed, so it was backed up");
        assert_eq!(std::fs::read(backup.join("user.cfg")).unwrap(), cfg);

        // Choosing German again by hand is noticed.
        std::fs::write(ch.dir.join("user.cfg"), cfg).unwrap();
        assert_eq!(health(&out.record), Health::LanguageOff(Some("german".into())));
        let out = install(&data, &ch, &release("a"), &pack(b"one")).unwrap();
        assert_eq!(health(&out.record), Health::Good);

        let removed = remove(&data, &ch).unwrap();
        assert_eq!(removed.language.as_deref(), Some("german"));
        assert_eq!(std::fs::read(ch.dir.join("user.cfg")).unwrap(), cfg);
        assert!(!ch.dir.join("data/Localization/english").exists());
        assert!(ch.dir.join("data/Localization/german/global.ini").exists(), "German text untouched");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_line_is_added_and_another_pack_is_backed_up() {
        let (root, ch, data) = setup("added");
        std::fs::write(ch.dir.join("USER.cfg"), b"sys_maxfps = 144\n").unwrap();
        let ini = ch.dir.join("Data/Localization/english/global.ini");
        std::fs::create_dir_all(ini.parent().unwrap()).unwrap();
        std::fs::write(&ini, b"someone else's pack").unwrap();

        let out = install(&data, &ch, &release("a"), &pack(b"one")).unwrap();
        // No second user.cfg beside USER.cfg.
        assert_eq!(
            std::fs::read(ch.dir.join("USER.cfg")).unwrap(),
            b"sys_maxfps = 144\ng_language = english\n"
        );
        assert_eq!(named(&ch.dir, "user.cfg"), 1);
        assert_eq!(out.record.cfg, LanguageChange::Added);
        let backup = out.backup.unwrap();
        assert_eq!(std::fs::read(backup.join("global.ini")).unwrap(), b"someone else's pack");

        // Replaced since: noticed, and left alone on removal.
        std::fs::write(&ini, b"merged by hand").unwrap();
        assert_eq!(health(&out.record), Health::Replaced);
        let removed = remove(&data, &ch).unwrap();
        assert_eq!(removed.kept, vec![ini.clone()]);
        assert_eq!(std::fs::read(&ini).unwrap(), b"merged by hand");
        assert_eq!(std::fs::read(ch.dir.join("USER.cfg")).unwrap(), b"sys_maxfps = 144\n");

        // Gone, as after a game update.
        let out = install(&data, &ch, &release("a"), &pack(b"one")).unwrap();
        std::fs::remove_file(&ini).unwrap();
        assert_eq!(health(&out.record), Health::Gone);
        let _ = std::fs::remove_dir_all(root);
    }
}
