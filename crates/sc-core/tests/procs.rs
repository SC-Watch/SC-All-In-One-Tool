//! Seeing what runs without opening other people's processes, tried on real
//! programs: copies of this test program under other names. (Its own test
//! file: the stand-in is called sc-watch-mfd, which other tests would take
//! for the MFD running.)

use sc_core::modules::{ModuleId, Scan};
use sc_core::procs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Ends the stand-in however the test ends.
struct StandIn(Child);

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Not a test: what a stand-in runs.
#[test]
#[ignore = "run by the stand-ins"]
fn stand_in() {
    std::thread::sleep(Duration::from_secs(60));
}

fn start(dir: &Path, name: &str) -> (StandIn, PathBuf) {
    let program = dir.join(name);
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let child = Command::new(&program)
        .args(["--ignored", "--exact", "stand_in"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    (StandIn(child), program)
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_running_module_is_found_with_its_program_file() {
    let tmp = tempfile::tempdir().unwrap();
    let name = if cfg!(windows) { "sc-watch-mfd.exe" } else { "sc-watch-mfd" };
    let (child, program) = start(tmp.path(), name);
    let pid = child.0.id();
    let mut found = None;
    wait_for("the stand-in to be seen", || {
        found = Scan::now().of(ModuleId::Mfd).find(|p| p.pid == pid).cloned();
        found.is_some()
    });
    let found = found.unwrap();
    assert!(found.runs_from(tmp.path()), "{found:?} is {}", program.display());
    drop(child);
    wait_for("the stand-in to be gone", || !Scan::now().of(ModuleId::Mfd).any(|p| p.pid == pid));
}

#[test]
fn a_program_is_found_by_its_name_alone() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(!procs::is_running("ScAioGame.exe"));
    let (child, _) = start(tmp.path(), "ScAioGame.exe");
    wait_for("the stand-in to be seen", || procs::is_running("scaiogame.exe"));
    drop(child);
    wait_for("the stand-in to be gone", || !procs::is_running("ScAioGame.exe"));
}

/// On Windows, `ProcessesToUpdate::All` makes sysinfo open every process,
/// the game's among them. Only the Linux list in procs.rs may ask for it.
#[test]
fn nothing_else_asks_for_every_process() {
    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for name in ["sc-core", "sc-cli", "sc-gui"] {
        sources(&crates.join(name).join("src"), &mut files);
    }
    assert!(files.len() > 10, "the sources were found");
    let asking: Vec<_> = files
        .iter()
        .filter(|f| {
            let text = std::fs::read_to_string(f).unwrap();
            // `new_all` and `refresh_all` do the same.
            ["ProcessesToUpdate::All", "new_all(", "refresh_all("].iter().any(|s| text.contains(s))
        })
        .collect();
    assert_eq!(asking.len(), 1, "{asking:?}");
    assert!(asking[0].ends_with("sc-core/src/procs.rs"), "{asking:?}");
}
