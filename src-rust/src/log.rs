//! Debug log, enabled with --debug.
//!
//! The hook process and the toast process it spawns both append to
//! %TEMP%\claude-notify-debug.log, each line tagged with the process id.
//! Nothing goes to stdout: this is a GUI-subsystem exe without a console.

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

/// Start over once the log grows past this.
const MAX_BYTES: u64 = 1024 * 1024;

static LOG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn init(debug: bool) {
    let path = debug.then(|| std::env::temp_dir().join("claude-notify-debug.log"));
    if let Some(p) = &path {
        if std::fs::metadata(p).is_ok_and(|m| m.len() > MAX_BYTES) {
            let _ = std::fs::remove_file(p);
        }
    }
    let _ = LOG_PATH.set(path);
}

pub fn log(msg: &str) {
    let Some(Some(path)) = LOG_PATH.get() else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        // One write per line so lines from concurrent processes don't interleave.
        let _ = f.write_all(format!("[{}] {}\n", std::process::id(), msg).as_bytes());
    }
}

#[macro_export]
macro_rules! debug_log {
    ($($arg:tt)*) => {
        $crate::log::log(&format!($($arg)*))
    };
}
