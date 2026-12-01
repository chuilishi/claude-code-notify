//! Process tree walking to find the caller application.
//!
//! Walks up the process tree (max 10 levels) to find the first non-shell process,
//! which is used to extract an icon for the toast notification.

use std::collections::HashMap;

use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;

/// Shell/runtime processes to skip (exact match, case-insensitive).
const SKIP_LIST: &[&str] = &[
    // Windows shells
    "cmd", "powershell", "pwsh", "conhost", "explorer",
    // Unix shells (WSL/Git Bash)
    "bash", "zsh", "fish", "sh", "wsl", "mintty",
    // Git
    "git", "git-bash",
    // JavaScript/TypeScript runtimes
    "node", "deno", "bun", "npx", "ts-node", "npm", "yarn", "pnpm",
    // Python
    "python", "python3", "uv", "pip", "poetry", "pdm",
    // Other languages
    "ruby", "java", "dotnet", "php", "go", "cargo", "rustc", "perl", "lua",
    // Claude CLI
    "claude",
    // Remote/containers
    "ssh", "docker", "podman",
];

/// Known application processes (immediate match).
/// Match is exact OR prefix-dash (e.g. "code" matches "code-insiders").
const KNOWN_APPS: &[&str] = &[
    // VS Code variants
    "code", "code-insiders", "codium", "cursor", "windsurf",
    // JetBrains IDEs
    "idea", "idea64", "webstorm", "webstorm64",
    "pycharm", "pycharm64", "rider", "rider64",
    "goland", "goland64", "clion", "clion64",
    // Terminal emulators
    "windowsterminal", "wt", "conemu", "conemu64",
    "tabby", "wezterm", "wezterm-gui",
];

/// Find the caller application's exe path by walking up the process tree.
pub fn find_caller_exe_path() -> String {
    let parents = parent_map();
    let mut pid = unsafe { GetCurrentProcessId() };

    for _ in 0..10 {
        let Some(&parent) = parents.get(&pid) else { break };
        if parent == 0 || parent == pid {
            break;
        }
        pid = parent;

        let exe_path = get_process_exe_path(pid);
        if exe_path.is_empty() {
            continue;
        }
        let exe_name = file_stem(&exe_path).to_lowercase();
        if is_known_app(&exe_name) {
            return exe_path;
        }
        if SKIP_LIST.contains(&exe_name.as_str()) {
            continue;
        }
        // Unknown but valid process - use it
        return exe_path;
    }

    String::new()
}

fn is_known_app(exe_name: &str) -> bool {
    KNOWN_APPS.iter().any(|app| {
        exe_name == *app || exe_name.strip_prefix(app).is_some_and(|rest| rest.starts_with('-'))
    })
}

/// pid -> parent pid for every running process, from one snapshot.
fn parent_map() -> HashMap<u32, u32> {
    let mut map = HashMap::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return map };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot, &mut entry).is_ok();
        while ok {
            map.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            ok = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    map
}

fn get_process_exe_path(pid: u32) -> String {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(handle);
        match result {
            Ok(_) => String::from_utf16_lossy(&buf[..size as usize]),
            Err(_) => String::new(),
        }
    }
}

fn file_stem(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_app_matching() {
        assert!(is_known_app("code"));
        assert!(is_known_app("code-insiders"));
        assert!(!is_known_app("codex"));
        assert_eq!(file_stem(r"C:\Program Files\Microsoft VS Code\Code.exe"), "Code");
    }
}
