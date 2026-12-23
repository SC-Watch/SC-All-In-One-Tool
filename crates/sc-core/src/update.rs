//! Updating the program in place from GitHub releases.
//!
//! The app asks GitHub for the newest published release. If it is newer, the
//! package for this system is downloaded, checked against its sha256 (the one
//! GitHub records for each release file, or the release's `sha256sums.txt`),
//! unpacked into a staging folder next to the program, and swapped in file
//! by file. Each file being replaced is first renamed aside
//! (`<name>.sc-aio-old`), which Windows allows even for a running program;
//! if anything fails, everything is put back. The `data` folder and
//! `portable.txt` are never touched, so settings, profiles and the user's
//! choice of where data lives survive. Left-over old files are removed the
//! next time the program starts.
//!
//! The same steps install and update the modules (see [`crate::modules`]),
//! each from its own project's releases.

use anyhow::{Context, Result, bail};
use semver::Version;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const REPO: &str = "SC-Watch/SC-All-In-One-Tool";
const CHECKSUMS: &str = "sha256sums.txt";
const STAGING: &str = ".sc-aio-update";
const OLD_SUFFIX: &str = ".sc-aio-old";
/// Set to a URL serving a GitHub-style "latest release" JSON, for testing.
const URL_OVERRIDE: &str = "SC_AIO_UPDATE_URL";
/// The same for the modules: `{repo}` in it is replaced by the module's
/// repository, e.g. `http://127.0.0.1:8000/{repo}/latest.json`.
pub(crate) const MODULE_URL_OVERRIDE: &str = "SC_AIO_MODULE_URL";
/// The packages are 10 to 70 MB; anything far bigger is not ours.
const MAX_DOWNLOAD: u64 = 300 * 1024 * 1024;

pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("the crate version is valid")
}

/// The package for this system, by the end of its file name.
pub fn package_suffix() -> &'static str {
    if cfg!(windows) { "windows-x86_64.zip" } else { "linux-x86_64.tar.gz" }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// The GitHub repository it comes from, `owner/name`.
    pub repo: String,
    pub version: Version,
    pub tag: String,
    /// The release page, with the notes on what changed.
    pub page_url: String,
    pub notes: String,
    pub package_name: String,
    pub package_url: String,
    pub package_size: Option<u64>,
    /// The package's sha256 as GitHub recorded it on upload, when it gives one.
    pub package_sha256: Option<String>,
    pub checksums_url: Option<String>,
}

#[derive(serde::Deserialize)]
struct ApiRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(serde::Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
    /// `sha256:<hex>` on releases made since mid 2025.
    #[serde(default)]
    digest: Option<String>,
}

fn agent() -> ureq::Agent {
    // ring rather than rustls' newer default (aws-lc), which needs extra build
    // tools on Windows. ring has no post-quantum key exchange, hence the
    // deprecation; classical TLS is fine for downloading public packages
    // that are checked against their checksums anyway.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(provider).build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(format!("SC-All-In-One/{}", current_version()))
        .build()
        .new_agent()
}

fn api_url() -> String {
    std::env::var(URL_OVERRIDE)
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{REPO}/releases/latest"))
}

/// Whether a test server stands in for GitHub.
fn testing() -> bool {
    [URL_OVERRIDE, MODULE_URL_OVERRIDE, crate::starstrings::URL_OVERRIDE]
        .iter()
        .any(|v| std::env::var_os(v).is_some())
}

/// Only download from the repository's own releases (or from the test server
/// when the URL is overridden).
fn allowed_download(url: &str, repo: &str) -> bool {
    testing()
        || url
            .to_ascii_lowercase()
            .starts_with(&format!("https://github.com/{}/releases/download/", repo.to_ascii_lowercase()))
}

/// The hex of a `sha256:<hex>` digest.
pub(crate) fn sha256_digest(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?.trim();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// Read GitHub's answer about a repository's latest release. `None` when it
/// is not a published release or has no package for this system.
pub(crate) fn read_release(json: &str, repo: &str) -> Result<Option<Release>> {
    let r: ApiRelease = serde_json::from_str(json).context("GitHub's answer could not be read")?;
    if r.draft || r.prerelease {
        return Ok(None);
    }
    let Ok(version) = Version::parse(r.tag_name.trim_start_matches('v')) else {
        return Ok(None);
    };
    let Some(package) = r.assets.iter().find(|a| a.name.ends_with(package_suffix())) else {
        return Ok(None);
    };
    Ok(Some(Release {
        repo: repo.to_string(),
        version,
        tag: r.tag_name.clone(),
        page_url: r.html_url.clone(),
        notes: r.body.unwrap_or_default().trim().to_string(),
        package_name: package.name.clone(),
        package_url: package.browser_download_url.clone(),
        package_size: package.size,
        package_sha256: package.digest.as_deref().and_then(sha256_digest),
        checksums_url: r.assets.iter().find(|a| a.name == CHECKSUMS).map(|a| a.browser_download_url.clone()),
    }))
}

/// Read GitHub's answer. `None` when it is not newer than `current`, or has
/// no package for this system.
#[cfg(test)]
fn parse_release(json: &str, current: &Version) -> Result<Option<Release>> {
    Ok(read_release(json, REPO)?.filter(|r| r.version > *current))
}

/// The latest published release at `url` (GitHub's `releases/latest` for
/// `repo`). `None` when the project has published none yet.
pub(crate) fn latest_release(url: &str, repo: &str) -> Result<Option<Release>> {
    match get_api(url)? {
        Some(json) => read_release(&json, repo),
        None => Ok(None),
    }
}

/// GitHub's answer at `url`, or `None` when there is no such release.
pub(crate) fn get_api(url: &str) -> Result<Option<String>> {
    let mut resp = match agent().get(url).header("Accept", "application/vnd.github+json").call() {
        Ok(r) => r,
        // No published release yet: nothing to install or update to.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(ureq::Error::StatusCode(403 | 429)) => bail!(
            "GitHub refused to answer, which it does after many checks in an hour from one address; try again later"
        ),
        Err(e) => return Err(anyhow::Error::new(e).context("could not reach GitHub to check for updates")),
    };
    let json = resp.body_mut().read_to_string().context("GitHub's answer was cut short")?;
    Ok(Some(json))
}

/// Ask GitHub whether there is a newer release.
pub fn check() -> Result<Option<Release>> {
    Ok(latest_release(&api_url(), REPO)?.filter(|r| r.version > current_version()))
}

/// The folder the program is in, if it can update itself there.
pub fn install_dir() -> Result<PathBuf> {
    if std::env::var_os("APPIMAGE").is_some() {
        bail!("this is an AppImage: download the new AppImage from the release page instead");
    }
    let exe = std::env::current_exe().context("could not find the program's own file")?;
    let exe = exe.canonicalize().unwrap_or(exe);
    exe.parent().map(Path::to_path_buf).context("the program's folder could not be found")
}

/// The names the main programs have in the release folder.
pub fn program_names() -> [&'static str; 2] {
    if cfg!(windows) { ["sc-aio.exe", "sc-aio-cli.exe"] } else { ["sc-aio", "sc-aio-cli"] }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The checksum listed for `file` in a `sha256sums.txt`.
fn listed_checksum(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.trim().split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file).then(|| hash.to_ascii_lowercase())
    })
}

pub(crate) fn get_bytes(
    url: &str,
    repo: &str,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Vec<u8>> {
    if !allowed_download(url, repo) {
        bail!("refusing to download from an unexpected address: {url}");
    }
    let resp = agent().get(url).call().with_context(|| format!("could not download {url}"))?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    let mut reader = resp.into_body().into_with_config().limit(MAX_DOWNLOAD).reader();
    let mut out = Vec::with_capacity(total.unwrap_or(0).min(MAX_DOWNLOAD) as usize);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).context("the download was cut short")?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        progress(out.len() as u64, total);
    }
    Ok(out)
}

/// Download the package and check it against its sha256: GitHub's own record
/// of it, else the release's checksum file.
pub fn download(release: &Release, progress: impl FnMut(u64, Option<u64>)) -> Result<Vec<u8>> {
    let expected = match &release.package_sha256 {
        Some(hash) => hash.clone(),
        None => {
            let sums_url = release
                .checksums_url
                .as_deref()
                .context("this release has no checksums, so the download could not be checked")?;
            let sums = String::from_utf8(get_bytes(sums_url, &release.repo, |_, _| {})?)
                .context("the checksum file is not text")?;
            listed_checksum(&sums, &release.package_name)
                .with_context(|| format!("the checksum file does not list {}", release.package_name))?
        }
    };
    let bytes = get_bytes(&release.package_url, &release.repo, progress)?;
    if sha256_hex(&bytes) != expected {
        bail!("the download did not match its checksum, so it was not used; try again");
    }
    Ok(bytes)
}

/// What unpacking a package may change in the folder it goes into.
#[derive(Clone, Copy, Debug)]
pub struct StageRules<'a> {
    /// The program the package must hold.
    pub program: &'a str,
    /// Leave `portable.txt` out: an update keeps the user's choice of where
    /// data lives. A first install takes the package's.
    pub keep_portable_choice: bool,
}

/// Where a file in the package goes, relative to the program folder, or
/// `None` to leave it out. Packages hold one top folder (`sc-aio/`); paths
/// that would leave the program folder are refused.
fn target_path(entry: &Path, keep_portable_choice: bool) -> Result<Option<PathBuf>> {
    let mut parts = Vec::new();
    for c in entry.components() {
        match c {
            Component::Normal(p) => parts.push(p.to_owned()),
            Component::CurDir => {}
            _ => bail!("the package contains an unsafe path: {}", entry.display()),
        }
    }
    if parts.len() < 2 {
        return Ok(None); // the top folder itself
    }
    let rel: PathBuf = parts[1..].iter().collect();
    // The user's data and their choice of where it lives are not ours to change.
    let first = parts[1].to_string_lossy().to_ascii_lowercase();
    if first == "data" || (keep_portable_choice && parts.len() == 2 && first == crate::data::PORTABLE_MARKER)
    {
        return Ok(None);
    }
    Ok(Some(rel))
}

/// Unpack a downloaded package of this program into a fresh staging folder;
/// returns the files, relative to it.
pub fn stage(package: &[u8], package_name: &str, staging: &Path) -> Result<Vec<PathBuf>> {
    let rules = StageRules { program: program_names()[0], keep_portable_choice: true };
    stage_with(package, package_name, staging, rules)
}

/// Unpack any package into a fresh staging folder by `rules`; returns the
/// files, relative to it.
pub fn stage_with(
    package: &[u8],
    package_name: &str,
    staging: &Path,
    rules: StageRules,
) -> Result<Vec<PathBuf>> {
    if staging.exists() {
        std::fs::remove_dir_all(staging).with_context(|| format!("could not clear {}", staging.display()))?;
    }
    std::fs::create_dir_all(staging).with_context(|| format!("could not create {}", staging.display()))?;
    let mut files = Vec::new();
    let mut write = |rel: PathBuf, data: &mut dyn Read, mode: Option<u32>| -> Result<()> {
        let dest = staging.join(&rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut f =
            std::fs::File::create(&dest).with_context(|| format!("could not write {}", dest.display()))?;
        std::io::copy(data, &mut f)?;
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(mode & 0o777))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        files.push(rel);
        Ok(())
    };
    if package_name.ends_with(".zip") {
        let mut zip =
            zip::ZipArchive::new(std::io::Cursor::new(package)).context("the package is not a valid zip")?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.enclosed_name().context("the package contains an unsafe path")?;
            if let Some(rel) = target_path(&name, rules.keep_portable_choice)? {
                let mode = entry.unix_mode();
                write(rel, &mut entry, mode)?;
            }
        }
    } else {
        let gz = flate2::read::GzDecoder::new(package);
        let mut archive = tar::Archive::new(gz);
        for entry in archive.entries().context("the package is not a valid tar.gz")? {
            let mut entry = entry?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let path = entry.path()?.into_owned();
            if let Some(rel) = target_path(&path, rules.keep_portable_choice)? {
                let mode = entry.header().mode().ok();
                write(rel, &mut entry, mode)?;
            }
        }
    }
    if !files.iter().any(|f| f.as_os_str() == rules.program) {
        bail!("the package does not contain {}", rules.program);
    }
    Ok(files)
}

fn old_name(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(OLD_SUFFIX);
    PathBuf::from(s)
}

/// Move the staged files into the program folder. Each existing file is
/// renamed aside first; if any step fails, every change is undone.
pub fn apply(install: &Path, staging: &Path, files: &[PathBuf]) -> Result<()> {
    let mut done: Vec<(PathBuf, bool)> = Vec::new(); // (destination, had an old file)
    let result = (|| -> Result<()> {
        for rel in files {
            let dest = install.join(rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let old = old_name(&dest);
            let _ = std::fs::remove_file(&old);
            let had_old = dest.exists();
            if had_old {
                std::fs::rename(&dest, &old)
                    .with_context(|| format!("could not move {} aside", dest.display()))?;
            }
            done.push((dest.clone(), had_old));
            std::fs::rename(staging.join(rel), &dest)
                .with_context(|| format!("could not put the new {} in place", rel.display()))?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        for (dest, had_old) in done.into_iter().rev() {
            let _ = std::fs::remove_file(&dest);
            if had_old {
                let _ = std::fs::rename(old_name(&dest), &dest);
            }
        }
        return Err(e.context("the update was undone; the current version is unchanged"));
    }
    let _ = std::fs::remove_dir_all(staging);
    Ok(())
}

/// Download, check and install `release` into the program's folder.
pub fn install(release: &Release, progress: impl FnMut(u64, Option<u64>)) -> Result<PathBuf> {
    let dir = install_dir()?;
    let bytes = download(release, progress)?;
    let staging = dir.join(STAGING);
    let files = stage(&bytes, &release.package_name, &staging).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&staging);
    })?;
    apply(&dir, &staging, &files)?;
    Ok(dir)
}

/// Remove what an earlier update left behind. Old program files may still be
/// in use for a moment after a restart, so this is best effort.
pub fn clean_up(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir.join(STAGING));
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n != "data") {
                    stack.push(p);
                }
            } else if p.to_string_lossy().ends_with(OLD_SUFFIX) {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

/// Start the (new) program again with the same arguments.
pub fn relaunch(dir: &Path) -> Result<()> {
    let exe = dir.join(program_names()[0]);
    std::process::Command::new(&exe)
        .args(std::env::args_os().skip(1))
        .spawn()
        .with_context(|| format!("could not start {}", exe.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api_json(tag: &str, assets: &[&str]) -> String {
        let assets: Vec<String> = assets
            .iter()
            .map(|n| format!(r#"{{"name":"{n}","size":10,"browser_download_url":"https://github.com/{REPO}/releases/download/{tag}/{n}"}}"#))
            .collect();
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://github.com/{REPO}/releases/tag/{tag}","body":"Fixes.","draft":false,"prerelease":false,"assets":[{}]}}"#,
            assets.join(",")
        )
    }

    #[test]
    fn newer_releases_are_offered() {
        let v = |s: &str| Version::parse(s).unwrap();
        let pkg = format!("sc-aio-0.2.0-{}", package_suffix());
        let json = api_json("v0.2.0", &[&pkg, CHECKSUMS]);
        let r = parse_release(&json, &v("0.1.0")).unwrap().unwrap();
        assert_eq!(r.version, v("0.2.0"));
        assert_eq!(r.package_name, pkg);
        assert!(r.checksums_url.is_some());
        assert_eq!(parse_release(&json, &v("0.2.0")).unwrap(), None, "same version");
        assert_eq!(parse_release(&json, &v("0.3.0")).unwrap(), None, "older");
        let other = api_json("v0.2.0", &["sc-aio-0.2.0-macos.zip"]);
        assert_eq!(parse_release(&other, &v("0.1.0")).unwrap(), None, "nothing for this system");
    }

    #[test]
    fn checksums_are_read() {
        let sums = "ABC123  sc-aio-0.2.0-windows-x86_64.zip\n0f0f *sc-aio-0.2.0-linux-x86_64.tar.gz\n";
        assert_eq!(listed_checksum(sums, "sc-aio-0.2.0-windows-x86_64.zip").as_deref(), Some("abc123"));
        assert_eq!(listed_checksum(sums, "sc-aio-0.2.0-linux-x86_64.tar.gz").as_deref(), Some("0f0f"));
        assert_eq!(listed_checksum(sums, "other"), None);
    }

    #[test]
    fn package_paths() {
        let t = |s: &str| {
            target_path(Path::new(s), true).map(|o| o.map(|p| p.to_string_lossy().replace('\\', "/")))
        };
        assert_eq!(t("sc-aio/sc-aio").unwrap().as_deref(), Some("sc-aio"));
        assert_eq!(
            t("sc-aio/licenses/third-party.html").unwrap().as_deref(),
            Some("licenses/third-party.html")
        );
        assert_eq!(t("sc-aio/portable.txt").unwrap(), None, "the user's choice is kept");
        assert_eq!(t("sc-aio/data/settings.toml").unwrap(), None, "the user's data is kept");
        assert_eq!(t("sc-aio").unwrap(), None);
        assert!(t("sc-aio/../evil").is_err());
        assert!(t("/etc/passwd").is_err());
        let first = target_path(Path::new("sc-watch/portable.txt"), false).unwrap();
        assert_eq!(first.as_deref(), Some(Path::new("portable.txt")), "a first install takes the package's");
        assert_eq!(target_path(Path::new("sc-watch/data/x"), false).unwrap(), None);
    }

    #[test]
    fn github_digests_are_used() {
        let json = format!(
            r#"{{"tag_name":"v0.4.0","html_url":"h","draft":false,"prerelease":false,"assets":[
            {{"name":"sc-watch-0.4.0-{}","size":66674204,"browser_download_url":"https://github.com/SC-Watch/sc-watch-tool/releases/download/v0.4.0/x",
              "digest":"sha256:8C93739081A3C0A2AFF42AB7A9AF68B4A1AE353C4D5EBB6A4053586696BB04A8"}}]}}"#,
            package_suffix()
        );
        let r = read_release(&json, "SC-Watch/sc-watch-tool").unwrap().unwrap();
        assert_eq!(r.version, Version::new(0, 4, 0));
        assert_eq!(r.package_size, Some(66674204));
        assert_eq!(
            r.package_sha256.as_deref(),
            Some("8c93739081a3c0a2aff42ab7a9af68b4a1ae353c4d5ebb6a4053586696bb04a8")
        );
        assert_eq!(sha256_digest("sha512:00"), None);
        assert_eq!(sha256_digest("sha256:abc"), None, "too short");
    }

    #[test]
    fn downloads_only_from_the_repository() {
        if testing() {
            return;
        }
        let r = "SC-Watch/sc-watch-tool";
        assert!(allowed_download("https://github.com/SC-Watch/sc-watch-tool/releases/download/v1/a.zip", r));
        assert!(allowed_download("https://github.com/sc-watch/SC-WATCH-TOOL/releases/download/v1/a.zip", r));
        assert!(!allowed_download("https://github.com/SC-Watch/other/releases/download/v1/a.zip", r));
        assert!(!allowed_download(
            "https://example.com/SC-Watch/sc-watch-tool/releases/download/v1/a.zip",
            r
        ));
    }
}
