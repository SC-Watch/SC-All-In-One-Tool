//! Started from here, SC Watch is told where its stop file is: on Windows,
//! where it cannot be sent Ctrl+C, making that file is how it is asked to
//! stop. (Its own test file: the stand-in is a program called sc-watch,
//! which other tests would take for SC Watch running.)

#![cfg(unix)]

use sc_core::modules::{ModuleId, Modules, STOP_FILE, Scan, State, Supervisor};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn sc_watch_is_told_where_its_stop_file_is() {
    let tmp = tempfile::tempdir().unwrap();
    let modules = Modules::at(tmp.path().join("modules"));
    let id = ModuleId::ScWatch;
    std::fs::create_dir_all(modules.dir(id)).unwrap();
    let stop_file = modules.stop_file(id);
    assert!(stop_file.is_absolute(), "it runs in its own folder: {}", stop_file.display());
    assert!(stop_file.ends_with(format!("modules/sc-watch/{STOP_FILE}")));

    // A stand-in for sc-watch 0.4.1: says where it was told the file is and
    // whether one was there at its start, then runs until the file appears.
    let program = modules.program(id);
    std::fs::write(
        &program,
        "#!/bin/sh\n\
         echo \"stop file: $SCW_STOP_FILE\"\n\
         if [ -e \"$SCW_STOP_FILE\" ]; then echo 'left from before'; fi\n\
         while [ ! -e \"$SCW_STOP_FILE\" ]; do sleep 0.05; done\n\
         echo stopping\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

    // One left from an earlier run is not a request to stop this one.
    std::fs::write(&stop_file, "").unwrap();
    let mut sup = Supervisor::new(modules.clone());
    sup.start(id, &[]).unwrap();
    assert!(matches!(sup.state(id), State::Running { here: true, .. }));
    wait_for("its first lines", || modules.output_tail(id, 4096).contains("stop file: /"));
    let out = modules.output_tail(id, 4096);
    assert!(out.contains(&format!("stop file: {}", stop_file.display())), "{out}");
    assert!(!out.contains("left from before"), "{out}");
    std::thread::sleep(Duration::from_millis(300));
    sup.set_scan(Scan::default());
    assert!(matches!(sup.state(id), State::Running { .. }), "it kept running");

    // What a stop on Windows does: make the file. It stops by itself, and
    // the file is cleared once it has (sc-watch removes it too).
    std::fs::write(&stop_file, "").unwrap();
    wait_for("it to stop", || {
        sup.set_scan(Scan::default());
        sup.state(id) == State::Stopped
    });
    assert_eq!(sup.ended(id), Some("It stopped."));
    assert!(modules.output_tail(id, 4096).contains("stopping"));
    assert!(!stop_file.exists(), "the stop file is cleared");
}
