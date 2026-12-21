//! Which programs are running, by name - and no closer.
//!
//! Star Citizen runs beside an anti-cheat, so SC All-In-One never opens or
//! inspects the game's process. On Windows, sysinfo opens every process it
//! lists and asks for the right to read its memory, so the list is not its
//! job here: a snapshot of the process table names every program without
//! opening one. sysinfo is only ever given the ids of our own modules
//! (`modules::Scan`).

/// One line of the system's process list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub pid: u32,
    /// Its program file's name; on Linux at most 15 characters of it.
    pub name: String,
    /// One of a program's threads (Linux lists them, and Wine programs
    /// rename theirs), not the program itself.
    pub thread: bool,
}

/// Every program running now. Empty if the system does not say.
#[cfg(windows)]
pub fn named() -> Vec<Named> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    // SAFETY: the snapshot is this process's own, closed below; the entry is
    // plain data whose size is set as Process32FirstW asks.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            out.push(Named {
                pid: entry.th32ProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..len]),
                thread: false,
            });
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    out
}

/// Every program running now. Empty if the system does not say.
#[cfg(not(windows))]
pub fn named() -> Vec<Named> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let Ok(mut sys) = System::new() else {
        return Vec::new();
    };
    // Names only, as `ps` lists them.
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    sys.processes()
        .iter()
        .map(|(pid, p)| Named {
            pid: pid.as_u32(),
            name: p.name().to_string_lossy().into_owned(),
            thread: p.thread_kind().is_some(),
        })
        .collect()
}

/// Whether a program of this name runs, in any letter case.
pub fn is_running(name: &str) -> bool {
    named().iter().any(|p| p.name.eq_ignore_ascii_case(name))
}
