//! Is Star Citizen running?
//!
//! The game rewrites its settings files when it exits, which would undo any
//! change made while it runs, so nothing is written until it is closed. Under
//! Wine the game shows up as a normal Linux process with the same name.
//!
//! The answer comes from the system's list of program names: the game's
//! process is never opened (see [`crate::procs`]).

const GAME_EXE: &str = "starcitizen.exe";

pub fn is_running() -> bool {
    crate::procs::is_running(GAME_EXE)
}

pub fn ensure_closed() -> anyhow::Result<()> {
    if is_running() {
        anyhow::bail!(
            "Star Citizen is running. Close it first: the game rewrites these files when it exits, which would undo the change."
        );
    }
    Ok(())
}
