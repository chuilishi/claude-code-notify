<div align="center">

# 🔔 Claude Code Notify

**Native Windows Toast notifications for Claude Code**

**[📖 中文文档](README_CN.md)**

![Windows](https://img.shields.io/badge/Windows-10%2F11-0078D6?logo=windows&logoColor=white)
![License](https://img.shields.io/badge/License-MIT-green)

<img src="assets/demo.gif" width="450">

*Click the notification to jump back to your Claude Code window*

</div>

---

## ✨ Features

- 🔔 **Native Windows Toast** — Clean, system-integrated notifications
- 🎯 **One-Click Return** — Click to jump back to your terminal/editor
- 🖥️ **Wide Compatibility** — VSCode, Cursor, JetBrains, Windows Terminal, and more
- 🔄 **Tab-Aware** — Supports Windows Terminal tab switching
- 🎨 **Auto Icon** — Extracts the calling application's icon
- 💬 **Reply Preview** — The done toast shows your prompt and the start of Claude's reply
- 🚨 **Failure Alerts** — Rate limits, billing and server errors show a red toast

---

## 🚀 Installation

```bash
claude plugin marketplace add chuilishi/claude-code-notify
claude plugin install claude-code-notify@claude-code-notify
```

That's it. Restart Claude Code and notifications will work automatically.

> Requires Claude Code v2.1.139 or later for full functionality (failure toasts need v2.1.78+, reply preview needs v2.1.47+).

### Options

Claude Code asks for these when you enable the plugin; change them later in `/config`:

| Option | Default | Description |
|--------|---------|-------------|
| `play_sound` | on | Play a sound when a toast appears |
| `display_seconds` | 3 | Seconds a toast stays before fading (hovering pauses it) |
| `idle_reminder` | on | Remind you again when Claude has been waiting ~60s after finishing |

### WSL Permission Fix

If you install the plugin inside WSL and hooks fail with `Permission denied`, make the bundled Windows executable runnable:

```bash
chmod +x ~/.claude/plugins/cache/claude-code-notify/claude-code-notify/*/notifications/ToastWindow.exe
```

This is the workaround from [issue #2](https://github.com/chuilishi/claude-code-notify/issues/2). If your cache path uses a fixed version directory, `*` can be replaced with that version, for example `1.1.0`.

---

## 📖 Usage

After Claude finishes responding, a notification appears with your prompt as the title and the start of Claude's reply as the message:

| Action | Result |
|--------|--------|
| **Left-click** | Jump back to Claude Code window |
| **Right-click** / **X** | Dismiss notification |

---

## 🗑️ Uninstall

```bash
claude plugin uninstall claude-code-notify
```

---

<details>
<summary><b>⚙️ How It Works</b></summary>

<br>

### Plugin System

This project uses Claude Code's **plugin system** to register hooks automatically — no manual `settings.json` editing required. Hooks are defined in `hooks/hooks.json` and discovered by Claude Code at startup.

### Hook Flow

| Hook | Trigger | Action |
|------|---------|--------|
| `UserPromptSubmit` | You send a message | Saves current window handle, active tab, and caller app icon |
| `Stop` | Claude finishes | Shows a done toast (orange border): your prompt as title, `last_assistant_message` as message; if background tasks or scheduled wakeups are pending, the title says so (e.g. "Waiting on 2 background tasks") |
| `StopFailure` | The turn ends on an API error (rate limit, billing, 529, ...) | Shows a failure toast (red border) such as "Rate Limited" or "Billing Error" |
| `Notification` | Claude needs input or something changed | Picks a title per `notification_type`: permission, idle, MCP form / URL, background sessions (agent view), usage-limit auto-resume, mod notifications; echo-only types like `auth_success` are skipped |
| `PreToolUse` (`AskUserQuestion` \| `ExitPlanMode`) | Claude asks a question or finishes a plan | Shows "Claude is Asking" / "Plan Ready for Approval" notification |
| `SessionEnd` | Session ends | Cleans up the session's state file |
| *Click notification* | — | Activates saved window and switches to the correct tab |

### Session Isolation

Each Claude Code session has a unique `session_id` (received via stdin JSON). State is stored per-session in `%TEMP%\claude-notify-{session_id}.json` (files left behind by sessions that never sent `SessionEnd` are pruned after 7 days), so multiple Claude instances don't interfere with each other.

### Windows Terminal Tab Switching

When running inside Windows Terminal, simply bringing the window to the foreground isn't enough — the user may have switched to a different tab. This project uses the **Windows UI Automation API** to:

1. Detect if the foreground window is Windows Terminal (by checking for the `CASCADIA_HOSTING_WINDOW_CLASS` window class)
2. Enumerate all tab items and record the **RuntimeId** of the currently selected tab at prompt time
3. On notification click, find the tab with the matching RuntimeId and call `IUIAutomationSelectionItemPattern::Select()` to switch back to it

### Caller App Icon Extraction

The notification displays the icon of the app you're using (VSCode, Cursor, JetBrains IDEs, etc.), not a generic icon. This is done by **walking up the process tree** at prompt time:

- Skips known shell/runtime processes (cmd, powershell, bash, node, python, uv, etc.)
- Recognizes known apps: **VSCode**, **Cursor**, **Windsurf**, **Codium**, **JetBrains IDEs** (IntelliJ, WebStorm, PyCharm, Rider, GoLand, CLion), **Windows Terminal**, **ConEmu**, **Tabby**, **WezTerm**
- Extracts the app's icon via `ExtractIconExW()` and displays it in the toast

### Window Activation

Windows only lets a process take the foreground if it received the last input event. Clicking the toast is that event, so a plain `SetForegroundWindow()` works without focus-stealing tricks. If Windows still refuses, the toast attaches to the foreground thread's input once and retries.

The saved window handle is checked against the owning process id before activation, so a recycled handle never brings up an unrelated window.

### Toast Stacking

Multiple notifications stack vertically (Telegram-style) without overlapping:

- All toasts share the class name `ClaudeCodeToast` and discover each other via `EnumWindows`; they coordinate with posted messages, so one stuck toast can't block the others
- Each toast stores its creation time on its window; its slot is the number of older toasts on the same monitor, so the stack stays compact even when toasts close out of order
- New toasts appear above existing ones; when one closes, others slide down smoothly
- Only the bottom toast starts the auto-dismiss timer; upper toasts wait
- Mouse hover over **any** toast pauses the timer for **all** toasts

### Non-Intrusive Display

Toasts are created with `WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED`, so they:

- Never steal focus from your current window
- Stay on top of all windows
- Support smooth fade-out animation via alpha blending
- Scale with the monitor's DPI (per-monitor DPI aware), so they stay sharp at 125% / 150%

</details>

---

<div align="center">

MIT License

</div>
