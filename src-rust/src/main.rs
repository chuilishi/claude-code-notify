#![windows_subsystem = "windows"]

mod activate;
mod assets;
mod cli;
mod json;
mod log;
mod process;
mod spawn;
mod state;
mod toast;
mod uiautomation;
mod util;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

use json::HookInput;
use toast::Kind;

/// Longest text passed to the toast process. The toast ellipsizes to fit its
/// width anyway; this only keeps the spawned command line short.
const MAX_TEXT_CHARS: usize = 200;

fn print_usage() {
    unsafe {
        let _ = windows::Win32::System::Console::AllocConsole();
    }
    println!(
        "Usage:\n  \
         ToastWindow.exe --save      Save window state (UserPromptSubmit hook)\n  \
         ToastWindow.exe --notify    Show task-completed notification (Stop hook)\n  \
         ToastWindow.exe --input     Show input-required notification (Notification / PreToolUse hooks)\n  \
         ToastWindow.exe --failure   Show API-error notification (StopFailure hook)\n  \
         ToastWindow.exe --cleanup   Delete the session state file (SessionEnd hook)\n\n\
         All modes read session_id from stdin JSON for state file isolation."
    );
}

fn exe_path() -> String {
    std::env::current_exe()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn run_save_mode(input: &HookInput, immediate_hwnd: HWND) -> i32 {
    let session_id = input.str("session_id");
    let prompt = input.str("prompt");

    if session_id.is_empty() {
        debug_log!("No session_id, skipping save");
        return 0;
    }

    debug_log!("Session ID: {}", session_id);
    debug_log!("Prompt: {}", prompt);

    // Prefer the window captured at process start; fall back to the current one.
    let hwnd = if !immediate_hwnd.is_invalid()
        && immediate_hwnd != HWND::default()
        && unsafe { IsWindow(Some(immediate_hwnd)).as_bool() }
    {
        debug_log!("Using immediate HWND: {:?}", immediate_hwnd);
        immediate_hwnd
    } else {
        let fallback = unsafe { GetForegroundWindow() };
        debug_log!("Immediate HWND invalid, using fallback: {:?}", fallback);
        fallback
    };

    // Detect Windows Terminal and get RuntimeId
    let mut runtime_id = String::new();
    let class = util::get_class_name(hwnd);
    debug_log!("Window class: {}", class);

    if class == util::WT_WINDOW_CLASS {
        debug_log!("Detected Windows Terminal, capturing tab RuntimeId");
        runtime_id = uiautomation::get_selected_tab_runtime_id(hwnd);
        debug_log!("RuntimeId: {}", runtime_id);
    }

    // Find caller exe path for icon extraction
    let caller_path = process::find_caller_exe_path();
    debug_log!("Caller exe path: {}", caller_path);

    state::save(&session_id, &state::State::new(hwnd, runtime_id, caller_path, prompt));
    debug_log!("State saved to {:?}", state::path(&session_id));

    0
}

/// A toast to show: border kind, title, message.
#[derive(Debug, PartialEq)]
struct Toast {
    kind: Kind,
    title: String,
    message: String,
}

impl Toast {
    fn new(kind: Kind, title: impl Into<String>, message: impl Into<String>) -> Toast {
        Toast { kind, title: title.into(), message: message.into() }
    }
}

/// Spawn a detached `--notify-show` process so the hook returns immediately.
fn spawn_toast(session_id: &str, toast: &Toast, debug: bool) {
    let mut cmd = format!(
        "{} --notify-show --session {} --kind {} --title {} --message {}",
        util::quote_arg(&exe_path()),
        util::quote_arg(session_id),
        toast.kind.as_str(),
        util::quote_arg(&clean_text(&toast.title)),
        util::quote_arg(&clean_text(&toast.message)),
    );
    if debug {
        cmd.push_str(" --debug");
    }
    debug_log!("Spawning: {}", cmd);
    spawn::spawn_detached(&cmd);
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 { format!("{} {}", n, word) } else { format!("{} {}s", n, word) }
}

/// Stop hook: title is what you asked, message is Claude's reply.
/// If background work will wake the session again, say so instead of "done".
fn stop_toast(prompt: &str, reply: &str, background_tasks: usize, session_crons: usize) -> Toast {
    let prompt = clean_text(prompt);
    let reply = clean_text(reply);

    let title = if background_tasks > 0 {
        format!("Waiting on {}", plural(background_tasks, "background task"))
    } else if session_crons > 0 {
        format!("Paused · {}", plural(session_crons, "scheduled wakeup"))
    } else if !prompt.is_empty() {
        prompt.clone()
    } else {
        "Task Completed".to_string()
    };

    let message = if !reply.is_empty() {
        reply
    } else if !prompt.is_empty() && title != prompt {
        prompt
    } else {
        "Task completed".to_string()
    };

    Toast::new(Kind::Done, title, message)
}

fn run_notify_mode(input: &HookInput, debug: bool) -> i32 {
    let session_id = input.str("session_id");

    if session_id.is_empty() {
        debug_log!("No session_id for notify mode");
        return 1;
    }

    let st = state::load(&session_id);
    let toast = stop_toast(
        &st.prompt,
        &input.str("last_assistant_message"),
        input.array_len("background_tasks"),
        input.array_len("session_crons"),
    );
    debug_log!("Notify mode, session: {}, toast: {:?}", session_id, toast);
    spawn_toast(&session_id, &toast, debug);
    0
}

/// Notification / PreToolUse hooks. `None` means no toast for this event.
fn input_toast(input: &HookInput, idle_reminder: bool) -> Option<Toast> {
    // PreToolUse: Claude is about to show a question or a plan.
    match input.str("tool_name").as_str() {
        "AskUserQuestion" => {
            let q = input.first_question();
            let msg = if q.is_empty() { "Claude is asking you a question".to_string() } else { q };
            return Some(Toast::new(Kind::Input, "Claude is Asking", msg));
        }
        "ExitPlanMode" => {
            return Some(Toast::new(
                Kind::Input,
                "Plan Ready for Approval",
                "Claude proposes a plan — review and approve",
            ));
        }
        _ => {}
    }

    // Notification hook.
    let ntype = input.str("notification_type");
    let message = input.str("message");
    let given_title = input.str("title");
    let msg_or = |fallback: &str| {
        if message.is_empty() { fallback.to_string() } else { message.clone() }
    };

    let toast = match ntype.as_str() {
        // Informational echoes that need nothing from the user.
        "auth_success" | "elicitation_complete" | "elicitation_response" => return None,

        "idle_prompt" if !idle_reminder => return None,
        "idle_prompt" => Toast::new(Kind::Input, "Claude is Waiting", msg_or("Claude is waiting for your input")),
        "permission_prompt" => Toast::new(Kind::Input, "Permission Required", msg_or("Claude needs your permission")),
        "elicitation_dialog" => Toast::new(Kind::Input, "MCP Asks", msg_or("An MCP server needs your input")),
        "elicitation_url_dialog" => Toast::new(Kind::Input, "MCP Asks You to Open a Link", msg_or("An MCP server wants you to open a URL")),
        "agent_needs_input" => Toast::new(Kind::Input, "Background Agent Needs Input", msg_or("A background session is waiting on you")),
        "agent_completed" => Toast::new(Kind::Done, "Background Agent Finished", msg_or("A background session finished")),
        "quota_auto_resume_fired" => Toast::new(Kind::Done, "Resumed After Usage Limit", msg_or("Claude continued your task")),
        "quota_auto_resume_stale" => Toast::new(Kind::Input, "Usage Limit Reset", msg_or("Press Enter to continue your task")),
        "quota_auto_resume_disabled" => Toast::new(Kind::Error, "Auto-Resume Stopped", msg_or("Claude won't continue this task on its own")),
        "auth_storage_failure" => Toast::new(Kind::Error, "Credentials Not Saved", msg_or("Signed in, but credentials couldn't be stored")),
        "plugin_notification" => Toast::new(
            Kind::Done,
            if given_title.is_empty() { "Claude Code".to_string() } else { given_title.clone() },
            msg_or(""),
        ),
        // Unknown / future types: trust the payload's own title if it has one.
        _ => Toast::new(
            Kind::Input,
            if given_title.is_empty() { "Input Required".to_string() } else { given_title.clone() },
            msg_or("Claude needs your input"),
        ),
    };
    Some(toast)
}

fn run_input_mode(input: &HookInput, debug: bool) -> i32 {
    let session_id = input.str("session_id");

    if session_id.is_empty() {
        debug_log!("No session_id for input mode");
        return 1;
    }

    let idle_reminder = util::plugin_option_bool("idle_reminder", true);
    match input_toast(input, idle_reminder) {
        Some(toast) => {
            debug_log!("Input mode, session: {}, toast: {:?}", session_id, toast);
            spawn_toast(&session_id, &toast, debug);
        }
        None => debug_log!(
            "Skipping notification_type: {}",
            input.str("notification_type")
        ),
    }
    0
}

/// StopFailure hook: the turn ended on an API error.
fn failure_toast(error: &str, details: &str, last_message: &str) -> Toast {
    let title = match error {
        "rate_limit" => "Rate Limited",
        "authentication_failed" | "oauth_org_not_allowed" => "Authentication Failed",
        "account_on_hold" => "Account On Hold",
        "billing_error" => "Billing Error",
        "invalid_request" => "Invalid Request",
        "model_not_found" => "Model Not Found",
        "server_error" => "API Server Error",
        "max_output_tokens" => "Output Token Limit Hit",
        "cloud_credential_error" => "Cloud Credential Error",
        _ => "Request Failed",
    };
    let message = [last_message, details, error]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .unwrap_or("Claude stopped because of an API error");
    Toast::new(Kind::Error, title, message)
}

fn run_failure_mode(input: &HookInput, debug: bool) -> i32 {
    let session_id = input.str("session_id");

    if session_id.is_empty() {
        debug_log!("No session_id for failure mode");
        return 1;
    }

    let toast = failure_toast(
        &input.str("error"),
        &input.str("error_details"),
        &input.str("last_assistant_message"),
    );
    debug_log!("Failure mode, session: {}, toast: {:?}", session_id, toast);
    spawn_toast(&session_id, &toast, debug);
    0
}

fn run_cleanup_mode(input: &HookInput) -> i32 {
    let session_id = input.str("session_id");

    if !session_id.is_empty() {
        debug_log!("Cleanup: deleting state for session {}", session_id);
        state::delete(&session_id);
    }
    0
}

fn run_notify_show_mode(args: &cli::Args) -> i32 {
    if args.session.is_empty() {
        debug_log!("No session ID for notify-show mode");
        return 1;
    }

    // Per-monitor DPI awareness: the toast lays itself out in device pixels.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let st = state::load(&args.session);
    let kind = Kind::parse(&args.kind);
    let title = if args.title.is_empty() { "Claude Code".to_string() } else { args.title.clone() };
    let message = if !args.message.is_empty() {
        args.message.clone()
    } else {
        match kind {
            Kind::Input => "Claude needs your input",
            Kind::Error => "Something went wrong",
            Kind::Done => "Task completed",
        }
        .to_string()
    };
    debug_log!("Show: session={}, kind={:?}, title={}, message={}", args.session, kind, title, message);

    let assets = assets::Assets::locate();
    // Keep the fonts registered until the toast closes.
    let title_font = assets.title_font().and_then(|p| assets::LoadedFont::load(&p));
    let message_font = assets.body_font().and_then(|p| assets::LoadedFont::load(&p));
    let family = |f: &Option<assets::LoadedFont>| {
        f.as_ref().map_or(assets::FALLBACK_FONT.to_string(), |f| f.family.clone())
    };
    debug_log!("Fonts: title={}, message={}", family(&title_font), family(&message_font));

    if util::plugin_option_bool("play_sound", true) {
        assets::play_sound(assets.sound().as_deref());
    }

    let display_ms = util::plugin_option("display_seconds")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| (s.min(600.0) * 1000.0) as u32)
        .unwrap_or(0);

    toast::show_toast(toast::ToastParams {
        title,
        message,
        kind,
        display_ms,
        title_font: family(&title_font),
        message_font: family(&message_font),
        caller_exe: st.caller_exe.clone(),
        default_icon: assets.default_icon(),
        target: st.target_hwnd(),
        wt_runtime_id: st.wt_runtime_id.clone(),
    });
    0
}

/// One-line, length-capped text for a toast: whitespace runs (including
/// newlines) collapse to one space, and common Markdown markers are dropped.
fn clean_text(msg: &str) -> String {
    let stripped: String = msg.chars().filter(|c| !matches!(c, '`' | '*')).collect();
    let collapsed = stripped
        .split_whitespace()
        .filter(|w| !w.chars().all(|c| c == '#'))
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.chars().count() > MAX_TEXT_CHARS {
        collapsed.chars().take(MAX_TEXT_CHARS).collect::<String>() + "…"
    } else {
        collapsed
    }
}

/// True when stdin is an interactive console (or missing) rather than a pipe.
fn stdin_is_console() -> bool {
    use windows::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_CHAR, FILE_TYPE_UNKNOWN};
    use windows::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};
    match unsafe { GetStdHandle(STD_INPUT_HANDLE) } {
        Ok(h) if !h.is_invalid() && !h.0.is_null() => {
            matches!(unsafe { GetFileType(h) }, FILE_TYPE_CHAR | FILE_TYPE_UNKNOWN)
        }
        _ => true,
    }
}

/// Mode for a hook event, used when the exe is started without a mode flag.
fn mode_for_event(event: &str) -> cli::Mode {
    match event {
        "UserPromptSubmit" => cli::Mode::Save,
        "Stop" => cli::Mode::Notify,
        "Notification" | "PreToolUse" => cli::Mode::Input,
        "StopFailure" => cli::Mode::Failure,
        "SessionEnd" => cli::Mode::Cleanup,
        _ => cli::Mode::None,
    }
}

fn main() {
    // Capture the foreground window before anything else can change it.
    let immediate_hwnd = unsafe { GetForegroundWindow() };

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_err() {
            debug_log!("CoInitializeEx failed: {:?}", hr);
        }
    }

    let args = cli::parse_args();
    log::init(args.debug);

    let exit_code = if args.mode == cli::Mode::NotifyShow {
        run_notify_show_mode(&args)
    } else if args.mode == cli::Mode::None && stdin_is_console() {
        // Started by hand: there is no hook input to wait for.
        print_usage();
        1
    } else {
        let input = HookInput::from_stdin();
        // No mode flag: Claude Code before v2.1.139 ignores the hooks.json
        // `args` field and starts the exe bare, so infer the mode from the event.
        let mode = if args.mode == cli::Mode::None {
            mode_for_event(&input.str("hook_event_name"))
        } else {
            args.mode
        };
        match mode {
            cli::Mode::Save => run_save_mode(&input, immediate_hwnd),
            cli::Mode::Notify => run_notify_mode(&input, args.debug),
            cli::Mode::Input => run_input_mode(&input, args.debug),
            cli::Mode::Failure => run_failure_mode(&input, args.debug),
            cli::Mode::Cleanup => run_cleanup_mode(&input),
            cli::Mode::NotifyShow | cli::Mode::None => {
                // A hook event this version doesn't handle: stay silent.
                debug_log!("Nothing to do for event {:?}", input.str("hook_event_name"));
                0
            }
        }
    };

    unsafe {
        CoUninitialize();
    }
    std::process::exit(exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_shows_prompt_and_reply() {
        let t = stop_toast("fix the bug", "Fixed it.\n\n**Done**", 0, 0);
        assert_eq!(t, Toast::new(Kind::Done, "fix the bug", "Fixed it. Done"));
    }

    #[test]
    fn stop_without_reply_falls_back() {
        assert_eq!(stop_toast("", "", 0, 0).title, "Task Completed");
        assert_eq!(stop_toast("p", "", 0, 0).message, "Task completed");
    }

    #[test]
    fn stop_with_background_work() {
        let t = stop_toast("p", "r", 2, 0);
        assert_eq!(t.title, "Waiting on 2 background tasks");
        assert_eq!(t.message, "r");
        assert_eq!(stop_toast("p", "", 0, 1).title, "Paused · 1 scheduled wakeup");
        assert_eq!(stop_toast("p", "", 0, 1).message, "p");
    }

    #[test]
    fn notification_types() {
        let t = |j: &str| input_toast(&HookInput::parse(j), true);
        assert!(t(r#"{"notification_type":"auth_success"}"#).is_none());
        assert_eq!(t(r#"{"notification_type":"permission_prompt","message":"m"}"#).unwrap().title, "Permission Required");
        assert_eq!(t(r#"{"notification_type":"quota_auto_resume_disabled"}"#).unwrap().kind, Kind::Error);
        assert_eq!(t(r#"{"notification_type":"plugin_notification","title":"my-mod","message":"hi"}"#).unwrap().title, "my-mod");
        assert_eq!(t(r#"{"notification_type":"brand_new_type","title":"X"}"#).unwrap().title, "X");
        assert_eq!(t(r#"{"tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which?"}]}}"#).unwrap().message, "Which?");
        assert!(input_toast(&HookInput::parse(r#"{"notification_type":"idle_prompt"}"#), false).is_none());
    }

    #[test]
    fn failure_titles() {
        let t = failure_toast("rate_limit", "429", "API Error: Rate limit reached");
        assert_eq!(t, Toast::new(Kind::Error, "Rate Limited", "API Error: Rate limit reached"));
        assert_eq!(failure_toast("weird", "", "").message, "weird");
        assert_eq!(failure_toast("", "", "").title, "Request Failed");
    }

    #[test]
    fn clean_text_caps_length() {
        let long = "a".repeat(500);
        assert_eq!(clean_text(&long).chars().count(), MAX_TEXT_CHARS + 1);
        assert_eq!(clean_text("## Title\n- item"), "Title - item");
    }

    #[test]
    fn bare_exe_infers_mode_from_event() {
        assert_eq!(mode_for_event("Stop"), cli::Mode::Notify);
        assert_eq!(mode_for_event("StopFailure"), cli::Mode::Failure);
        assert_eq!(mode_for_event("PreToolUse"), cli::Mode::Input);
        assert_eq!(mode_for_event(""), cli::Mode::None);
    }

    #[test]
    fn quoting_round_trips_tricky_text() {
        assert_eq!(util::quote_arg(r#"a "b" c\"#), r#""a \"b\" c\\""#);
        assert_eq!(util::quote_arg(r"C:\path\"), r#""C:\path\\""#);
    }
}
