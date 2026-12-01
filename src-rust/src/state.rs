//! Per-session state saved at prompt time and read when a toast is shown.
//!
//! File: %TEMP%\claude-notify-{session_id}.json

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};

const PREFIX: &str = "claude-notify-";
/// State files of sessions that ended without SessionEnd are removed after this.
const STALE_AFTER: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Serialize, Deserialize, Default)]
pub struct State {
    /// Window that was in the foreground when the prompt was submitted.
    hwnd: usize,
    /// Process owning `hwnd`, to detect a recycled window handle.
    pid: u32,
    /// Selected Windows Terminal tab (UIA RuntimeId), if `hwnd` is WT.
    pub wt_runtime_id: String,
    /// Exe whose icon the toast shows (the terminal / editor).
    pub caller_exe: String,
    pub prompt: String,
}

impl State {
    pub fn new(hwnd: HWND, wt_runtime_id: String, caller_exe: String, prompt: String) -> State {
        State { hwnd: hwnd.0 as usize, pid: window_pid(hwnd), wt_runtime_id, caller_exe, prompt }
    }

    /// The saved window if it still exists and belongs to the same process.
    pub fn target_hwnd(&self) -> HWND {
        let hwnd = HWND(self.hwnd as *mut _);
        let alive = self.hwnd != 0 && unsafe { IsWindow(Some(hwnd)).as_bool() } && window_pid(hwnd) == self.pid;
        if alive { hwnd } else { HWND::default() }
    }
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn path(session_id: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{PREFIX}{session_id}.json"))
}

pub fn save(session_id: &str, state: &State) {
    if let Ok(json) = serde_json::to_vec(state) {
        let _ = std::fs::write(path(session_id), json);
    }
    prune_stale();
}

/// Saved state, or an empty one if missing / unreadable.
pub fn load(session_id: &str) -> State {
    std::fs::read(path(session_id))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn delete(session_id: &str) {
    let _ = std::fs::remove_file(path(session_id));
    // Pre-1.2 state file
    let _ = std::fs::remove_file(std::env::temp_dir().join(format!("{PREFIX}{session_id}.txt")));
}

/// Remove state files (including pre-1.2 .txt ones) older than STALE_AFTER.
fn prune_stale() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with(PREFIX) && (name.ends_with(".json") || name.ends_with(".txt"))) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > STALE_AFTER);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
