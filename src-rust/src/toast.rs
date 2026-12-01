//! The toast window: drawing, timers, hover, stacking, click-to-activate.
//!
//! Every toast is its own process with one window of class `ClaudeCodeToast`.
//! Toasts find each other with EnumWindows and coordinate with posted
//! messages, never blocking on one another.
//!
//! Stacking: each window stores its creation time in GWLP_USERDATA. A toast's
//! rank is the number of older toasts on the same monitor, and its slot is
//! `rank` toast-heights away from the taskbar edge. Ranks are recomputed when
//! another toast closes and on a slow poll, so the stack stays compact even if
//! a toast process dies. Only the rank-0 toast (nearest the taskbar) counts
//! down to its fade; hovering any toast pauses all of them.

use std::cell::RefCell;

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABE_LEFT, ABE_TOP, ABM_GETTASKBARPOS, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::assets::{self, Icon};
use crate::util::encode_wide;

// Layout at 96 DPI; scaled by the monitor's DPI.
const WIDTH: i32 = 300;
const HEIGHT: i32 = 80;
const ICON_SIZE: i32 = 48;
const ICON_PADDING: i32 = 16;
const CLOSE_SIZE: i32 = 20;
const CLOSE_MARGIN: i32 = 6;
const BORDER: i32 = 2;
const TEXT_RIGHT_MARGIN: i32 = 10;
const TITLE_TOP: i32 = 15;
const TITLE_BOTTOM: i32 = 40;
const MESSAGE_TOP: i32 = 42;
const TITLE_FONT_PX: i32 = 18;
const MESSAGE_FONT_PX: i32 = 14;
const CLOSE_FONT_PX: i32 = 16;

// COLORREF is 0x00BBGGRR.
const COLOR_BG: u32 = 0x00333333;
const COLOR_BORDER_DONE: u32 = 0x004B64B2;
const COLOR_BORDER_INPUT: u32 = 0x0000CFCF;
const COLOR_BORDER_ERROR: u32 = 0x003C3CE0;
const COLOR_TITLE: u32 = 0x00FFFFFF;
const COLOR_MESSAGE: u32 = 0x00CCCCCC;
const COLOR_CLOSE: u32 = 0x00888888;

const TIMER_HOLD: usize = 1;
const TIMER_FADE: usize = 2;
const TIMER_ANIMATE: usize = 3;
const TIMER_LAYOUT: usize = 4;

const FRAME_MS: u32 = 16;
const LAYOUT_POLL_MS: u32 = 200;
const FADE_MS: u32 = 1000;
const DEFAULT_DISPLAY_MS: u32 = 3000;
const INITIAL_ALPHA: u8 = 230;

const CLASS_NAME: PCWSTR = w!("ClaudeCodeToast");
/// Another toast closed: recompute rank and slot.
const WM_TOAST_RELAYOUT: u32 = WM_APP + 1;
/// wParam 1: pause countdown (mouse over a toast); 0: resume.
const WM_TOAST_PAUSE: u32 = WM_APP + 2;
/// Defined in the windows crate only under Win32_UI_Controls.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Visual style of a toast (border color).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Task finished (orange)
    Done,
    /// Claude needs user input (yellow)
    Input,
    /// Something failed (red)
    Error,
}

impl Kind {
    pub fn parse(s: &str) -> Kind {
        match s {
            "input" => Kind::Input,
            "error" => Kind::Error,
            _ => Kind::Done,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Done => "done",
            Kind::Input => "input",
            Kind::Error => "error",
        }
    }

    fn border_color(self) -> u32 {
        match self {
            Kind::Done => COLOR_BORDER_DONE,
            Kind::Input => COLOR_BORDER_INPUT,
            Kind::Error => COLOR_BORDER_ERROR,
        }
    }
}

pub struct ToastParams {
    pub title: String,
    pub message: String,
    pub kind: Kind,
    /// Countdown before fading; 0 = default.
    pub display_ms: u32,
    pub title_font: String,
    pub message_font: String,
    /// Exe whose icon to show; falls back to `default_icon`.
    pub caller_exe: String,
    pub default_icon: Option<std::path::PathBuf>,
    /// Window to activate on click, and its Windows Terminal tab.
    pub target: HWND,
    pub wt_runtime_id: String,
}

/// GDI font owned by the toast, deleted on drop.
struct Font(HFONT);

impl Font {
    fn new(px: i32, bold: bool, family: &str) -> Font {
        let face = encode_wide(family);
        let weight = if bold { FW_BOLD.0 } else { FW_NORMAL.0 } as i32;
        Font(unsafe {
            CreateFontW(
                px, 0, 0, 0, weight, 0, 0, 0,
                DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
                0, PCWSTR(face.as_ptr()),
            )
        })
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

struct Toast {
    title: Vec<u16>,
    message: Vec<u16>,
    kind: Kind,
    display_ms: u32,
    title_font: Font,
    message_font: Font,
    close_font: Font,
    icon: Option<Icon>,
    target: HWND,
    wt_runtime_id: String,

    // Geometry (device pixels)
    dpi: u32,
    width: i32,
    height: i32,
    monitor: HMONITOR,
    work_area: RECT,
    taskbar_edge: u32,
    created: u64,
    target_y: i32,

    // Countdown / fade
    is_bottom: bool,
    hover_paused: bool,
    mouse_inside: bool,
    holding: bool,
    fading: bool,
    alpha: u8,
}

impl Toast {
    fn px(&self, v: i32) -> i32 {
        scale(v, self.dpi)
    }

    fn close_rect(&self) -> RECT {
        let left = self.width - self.px(CLOSE_MARGIN + CLOSE_SIZE);
        let top = self.px(CLOSE_MARGIN);
        RECT { left, top, right: left + self.px(CLOSE_SIZE), bottom: top + self.px(CLOSE_SIZE) }
    }

    /// Start or stop the countdown to match the current state.
    fn sync_hold_timer(&mut self, hwnd: HWND) {
        let want = self.is_bottom && !self.hover_paused && !self.fading;
        unsafe {
            if want && !self.holding {
                SetTimer(Some(hwnd), TIMER_HOLD, self.display_ms, None);
            } else if !want && self.holding {
                let _ = KillTimer(Some(hwnd), TIMER_HOLD);
            }
        }
        self.holding = want;
    }
}

thread_local! {
    static TOAST: RefCell<Option<Toast>> = const { RefCell::new(None) };
}

/// Run `f` on the toast state. Returns None if there is no state or it is
/// already borrowed (a re-entrant message); callers treat that as a no-op.
fn with_toast<R>(f: impl FnOnce(&mut Toast) -> R) -> Option<R> {
    TOAST.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

fn scale(v: i32, dpi: u32) -> i32 {
    ((v as i64 * dpi as i64 + 48) / 96) as i32
}

fn now_filetime() -> u64 {
    let ft = unsafe { GetSystemTimePreciseAsFileTime() };
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

// --- Finding the other toasts ---

struct Peer {
    hwnd: HWND,
    created: u64,
}

/// Visible toasts other than `me` on `monitor`.
fn peers(me: HWND, monitor: HMONITOR) -> Vec<Peer> {
    struct Ctx {
        me: HWND,
        monitor: HMONITOR,
        out: Vec<Peer>,
    }

    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if hwnd != ctx.me
            && IsWindowVisible(hwnd).as_bool()
            && crate::util::get_class_name(hwnd) == "ClaudeCodeToast"
            && MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) == ctx.monitor
        {
            let created = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u64;
            ctx.out.push(Peer { hwnd, created });
        }
        TRUE
    }

    let mut ctx = Ctx { me, monitor, out: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.out
}

/// Post `msg` to every other toast (all monitors).
fn broadcast(me: HWND, msg: u32, wparam: usize) {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let (me, msg, wparam) = *(lparam.0 as *const (HWND, u32, usize));
        if hwnd != me && crate::util::get_class_name(hwnd) == "ClaudeCodeToast" {
            let _ = PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(0));
        }
        TRUE
    }
    let args = (me, msg, wparam);
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&args as *const _ as isize));
    }
}

fn is_cursor_over_toast() -> bool {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        let hwnd = WindowFromPoint(pt);
        !hwnd.is_invalid() && crate::util::get_class_name(hwnd) == "ClaudeCodeToast"
    }
}

// --- Layout ---

fn slot_y(work: &RECT, edge: u32, height: i32, rank: usize) -> i32 {
    let offset = height * rank as i32;
    if edge == ABE_TOP {
        work.top + offset
    } else {
        work.bottom - height - offset
    }
}

/// Recompute this toast's rank among its peers; move and (re)start the
/// countdown accordingly.
fn relayout(hwnd: HWND) {
    let Some((monitor, created)) = with_toast(|t| (t.monitor, t.created)) else { return };
    let mine = (created, hwnd.0 as usize);
    let rank = peers(hwnd, monitor)
        .iter()
        .filter(|p| (p.created, p.hwnd.0 as usize) < mine)
        .count();

    with_toast(|t| {
        t.is_bottom = rank == 0;
        let y = slot_y(&t.work_area, t.taskbar_edge, t.height, rank);
        if y != t.target_y {
            t.target_y = y;
            unsafe { SetTimer(Some(hwnd), TIMER_ANIMATE, FRAME_MS, None) };
        }
        t.sync_hold_timer(hwnd);
    });
}

/// One animation frame toward target_y.
fn animate(hwnd: HWND) {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
    }
    let Some(target) = with_toast(|t| t.target_y) else { return };
    let diff = target - rect.top;
    let step = match diff * 2 / 5 {
        0 => diff.signum() * diff.abs().min(2),
        s => s,
    };
    let y = if (diff - step).abs() < 4 { target } else { rect.top + step };
    unsafe {
        let _ = SetWindowPos(hwnd, None, rect.left, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        if y == target {
            let _ = KillTimer(Some(hwnd), TIMER_ANIMATE);
        }
    }
}

/// Hide, let the others close the gap, then destroy.
fn close(hwnd: HWND) {
    let hovered = with_toast(|t| t.mouse_inside) == Some(true);
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    broadcast(hwnd, WM_TOAST_RELAYOUT, 0);
    if hovered {
        // No WM_MOUSELEAVE is guaranteed once we're gone; release the pause.
        broadcast(hwnd, WM_TOAST_PAUSE, 0);
    }
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

fn set_paused(hwnd: HWND, pause: bool) {
    // A resume can arrive while the cursor already moved onto another toast.
    let pause = pause || is_cursor_over_toast();
    with_toast(|t| {
        t.hover_paused = pause;
        if pause && t.fading {
            t.fading = false;
            t.alpha = INITIAL_ALPHA;
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_FADE);
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), INITIAL_ALPHA, LWA_ALPHA);
            }
        }
        t.sync_hold_timer(hwnd);
    });
}

// --- Window procedure ---

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }

        WM_TIMER => {
            match wparam.0 {
                TIMER_HOLD => {
                    with_toast(|t| {
                        let _ = KillTimer(Some(hwnd), TIMER_HOLD);
                        t.holding = false;
                        t.fading = true;
                        SetTimer(Some(hwnd), TIMER_FADE, FRAME_MS, None);
                    });
                }
                TIMER_FADE => {
                    let done = with_toast(|t| {
                        let step = (INITIAL_ALPHA as u32 * FRAME_MS / FADE_MS).max(1) as u8;
                        t.alpha = t.alpha.saturating_sub(step);
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), t.alpha, LWA_ALPHA);
                        t.alpha == 0
                    });
                    if done == Some(true) {
                        close(hwnd);
                    }
                }
                TIMER_ANIMATE => animate(hwnd),
                TIMER_LAYOUT => {
                    relayout(hwnd);
                    // Safety net for a lost resume: unpause once no toast is hovered.
                    if with_toast(|t| t.hover_paused) == Some(true) && !is_cursor_over_toast() {
                        set_paused(hwnd, false);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            let pt = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
            let on_close = with_toast(|t| PtInRect(&t.close_rect(), pt).as_bool()).unwrap_or(true);
            if on_close {
                close(hwnd);
            } else {
                let target = with_toast(|t| (t.target, t.wt_runtime_id.clone()));
                let _ = ShowWindow(hwnd, SW_HIDE);
                if let Some((target, rid)) = target {
                    crate::activate::activate(target, &rid);
                }
                close(hwnd);
            }
            LRESULT(0)
        }

        WM_RBUTTONUP => {
            close(hwnd);
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            let entered = with_toast(|t| !std::mem::replace(&mut t.mouse_inside, true)) == Some(true);
            if entered {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                set_paused(hwnd, true);
                broadcast(hwnd, WM_TOAST_PAUSE, 1);
            }
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            with_toast(|t| t.mouse_inside = false);
            set_paused(hwnd, false);
            broadcast(hwnd, WM_TOAST_PAUSE, 0);
            LRESULT(0)
        }

        WM_TOAST_RELAYOUT => {
            relayout(hwnd);
            LRESULT(0)
        }

        WM_TOAST_PAUSE => {
            set_paused(hwnd, wparam.0 == 1);
            LRESULT(0)
        }

        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);

    with_toast(|t| {
        let fill = |rect: RECT, color: u32| {
            let brush = CreateSolidBrush(COLORREF(color));
            FillRect(hdc, &rect, brush);
            let _ = DeleteObject(brush.into());
        };
        let (w, h, b) = (t.width, t.height, t.px(BORDER));

        fill(RECT { left: 0, top: 0, right: w, bottom: h }, COLOR_BG);
        let border = t.kind.border_color();
        fill(RECT { left: 0, top: 0, right: w, bottom: b }, border);
        fill(RECT { left: 0, top: h - b, right: w, bottom: h }, border);
        fill(RECT { left: 0, top: 0, right: b, bottom: h }, border);
        fill(RECT { left: w - b, top: 0, right: w, bottom: h }, border);

        let icon_size = t.px(ICON_SIZE);
        let icon_x = t.px(ICON_PADDING);
        if let Some(icon) = &t.icon {
            let _ = DrawIconEx(hdc, icon_x, (h - icon_size) / 2, icon.0, icon_size, icon_size, 0, None, DI_NORMAL);
        }

        SetBkMode(hdc, TRANSPARENT);
        let text_left = icon_x + icon_size + t.px(ICON_PADDING);
        let text_right = w - t.px(TEXT_RIGHT_MARGIN);
        let draw = |text: &[u16], font: &Font, color: u32, mut rect: RECT, fmt: DRAW_TEXT_FORMAT| {
            SetTextColor(hdc, COLORREF(color));
            let old = SelectObject(hdc, font.0.into());
            let mut buf = text.to_vec();
            DrawTextW(hdc, &mut buf, &mut rect, fmt | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(hdc, old);
        };

        draw(
            &t.title,
            &t.title_font,
            COLOR_TITLE,
            RECT { left: text_left, top: t.px(TITLE_TOP), right: text_right, bottom: t.px(TITLE_BOTTOM) },
            DT_END_ELLIPSIS,
        );
        draw(
            &t.message,
            &t.message_font,
            COLOR_MESSAGE,
            RECT { left: text_left, top: t.px(MESSAGE_TOP), right: text_right, bottom: h - t.px(TEXT_RIGHT_MARGIN) },
            DT_END_ELLIPSIS,
        );
        let close: Vec<u16> = "\u{00D7}".encode_utf16().collect();
        draw(&close, &t.close_font, COLOR_CLOSE, t.close_rect(), DT_CENTER | DT_VCENTER);
    });

    let _ = EndPaint(hwnd, &ps);
}

// --- Entry point ---

fn taskbar_edge() -> u32 {
    let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, ..Default::default() };
    if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) } != 0 {
        abd.uEdge
    } else {
        windows::Win32::UI::Shell::ABE_BOTTOM
    }
}

/// Monitor under the cursor, its work area and effective DPI.
fn cursor_monitor() -> (HMONITOR, RECT, u32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut mi);
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (monitor, mi.rcWork, dx)
    }
}

/// Show the toast. Blocks until it is closed.
pub fn show_toast(params: ToastParams) {
    let (monitor, work_area, dpi) = cursor_monitor();
    let edge = taskbar_edge();
    let (width, height) = (scale(WIDTH, dpi), scale(HEIGHT, dpi));
    let icon_size = scale(ICON_SIZE, dpi);
    let created = now_filetime();

    let icon = assets::extract_icon(&params.caller_exe, icon_size)
        .or_else(|| params.default_icon.as_deref().and_then(|p| assets::load_icon_file(p, icon_size)));

    TOAST.with(|cell| {
        *cell.borrow_mut() = Some(Toast {
            title: params.title.encode_utf16().collect(),
            message: params.message.encode_utf16().collect(),
            kind: params.kind,
            display_ms: if params.display_ms == 0 { DEFAULT_DISPLAY_MS } else { params.display_ms },
            title_font: Font::new(scale(TITLE_FONT_PX, dpi), true, &params.title_font),
            message_font: Font::new(scale(MESSAGE_FONT_PX, dpi), false, &params.message_font),
            close_font: Font::new(scale(CLOSE_FONT_PX, dpi), true, assets::FALLBACK_FONT),
            icon,
            target: params.target,
            wt_runtime_id: params.wt_runtime_id,
            dpi,
            width,
            height,
            monitor,
            work_area,
            taskbar_edge: edge,
            created,
            target_y: 0,
            is_bottom: false,
            hover_paused: false,
            mouse_inside: false,
            holding: false,
            fading: false,
            alpha: INITIAL_ALPHA,
        });
    });

    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            lpszClassName: CLASS_NAME,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let x = if edge == ABE_LEFT { work_area.left } else { work_area.right - width };
        // Start in the outermost slot; relayout() moves it to its real one.
        let rank = peers(HWND::default(), monitor).len();
        let y = slot_y(&work_area, edge, height, rank);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
            CLASS_NAME,
            w!("Claude Code"),
            WS_POPUP,
            x, y, width, height,
            None, None, Some(instance), None,
        ) else {
            crate::debug_log!("CreateWindowExW failed");
            return;
        };

        SetWindowLongPtrW(hwnd, GWLP_USERDATA, created as isize);
        with_toast(|t| t.target_y = y);
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), INITIAL_ALPHA, LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        relayout(hwnd);
        SetTimer(Some(hwnd), TIMER_LAYOUT, LAYOUT_POLL_MS, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    TOAST.with(|cell| cell.borrow_mut().take());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_stack_away_from_taskbar() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let bottom = windows::Win32::UI::Shell::ABE_BOTTOM;
        assert_eq!(slot_y(&work, bottom, 80, 0), 960);
        assert_eq!(slot_y(&work, bottom, 80, 2), 800);
        assert_eq!(slot_y(&work, ABE_TOP, 80, 0), 0);
        assert_eq!(slot_y(&work, ABE_TOP, 80, 1), 80);
    }

    #[test]
    fn dpi_scaling() {
        assert_eq!(scale(HEIGHT, 96), 80);
        assert_eq!(scale(HEIGHT, 144), 120);
        assert_eq!(scale(WIDTH, 120), 375);
    }
}
