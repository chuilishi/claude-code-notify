//! Shared utility functions.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;

/// Window class of Windows Terminal's top-level window.
pub const WT_WINDOW_CLASS: &str = "CASCADIA_HOSTING_WINDOW_CLASS";

/// Encode a Rust string as a null-terminated wide (UTF-16) string.
pub fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Quote one argument for a Windows command line so that CommandLineToArgvW /
/// the MSVC runtime parse it back to exactly `arg` (backslashes before a quote
/// are doubled, embedded quotes are escaped).
pub fn quote_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Read a plugin `userConfig` option exported as `CLAUDE_PLUGIN_OPTION_<KEY>`.
pub fn plugin_option(key: &str) -> Option<String> {
    std::env::var(format!("CLAUDE_PLUGIN_OPTION_{}", key.to_uppercase()))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Boolean plugin option; anything other than false/0/no/off counts as true.
pub fn plugin_option_bool(key: &str, default: bool) -> bool {
    match plugin_option(key) {
        Some(v) => !matches!(v.to_ascii_lowercase().as_str(), "false" | "0" | "no" | "off"),
        None => default,
    }
}

/// Get the window class name for a given HWND.
pub fn get_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len as usize])
}
