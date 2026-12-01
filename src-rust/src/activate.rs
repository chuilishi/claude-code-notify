//! Bring the saved window back to the foreground (and its Windows Terminal tab).
//!
//! Activation runs right after the user clicks the toast. That click is the
//! last input event, which already lets this process call SetForegroundWindow,
//! so no focus-stealing tricks are needed in the normal case. If Windows still
//! refuses, fall back once to attaching to the foreground thread's input.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::util::{get_class_name, WT_WINDOW_CLASS};

/// Activate `target`; if it is Windows Terminal and a tab RuntimeId was saved,
/// switch to that tab too.
pub fn activate(target: HWND, wt_runtime_id: &str) {
    if target.is_invalid() || !unsafe { IsWindow(Some(target)).as_bool() } {
        crate::debug_log!("No valid target window to activate");
        return;
    }

    unsafe {
        if IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_RESTORE);
        }
    }
    bring_to_foreground(target);

    if !wt_runtime_id.is_empty() && get_class_name(target) == WT_WINDOW_CLASS {
        let found = crate::uiautomation::select_tab_by_runtime_id(target, wt_runtime_id);
        crate::debug_log!("WT tab {}", if found { "selected" } else { "not found (closed?)" });
    }
}

fn bring_to_foreground(target: HWND) {
    unsafe {
        if SetForegroundWindow(target).as_bool() && GetForegroundWindow() == target {
            return;
        }
        crate::debug_log!("SetForegroundWindow refused, attaching to foreground thread");

        let fg_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let cur_thread = GetCurrentThreadId();
        let attached = fg_thread != 0
            && fg_thread != cur_thread
            && AttachThreadInput(cur_thread, fg_thread, true).as_bool();

        let _ = BringWindowToTop(target);
        let _ = SetForegroundWindow(target);

        if attached {
            let _ = AttachThreadInput(cur_thread, fg_thread, false);
        }
    }
}
