//! Modules: installing one into its own folder from its release package,
//! updating it without touching its data, removing it, and bringing over
//! another copy's data.

use sc_core::modules::{ModuleId, Modules};
use std::io::Write;
use std::path::Path;

fn exe(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.exe") } else { stem.to_string() }
}

/// A package like SC Watch's release workflow makes: one `sc-watch/` folder.
fn package(top: &str, files: &[(&str, &[u8])]) -> (Vec<u8>, String) {
    if cfg!(windows) {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            z.start_file(format!("{top}/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        (z.finish().unwrap().into_inner(), format!("{top}-0.4.0-windows-x86_64.zip"))
    } else {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut tar = tar::Builder::new(gz);
        for (name, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            tar.append_data(&mut h, format!("{top}/{name}"), *data).unwrap();
        }
        (tar.into_inner().unwrap().finish().unwrap(), format!("{top}-0.4.0-linux-x86_64.tar.gz"))
    }
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn install_update_and_remove_keep_the_data() {
    let tmp = tempfile::tempdir().unwrap();
    let modules = Modules::at(tmp.path().join("modules"));
    let id = ModuleId::ScWatch;
    let dir = modules.dir(id);
    assert_eq!(dir, tmp.path().join("modules/sc-watch"));
    assert!(modules.installed(id).is_none());

    let prog = exe("sc-watch");
    let (pkg, name) = package(
        "sc-watch",
        &[
            (&prog, b"v1"),
            ("README.txt", b"readme 1"),
            ("starter_list.json", b"[]"),
            ("portable.txt", b"keep data beside"),
            ("data/sc-watch.db", b"would overwrite yours"),
        ],
    );
    let first = modules.install_package(id, &pkg, &name, "v0.4.0").unwrap();
    assert_eq!(first.tag, "v0.4.0");
    assert_eq!(read(dir.join(&prog)), "v1");
    assert!(dir.join("portable.txt").exists(), "a first install takes the package's choice");
    assert!(!dir.join("data").exists(), "a package never brings data");
    assert_eq!(modules.data_dir(id), dir.join("data"));
    let installed = modules.installed(id).unwrap();
    assert_eq!(installed.tag, "v0.4.0");
    assert!(installed.files.contains(&"README.txt".to_string()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join(&prog)).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "the program can be run");
    }

    assert!(
        !installed.files.contains(&"portable.txt".to_string()),
        "the user's choice is not a program file"
    );

    // An update keeps portable.txt, so the data stays beside the program.
    let (pkg, name) = package("sc-watch", &[(&prog, b"v1.1"), ("README.txt", b"r"), ("portable.txt", b"x")]);
    std::fs::write(dir.join("portable.txt"), "mine").unwrap();
    modules.install_package(id, &pkg, &name, "v0.4.1").unwrap();
    assert_eq!(read(dir.join("portable.txt")), "mine");
    let (pkg, name) = package("sc-watch", &[(&prog, b"v1.2"), ("README.txt", b"r")]);
    modules.install_package(id, &pkg, &name, "v0.4.2").unwrap();
    assert_eq!(read(dir.join("portable.txt")), "mine", "not removed when a package leaves it out");
    assert_eq!(modules.data_dir(id), dir.join("data"));

    // The module's own data, and the user's choice to keep it elsewhere.
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/sc-watch.db"), "mine").unwrap();
    std::fs::remove_file(dir.join("portable.txt")).unwrap();

    let (pkg, name) = package(
        "sc-watch",
        &[(&prog, b"v2"), ("NEW.txt", b"new"), ("portable.txt", b"x"), ("data/sc-watch.db", b"x")],
    );
    modules.install_package(id, &pkg, &name, "v0.5.0").unwrap();
    assert_eq!(read(dir.join(&prog)), "v2");
    assert_eq!(read(dir.join("data/sc-watch.db")), "mine");
    assert!(!dir.join("portable.txt").exists(), "an update keeps the user's choice");
    assert!(!dir.join("README.txt").exists(), "files the new version dropped are removed");
    assert!(dir.join("NEW.txt").exists());
    assert_eq!(modules.installed(id).unwrap().tag, "v0.5.0");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name().to_string_lossy().contains("sc-aio-old") || e.file_name() == ".sc-aio-update"
        })
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // A package without the program is refused and changes nothing.
    let (bad, name) = package("sc-watch", &[("README.txt", b"no program")]);
    assert!(modules.install_package(id, &bad, &name, "v0.6.0").is_err());
    assert_eq!(read(dir.join(&prog)), "v2");
    assert_eq!(modules.installed(id).unwrap().tag, "v0.5.0");

    assert!(modules.remove(id).unwrap(), "data was kept");
    assert!(modules.installed(id).is_none());
    assert!(!dir.join(&prog).exists());
    assert_eq!(read(dir.join("data/sc-watch.db")), "mine");

    // Installing again carries on with the same data.
    let (pkg, name) = package("sc-watch", &[(&prog, b"v3"), ("portable.txt", b"x")]);
    modules.install_package(id, &pkg, &name, "v0.6.0").unwrap();
    assert_eq!(read(dir.join("data/sc-watch.db")), "mine");
    assert!(dir.join("portable.txt").exists());
}

#[test]
fn removing_without_data_leaves_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let modules = Modules::at(tmp.path());
    let id = ModuleId::MiningOverlay;
    let prog = exe("sc-mining-overlay");
    let (pkg, name) = package("sc-mining-overlay", &[(&prog, b"v1"), ("README.txt", b"r")]);
    modules.install_package(id, &pkg, &name, "v0.1.0").unwrap();
    assert!(modules.program(id).is_file());
    assert!(!modules.remove(id).unwrap());
    assert!(!modules.dir(id).exists());
}

#[test]
fn hand_placed_copies_count_as_installed() {
    let tmp = tempfile::tempdir().unwrap();
    let modules = Modules::at(tmp.path());
    let id = ModuleId::MiningOverlay;
    std::fs::create_dir_all(modules.dir(id)).unwrap();
    std::fs::write(modules.program(id), "x").unwrap();
    let i = modules.installed(id).unwrap();
    assert_eq!(i.version(), None);
    assert_eq!(i.label(), "unknown version");
}

#[test]
fn data_from_another_copy_is_imported() {
    let tmp = tempfile::tempdir().unwrap();
    let modules = Modules::at(tmp.path().join("modules"));
    let id = ModuleId::ScWatch;
    let dir = modules.dir(id);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("portable.txt"), "").unwrap();
    std::fs::write(dir.join("data/sc-watch.db"), "fresh").unwrap();

    // The old standalone folder, with its data beside it.
    let old = tmp.path().join("old sc-watch");
    std::fs::create_dir_all(old.join("data/audio")).unwrap();
    std::fs::write(old.join("data/sc-watch.db"), "years of it").unwrap();
    std::fs::write(old.join("data/audio/ping.wav"), "wav").unwrap();

    assert!(modules.import_data(id, &tmp.path().join("nothing here")).is_err());
    let aside = modules.import_data(id, &old).unwrap().expect("the fresh data was kept aside");
    assert_eq!(read(dir.join("data/sc-watch.db")), "years of it");
    assert_eq!(read(dir.join("data/audio/ping.wav")), "wav");
    assert_eq!(read(aside.join("sc-watch.db")), "fresh");
    assert_eq!(read(old.join("data/sc-watch.db")), "years of it", "the old copy is left as it was");

    // Its data folder itself works too, and the same folder is refused.
    assert!(modules.import_data(id, &old.join("data")).is_ok());
    assert!(modules.import_data(id, &dir).is_err());

    // Removing keeps what was kept aside.
    std::fs::write(modules.program(id), "x").unwrap();
    assert!(modules.remove(id).unwrap());
    assert!(dir.join("data").is_dir());
    assert!(
        std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("data-before-import"))
    );
}
