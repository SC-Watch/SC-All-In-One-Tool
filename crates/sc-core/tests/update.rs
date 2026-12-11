//! Updating in place: unpacking a package, swapping files with rollback,
//! keeping the user's data, and the download path against a local stand-in
//! for GitHub.

use sc_core::update;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

fn exe() -> &'static str {
    update::program_names()[0]
}

/// A release package like scripts/package.sh makes, as .tar.gz.
fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for (name, data) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(if name.ends_with(exe()) { 0o755 } else { 0o644 });
        h.set_cksum();
        tar.append_data(&mut h, format!("sc-aio/{name}"), *data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (name, data) in files {
        z.start_file(format!("sc-aio/{name}"), opts).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// An installed portable folder, version "old".
fn installed(dir: &Path) {
    std::fs::create_dir_all(dir.join("data/profiles/Mine")).unwrap();
    std::fs::write(dir.join(exe()), "old program").unwrap();
    std::fs::write(dir.join("README.md"), "old readme").unwrap();
    std::fs::write(dir.join("data/settings.toml"), "mine").unwrap();
    std::fs::write(dir.join("data/profiles/Mine/profile.toml"), "mine").unwrap();
}

fn new_files() -> Vec<(&'static str, &'static [u8])> {
    vec![
        (exe(), b"new program"),
        ("sc-aio-cli", b"new cli"),
        ("README.md", b"new readme"),
        ("licenses/third-party.html", b"licences"),
        ("portable.txt", b"portable"),
        ("data/settings.toml", b"would overwrite yours"),
    ]
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn updates_in_place_and_keeps_the_users_data() {
    for (name, pkg) in [("a.tar.gz", tar_gz(&new_files())), ("a.zip", zip(&new_files()))] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sc-aio");
        installed(&dir);
        let staging = dir.join(".sc-aio-update");
        let files = update::stage(&pkg, name, &staging).unwrap();
        assert_eq!(files.len(), 4, "{name}: portable.txt and data/ are left out");
        update::apply(&dir, &staging, &files).unwrap();

        assert_eq!(read(dir.join(exe())), "new program", "{name}");
        assert_eq!(read(dir.join("licenses/third-party.html")), "licences");
        assert_eq!(read(dir.join("data/settings.toml")), "mine", "{name}: data untouched");
        assert_eq!(read(dir.join("data/profiles/Mine/profile.toml")), "mine");
        assert!(!dir.join("portable.txt").exists(), "{name}: not added back if the user removed it");
        assert!(!staging.exists());
        // The old files wait beside the new ones until the next start.
        assert_eq!(read(dir.join(format!("{}.sc-aio-old", exe()))), "old program");
        update::clean_up(&dir);
        assert!(!dir.join(format!("{}.sc-aio-old", exe())).exists());
        assert!(dir.join("data/settings.toml").exists());
    }
}

#[cfg(unix)]
#[test]
fn programs_stay_runnable() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let staging = tmp.path().join("s");
    update::stage(&tar_gz(&new_files()), "a.tar.gz", &staging).unwrap();
    let mode = std::fs::metadata(staging.join(exe())).unwrap().permissions().mode();
    assert_eq!(mode & 0o111, 0o111);
}

#[test]
fn a_failed_swap_puts_everything_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("sc-aio");
    installed(&dir);
    let staging = dir.join(".sc-aio-update");
    let mut files = update::stage(&tar_gz(&new_files()), "a.tar.gz", &staging).unwrap();
    // A file that is not in the staging folder makes the swap fail half-way.
    files.push(PathBuf::from("missing.bin"));
    assert!(update::apply(&dir, &staging, &files).is_err());
    assert_eq!(read(dir.join(exe())), "old program");
    assert_eq!(read(dir.join("README.md")), "old readme");
    assert!(!dir.join("sc-aio-cli").exists(), "files new in this version are removed again");
}

#[test]
fn refuses_packages_without_the_program() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = tar_gz(&[("README.md", b"x")]);
    assert!(update::stage(&pkg, "a.tar.gz", &tmp.path().join("s")).is_err());
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn checks_downloads_against_their_checksums() {
    let pkg_name = format!("sc-aio-99.0.0-{}", update::package_suffix());
    let pkg = tar_gz(&new_files());
    let good_sums = format!("{}  {pkg_name}\n", sha256(&pkg));
    let bad_sums = format!("{}  {pkg_name}\n", sha256(b"something else"));
    let latest = |base: &str, sums: &str| {
        format!(
            r#"{{"tag_name":"v99.0.0","html_url":"{base}/page","body":"New.","assets":[
                {{"name":"{pkg_name}","browser_download_url":"{base}/pkg"}},
                {{"name":"sha256sums.txt","browser_download_url":"{base}/{sums}"}}]}}"#
        )
    };
    let files = |base: &str, sums_path: &str| {
        vec![
            ("/latest".to_string(), latest(base, sums_path).into_bytes()),
            ("/pkg".to_string(), pkg.clone()),
            ("/good".to_string(), good_sums.clone().into_bytes()),
            ("/bad".to_string(), bad_sums.clone().into_bytes()),
        ]
    };
    // One stand-in whose release lists the right checksum, one the wrong one.
    let server_good = serve_with(|b| files(b, "good"));
    let server_bad = serve_with(|b| files(b, "bad"));

    // SAFETY: tests in this file do not read the variable concurrently.
    unsafe { std::env::set_var("SC_AIO_UPDATE_URL", format!("{server_good}/latest")) };
    let release = update::check().unwrap().expect("99.0.0 is newer");
    assert_eq!(release.version.to_string(), "99.0.0");
    let mut seen = 0;
    let bytes = update::download(&release, |done, _| seen = done).unwrap();
    assert_eq!(bytes, pkg);
    assert_eq!(seen, pkg.len() as u64);

    unsafe { std::env::set_var("SC_AIO_UPDATE_URL", format!("{server_bad}/latest")) };
    let release = update::check().unwrap().unwrap();
    let err = update::download(&release, |_, _| {}).unwrap_err();
    assert!(format!("{err:#}").contains("checksum"), "{err:#}");
    // A repository with no published release answers 404: nothing to do.
    unsafe { std::env::set_var("SC_AIO_UPDATE_URL", format!("{server_good}/no-such-release")) };
    assert_eq!(update::check().unwrap(), None);
    unsafe { std::env::remove_var("SC_AIO_UPDATE_URL") };
}

/// A one-thread stand-in for GitHub serving fixed files over HTTP; their
/// contents may mention the server's own address.
fn serve_with(make: impl FnOnce(&str) -> Vec<(String, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let files = make(&base);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
            }
            let mut stream = stream;
            let (status, body) = match files.iter().find(|(p, _)| *p == path) {
                Some((_, body)) => ("200 OK", body.as_slice()),
                None => ("404 Not Found", &b""[..]),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(body);
        }
    });
    base
}
