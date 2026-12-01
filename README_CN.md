<div align="center">

# 🔔 Claude Code Notify

**Claude Code 原生 Windows Toast 通知**

**[📖 English Documentation](README.md)**

![Windows](https://img.shields.io/badge/Windows-10%2F11-0078D6?logo=windows&logoColor=white)
![License](https://img.shields.io/badge/License-MIT-green)

<img src="assets/demo.gif" width="450">

*点击通知即可跳转回 Claude Code 窗口*

</div>

---

## ✨ 特性

- 🔔 **原生 Toast 通知** — 干净、系统级的通知体验
- 🎯 **一键返回** — 点击通知跳转回终端/编辑器
- 🖥️ **广泛兼容** — 支持 VSCode、Cursor、JetBrains、Windows Terminal 等
- 🔄 **标签页感知** — 支持 Windows Terminal 标签页精确切换
- 🎨 **自动图标** — 自动提取调用应用的图标
- 💬 **显示回复摘要** — 完成通知展示你的提问和 Claude 回复的开头
- 🚨 **失败提醒** — 限流、额度、服务端错误等 API 失败会弹红色通知

---

## 🚀 安装

```bash
claude plugin marketplace add chuilishi/claude-code-notify
claude plugin install claude-code-notify@claude-code-notify
```

就这样。重启 Claude Code 即可自动生效。

> 需要 Claude Code v2.1.139 或更高版本才能完整使用（失败通知需要 v2.1.78+，回复摘要需要 v2.1.47+）。

### 设置

启用插件时会提示以下选项，之后也可以在 `/config` 里修改：

| 选项 | 默认 | 说明 |
|------|------|------|
| `play_sound` | 开 | 弹通知时播放提示音 |
| `display_seconds` | 3 | 通知停留秒数（鼠标悬停时不会消失） |
| `idle_reminder` | 开 | Claude 完成后约 60 秒仍未操作时再提醒一次 |

### WSL 权限修复

如果在 WSL 中安装插件后，hook 触发时报 `Permission denied`，可以给内置的 Windows 可执行文件补上执行权限：

```bash
chmod +x ~/.claude/plugins/cache/claude-code-notify/claude-code-notify/*/notifications/ToastWindow.exe
```

这是 [issue #2](https://github.com/chuilishi/claude-code-notify/issues/2) 中提到的解决方法。如果你的缓存路径使用固定版本目录，可以把 `*` 换成对应版本，例如 `1.1.0`。

---

## 📖 使用方法

Claude 回答结束后，右下角弹出通知，标题是你的提问，正文是 Claude 回复的开头：

| 操作 | 效果 |
|------|------|
| **左键点击** | 跳转回 Claude Code 窗口 |
| **右键点击** / **点击 ×** | 关闭通知 |

---

## 🗑️ 卸载

```bash
claude plugin uninstall claude-code-notify
```

---

<details>
<summary><b>⚙️ 工作原理</b></summary>

<br>

### 插件系统

本项目使用 Claude Code 的**插件系统**自动注册 hooks，无需手动编辑 `settings.json`。Hooks 定义在 `hooks/hooks.json` 中，Claude Code 启动时自动发现并加载。

### Hook 流程

| Hook | 触发时机 | 动作 |
|------|---------|------|
| `UserPromptSubmit` | 发送消息时 | 保存当前窗口句柄、活动标签页、调用应用图标 |
| `Stop` | Claude 完成时 | 显示完成通知（橙色边框）：标题为你的提问，正文为 `last_assistant_message`；若还有后台任务或定时唤醒，标题改为 "Waiting on N background tasks" 等 |
| `StopFailure` | 本轮因 API 错误结束（限流、额度、529 等） | 显示失败通知（红色边框），例如 "Rate Limited"、"Billing Error" |
| `Notification` | Claude 需要输入或有状态变化 | 按 `notification_type` 显示对应通知：权限确认、空闲提示、MCP 表单/链接、后台会话（agent view）、额度自动续跑、mod 通知等；`auth_success` 这类纯回显的类型不弹 |
| `PreToolUse`（`AskUserQuestion` \| `ExitPlanMode`） | Claude 提问或计划完成时 | 显示"Claude is Asking" / "Plan Ready for Approval"通知 |
| `SessionEnd` | 会话结束时 | 清理该会话的状态文件 |
| *点击通知* | — | 激活保存的窗口并切换到正确的标签页 |

### 会话隔离

每个 Claude Code 会话有唯一的 `session_id`（通过 stdin JSON 接收）。状态按会话存储在 `%TEMP%\claude-notify-{session_id}.json`（没有触发 `SessionEnd` 的会话残留文件会在 7 天后自动清理），多个 Claude 实例互不干扰。

### Windows Terminal 标签页切换

在 Windows Terminal 中运行时，仅将窗口提到前台是不够的——用户可能已经切换到其他标签页。本项目使用 **Windows UI Automation API** 实现精确切换：

1. 检测前台窗口是否为 Windows Terminal（通过 `CASCADIA_HOSTING_WINDOW_CLASS` 窗口类名识别）
2. 枚举所有标签页项，记录发送消息时**当前选中标签页的 RuntimeId**
3. 点击通知时，找到匹配 RuntimeId 的标签页，调用 `IUIAutomationSelectionItemPattern::Select()` 切换回去

### 调用应用图标提取

通知显示的是你正在使用的应用的图标（VSCode、Cursor、JetBrains IDE 等），而不是通用图标。实现方式是在发送消息时**向上遍历进程树**：

- 跳过已知的 shell/运行时进程（cmd、powershell、bash、node、python、uv 等）
- 识别已知应用：**VSCode**、**Cursor**、**Windsurf**、**Codium**、**JetBrains IDE**（IntelliJ、WebStorm、PyCharm、Rider、GoLand、CLion）、**Windows Terminal**、**ConEmu**、**Tabby**、**WezTerm**
- 通过 `ExtractIconExW()` 提取应用图标并显示在通知中

### 窗口激活

Windows 只允许"收到最后一次输入事件"的进程切换前台窗口。点击通知本身就是这次输入，所以直接调用 `SetForegroundWindow()` 即可，不需要任何抢焦点的技巧。万一 Windows 仍然拒绝，会临时关联前台线程的输入再重试一次。

激活前会核对保存的窗口句柄是否仍属于原来的进程，句柄被系统回收复用时不会误激活无关窗口。

### 通知堆叠

多个通知垂直堆叠（Telegram 风格），互不遮挡：

- 所有通知共享类名 `ClaudeCodeToast`，通过 `EnumWindows` 相互发现；彼此之间用投递消息（PostMessage）通信，一个通知卡住不会拖累其他通知
- 每个通知在窗口上记录自己的创建时间，位置由同一显示器上比它更早的通知数量决定，任意顺序关闭都能保持紧凑
- 新通知出现在已有通知上方；某个关闭时，其他通知平滑下移
- 只有最底部的通知启动自动消失计时器；上方的通知等待
- 鼠标悬停在**任意**通知上，**所有**通知的计时器都会暂停

### 非侵入式显示

通知创建时使用 `WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED` 窗口样式：

- 永远不会抢占当前窗口的焦点
- 始终显示在所有窗口之上
- 支持平滑的淡出动画（通过 Alpha 混合实现）
- 按显示器 DPI 缩放（Per-Monitor DPI 感知），125% / 150% 缩放下依然清晰

</details>

---

<div align="center">

MIT License

</div>
