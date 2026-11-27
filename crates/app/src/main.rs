//! `FindIt.exe` — 2026 Native Windows 11 Fluent Instant File Search & System Tray App.
//!
//! - Zero Electron, zero WebView2, zero external crates, static CRT (`+crt-static`)
//! - Custom 2026 Binoculars multi-resolution icon (Taskbar, Title Bar, Search Pill, System Tray)
//! - Double-buffered custom-painted 2026 UI (zero 1998 gray ListView chrome, 0 flicker)
//! - Rounded search pill, filter chips, live drive chips, bold query-match highlights
//! - Full Settings dialog (General, Appearance, Search, Drives & Exclusions)

#![windows_subsystem = "windows"]

mod backend;
mod format;
mod settings_ui;
mod theme;

use backend::{FilterCategory, SearchBackend};
use findit_index::{SortField, SortOrder};
use findit_volumes::settings::{DoubleClickAction, HotkeyPreset};
use format::{format_size, format_unix_ns};
use settings_ui::show_settings_dialog;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use theme::{Palette, badge_for_entry, rgb};

// ============================================================================
// Win32 Constants & FFI Declarations
// ============================================================================

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const ES_AUTOHSCROLL: u32 = 0x0080;
const CS_DBLCLKS: u32 = 0x0008;

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_SETFOCUS: u32 = 0x0007;
const WM_KILLFOCUS: u32 = 0x0008;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_SETFONT: u32 = 0x0030;
const WM_KEYDOWN: u32 = 0x0100;
const WM_COMMAND: u32 = 0x0111;
const WM_TIMER: u32 = 0x0113;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_HOTKEY: u32 = 0x0312;
const WM_USER: u32 = 0x0400;
const WM_TRAYICON: u32 = WM_USER + 42;

const EM_SETCUEBANNER: u32 = 0x1501;
const EM_SETSEL: u32 = 0x00B1;
const EN_CHANGE: u16 = 0x0300;
const EN_SETFOCUS: u16 = 0x0100;
const EN_KILLFOCUS: u16 = 0x0200;

const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_PRIOR: usize = 0x21; // PageUp
const VK_NEXT: usize = 0x22;  // PageDown
const VK_END: usize = 0x23;
const VK_HOME: usize = 0x24;
const VK_UP: usize = 0x26;
const VK_DOWN: usize = 0x28;
const VK_SPACE: u32 = 0x20;
const VK_F: u32 = 0x46;
const VK_OEM_COMMA: usize = 0xBC;
const VK_CONTROL: i32 = 0x11;

const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;
const MOD_NOREPEAT: u32 = 0x4000;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;

const HWND_TOPMOST: isize = -1;
const HWND_NOTOPMOST: isize = -2;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOACTIVATE: u32 = 0x0010;

const ID_EDIT_SEARCH: usize = 101;
const ID_HOTKEY_SHOW: i32 = 1;
const ID_TIMER_STATUS: usize = 1;

const IDM_OPEN: u32 = 1001;
const IDM_OPEN_FOLDER: u32 = 1002;
const IDM_COPY_PATH: u32 = 1003;
const IDM_COPY_NAME: u32 = 1004;
const IDM_RESCAN: u32 = 1005;
const IDM_SETTINGS: u32 = 1006;
const IDM_TRAY_SHOW: u32 = 2001;
const IDM_TRAY_RESCAN: u32 = 2002;
const IDM_TRAY_SETTINGS: u32 = 2003;
const IDM_TRAY_EXIT: u32 = 2004;

const NIF_MESSAGE: u32 = 0x0001;
const NIF_ICON: u32 = 0x0002;
const NIF_TIP: u32 = 0x0004;
const NIM_ADD: u32 = 0x0000;
const NIM_MODIFY: u32 = 0x0001;
const NIM_DELETE: u32 = 0x0002;

const TPM_LEFTALIGN: u32 = 0x0000;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;
const MF_STRING: u32 = 0x0000;
const MF_SEPARATOR: u32 = 0x0800;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_CAPTION_COLOR: u32 = 35;

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const GWLP_USERDATA: i32 = -21;
const GWLP_WNDPROC: i32 = -4;
const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;

const SRCCOPY: u32 = 0x00CC_0020;
const TRANSPARENT: i32 = 1;
const PS_SOLID: i32 = 0;
const DT_LEFT: u32 = 0x0000_0000;
const DT_CENTER: u32 = 0x0000_0001;
const DT_RIGHT: u32 = 0x0000_0002;
const DT_VCENTER: u32 = 0x0000_0004;
const DT_SINGLELINE: u32 = 0x0000_0020;
const DT_END_ELLIPSIS: u32 = 0x0000_8000;
const DT_NOPREFIX: u32 = 0x0000_0800;
const DI_NORMAL: u32 = 0x0003;
const TME_LEAVE: u32 = 0x0000_0002;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut c_void,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: *mut c_void,
}

#[repr(C)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Rect {
    fn new(l: i32, t: i32, r: i32, b: i32) -> Self {
        Self { left: l, top: t, right: r, bottom: b }
    }
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }
    fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct PaintStruct {
    hdc: *mut c_void,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct TrackMouseEventStruct {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: *mut c_void,
    dw_hover_time: u32,
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: *mut c_void,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: *mut c_void,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: [u8; 16],
    h_balloon_icon: *mut c_void,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lpModuleName: *const u16) -> *mut c_void;
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetProcessDpiAwarenessContext(value: isize) -> i32;
    fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        dwExStyle: u32,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: u32,
        x: i32,
        y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: *mut c_void,
        hMenu: *mut c_void,
        hInstance: *mut c_void,
        lpParam: *mut c_void,
    ) -> *mut c_void;
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
    fn CallWindowProcW(
        lpPrevWndFunc: isize,
        hwnd: *mut c_void,
        msg: u32,
        w: usize,
        l: isize,
    ) -> isize;
    fn GetMessageW(lpMsg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    fn TranslateMessage(lpMsg: *const Msg) -> i32;
    fn DispatchMessageW(lpMsg: *const Msg) -> isize;
    fn PostQuitMessage(nExitCode: i32);
    fn ShowWindow(hwnd: *mut c_void, nCmdShow: i32) -> i32;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn SetFocus(hwnd: *mut c_void) -> *mut c_void;
    fn SetWindowPos(
        hwnd: *mut c_void,
        hwnd_after: *mut c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn GetClientRect(hwnd: *mut c_void, lpRect: *mut Rect) -> i32;
    fn MoveWindow(hwnd: *mut c_void, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn InvalidateRect(hwnd: *mut c_void, lpRect: *const Rect, bErase: i32) -> i32;
    fn BeginPaint(hwnd: *mut c_void, lpPaint: *mut PaintStruct) -> *mut c_void;
    fn EndPaint(hwnd: *mut c_void, lpPaint: *const PaintStruct) -> i32;
    fn FillRect(hdc: *mut c_void, lprc: *const Rect, hbr: *mut c_void) -> i32;
    fn DrawTextW(hdc: *mut c_void, lpchText: *const u16, cchText: i32, lprc: *mut Rect, format: u32) -> i32;
    fn DrawIconEx(
        hdc: *mut c_void,
        xLeft: i32,
        yTop: i32,
        hIcon: *mut c_void,
        cxWidth: i32,
        cyWidth: i32,
        istepIfAniCur: u32,
        hbrFlickerFreeDraw: *mut c_void,
        diFlags: u32,
    ) -> i32;
    fn SendMessageW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
    fn GetWindowTextLengthW(hwnd: *mut c_void) -> i32;
    fn GetWindowTextW(hwnd: *mut c_void, lpString: *mut u16, nMaxCount: i32) -> i32;
    fn SetWindowTextW(hwnd: *mut c_void, lpString: *const u16) -> i32;
    fn SetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32, dwNewLong: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32) -> isize;
    fn LoadCursorW(hInstance: *mut c_void, lpCursorName: *const u16) -> *mut c_void;
    fn LoadImageW(
        hinst: *mut c_void,
        name: *const u16,
        utype: u32,
        cx: i32,
        cy: i32,
        fuload: u32,
    ) -> *mut c_void;
    fn RegisterHotKey(hwnd: *mut c_void, id: i32, fsModifiers: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
    fn SetTimer(hwnd: *mut c_void, id: usize, elapse: u32, cb: *mut c_void) -> usize;
    fn KillTimer(hwnd: *mut c_void, id: usize) -> i32;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn CreatePopupMenu() -> *mut c_void;
    fn AppendMenuW(hMenu: *mut c_void, uFlags: u32, uIDNewItem: usize, lpNewItem: *const u16) -> i32;
    fn TrackPopupMenu(
        hMenu: *mut c_void,
        uFlags: u32,
        x: i32,
        y: i32,
        nReserved: i32,
        hwnd: *mut c_void,
        prcRect: *const Rect,
    ) -> i32;
    fn DestroyMenu(hMenu: *mut c_void) -> i32;
    fn GetCursorPos(lpPoint: *mut Point) -> i32;
    fn OpenClipboard(hwnd: *mut c_void) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
    fn CloseClipboard() -> i32;
    fn GetKeyState(nVirtKey: i32) -> i16;
    fn SetCapture(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseCapture() -> i32;
    fn TrackMouseEvent(lpEventTrack: *mut TrackMouseEventStruct) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn CreateCompatibleBitmap(hdc: *mut c_void, cx: i32, cy: i32) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn BitBlt(
        hdc: *mut c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        hdcSrc: *mut c_void,
        x1: i32,
        y1: i32,
        rop: u32,
    ) -> i32;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn CreateFontW(
        cHeight: i32,
        cWidth: i32,
        cEscapement: i32,
        cOrientation: i32,
        cWeight: i32,
        bItalic: u32,
        bUnderline: u32,
        bStrikeOut: u32,
        iCharSet: u32,
        iOutPrecision: u32,
        iClipPrecision: u32,
        iQuality: u32,
        iPitchAndFamily: u32,
        pszFaceName: *const u16,
    ) -> *mut c_void;
    fn CreateSolidBrush(color: u32) -> *mut c_void;
    fn CreatePen(iStyle: i32, cWidth: i32, color: u32) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn RoundRect(
        hdc: *mut c_void,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn Ellipse(hdc: *mut c_void, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetBkColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn GetTextExtentPoint32W(hdc: *mut c_void, lpString: *const u16, c: i32, psizl: *mut Size) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(dwMessage: u32, lpData: *mut NotifyIconDataW) -> i32;
    fn ShellExecuteW(
        hwnd: *mut c_void,
        lpOperation: *const u16,
        lpFile: *const u16,
        lpParameters: *const u16,
        lpDirectory: *const u16,
        nShowCmd: i32,
    ) -> isize;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        dwAttribute: u32,
        pvAttribute: *const c_void,
        cbAttribute: u32,
    ) -> i32;
}

// ============================================================================
// Hit-Test Regions & App State
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitTarget {
    None,
    ClearBtn,
    RescanBtn,
    SettingsBtn,
    CatChip(FilterCategory),
    DriveChip(Option<char>),
    ColHeader(SortField),
    Row(usize),
    ScrollTrack,
}

#[derive(Clone, Copy)]
struct ClickRect {
    rc: Rect,
    target: HitTarget,
}

struct AppState {
    hwnd_main: *mut c_void,
    hwnd_edit: *mut c_void,
    orig_edit_proc: isize,
    hicon_small: *mut c_void,
    palette: Palette,
    font_ui: *mut c_void,
    font_bold: *mut c_void,
    font_search: *mut c_void,
    font_small: *mut c_void,
    font_badge: *mut c_void,
    brush_edit: *mut c_void,
    edit_focused: bool,
    hotkey_label: String,
    tray_added: bool,
    force_quit: bool,
    backend: SearchBackend,
    // Virtual Grid State
    scroll_top: usize,
    selected_row: Option<usize>,
    hover_target: HitTarget,
    dragging_scroll: bool,
    tracking_mouse: bool,
    // Computed layout rects (rebuilt on layout & paint)
    search_pill_rc: Rect,
    clear_btn_rc: Rect,
    rescan_btn_rc: Rect,
    settings_btn_rc: Rect,
    header_rc: Rect,
    grid_rc: Rect,
    scroll_rc: Rect,
    status_rc: Rect,
    row_height: i32,
    click_rects: Vec<ClickRect>,
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_to_clipboard(hwnd: *mut c_void, text: &str) {
    let w = wide_z(text);
    let bytes = w.len() * 2;
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !hmem.is_null() {
            let dst = GlobalLock(hmem);
            if !dst.is_null() {
                ptr::copy_nonoverlapping(w.as_ptr().cast::<u8>(), dst.cast::<u8>(), bytes);
                GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, hmem);
            }
        }
        CloseClipboard();
    }
}

fn open_path(hwnd: *mut c_void, path: &str) {
    unsafe {
        ShellExecuteW(
            hwnd,
            wide_z("open").as_ptr(),
            wide_z(path).as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOW,
        );
    }
}

fn open_in_explorer(hwnd: *mut c_void, path: &str) {
    unsafe {
        ShellExecuteW(
            hwnd,
            wide_z("open").as_ptr(),
            wide_z("explorer.exe").as_ptr(),
            wide_z(&format!("/select,\"{path}\"")).as_ptr(),
            ptr::null(),
            SW_SHOW,
        );
    }
}

fn draw_round_box(hdc: *mut c_void, rc: Rect, radius: i32, fill: u32, border: u32, border_w: i32) {
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, border_w, border);
        let old_br = SelectObject(hdc, br);
        let old_pen = SelectObject(hdc, pen);
        RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        DeleteObject(br);
        DeleteObject(pen);
    }
}

fn fill_solid(hdc: *mut c_void, rc: Rect, color: u32) {
    unsafe {
        let br = CreateSolidBrush(color);
        FillRect(hdc, &rc, br);
        DeleteObject(br);
    }
}

fn draw_text(hdc: *mut c_void, font: *mut c_void, color: u32, text: &str, mut rc: Rect, flags: u32) {
    if text.is_empty() || rc.width() <= 0 {
        return;
    }
    let w: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let old = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        SetBkMode(hdc, TRANSPARENT);
        DrawTextW(hdc, w.as_ptr(), w.len() as i32, &mut rc, flags | DT_NOPREFIX);
        SelectObject(hdc, old);
    }
}

fn measure_text_w(hdc: *mut c_void, font: *mut c_void, text: &str) -> i32 {
    let w: Vec<u16> = text.encode_utf16().collect();
    let mut sz = Size::default();
    unsafe {
        let old = SelectObject(hdc, font);
        GetTextExtentPoint32W(hdc, w.as_ptr(), w.len() as i32, &mut sz);
        SelectObject(hdc, old);
    }
    sz.cx
}

fn format_commas(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        let rem = s.len() - i;
        if i > 0 && rem % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

impl AppState {
    fn dpi(&self) -> i32 {
        unsafe { GetDpiForWindow(self.hwnd_main) }.max(96) as i32
    }

    fn sc(&self, px: i32) -> i32 {
        (px * self.dpi()) / 96
    }

    fn rebuild_fonts_and_theme(&mut self) {
        self.palette = Palette::for_mode(self.backend.settings.theme);
        let dark_val: i32 = if self.palette.dark { 1 } else { 0 };
        let corner_round: u32 = 2;
        unsafe {
            DwmSetWindowAttribute(
                self.hwnd_main,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const i32).cast(),
                4,
            );
            DwmSetWindowAttribute(
                self.hwnd_main,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner_round as *const u32).cast(),
                4,
            );
            DwmSetWindowAttribute(
                self.hwnd_main,
                DWMWA_CAPTION_COLOR,
                (&self.palette.bg as *const u32).cast(),
                4,
            );
            let z = if self.backend.settings.always_on_top {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            SetWindowPos(
                self.hwnd_main,
                z as *mut c_void,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }

        for f in [
            &mut self.font_ui,
            &mut self.font_bold,
            &mut self.font_search,
            &mut self.font_small,
            &mut self.font_badge,
            &mut self.brush_edit,
        ] {
            if !f.is_null() {
                unsafe { DeleteObject(*f); }
                *f = ptr::null_mut();
            }
        }

        let base = self.backend.settings.font_size.clamp(12, 18);
        let face = wide_z("Segoe UI Variable Text");
        unsafe {
            self.font_ui = CreateFontW(-self.sc(base), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            self.font_bold = CreateFontW(-self.sc(base), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            self.font_search = CreateFontW(-self.sc(base + 2), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            self.font_small = CreateFontW(-self.sc((base - 2).max(11)), 0, 0, 0, 500, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            self.font_badge = CreateFontW(-self.sc(10), 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            self.brush_edit = CreateSolidBrush(self.palette.surface);
            if !self.hwnd_edit.is_null() {
                SendMessageW(self.hwnd_edit, WM_SETFONT, self.font_search as usize, 1);
            }
        }
        self.row_height = self.sc((base + 21).max(34));
    }

    fn register_configured_hotkey(&mut self) {
        unsafe {
            UnregisterHotKey(self.hwnd_main, ID_HOTKEY_SHOW);
        }
        let preset = self.backend.settings.hotkey;
        let try_reg = |mods: u32, vk: u32| -> bool {
            unsafe { RegisterHotKey(self.hwnd_main, ID_HOTKEY_SHOW, mods | MOD_NOREPEAT, vk) != 0 }
        };
        self.hotkey_label = match preset {
            HotkeyPreset::Disabled => "Off".to_string(),
            HotkeyPreset::AltSpace => {
                if try_reg(MOD_ALT, VK_SPACE) {
                    "Alt+Space".to_string()
                } else if try_reg(MOD_CONTROL | MOD_ALT, VK_F) {
                    "Ctrl+Alt+F".to_string()
                } else {
                    "Off".to_string()
                }
            }
            HotkeyPreset::CtrlAltF => {
                if try_reg(MOD_CONTROL | MOD_ALT, VK_F) {
                    "Ctrl+Alt+F".to_string()
                } else {
                    "Off".to_string()
                }
            }
            HotkeyPreset::CtrlShiftF => {
                if try_reg(MOD_CONTROL | MOD_SHIFT, VK_F) {
                    "Ctrl+Shift+F".to_string()
                } else {
                    "Off".to_string()
                }
            }
            HotkeyPreset::WinShiftF => {
                if try_reg(MOD_WIN | MOD_SHIFT, VK_F) {
                    "Win+Shift+F".to_string()
                } else {
                    "Off".to_string()
                }
            }
        };
        self.update_tray_tooltip();
    }

    fn layout(&mut self) {
        let mut rc = Rect::default();
        unsafe { GetClientRect(self.hwnd_main, &mut rc); }
        let w = rc.width().max(320);
        let h = rc.height().max(240);

        let pad = self.sc(16);
        let top_h = self.sc(44);
        let btn_settings_w = self.sc(96);
        let btn_rescan_w = self.sc(90);
        let gap = self.sc(8);

        self.settings_btn_rc = Rect::new(w - pad - btn_settings_w, pad, w - pad, pad + top_h);
        self.rescan_btn_rc = Rect::new(
            self.settings_btn_rc.left - gap - btn_rescan_w,
            pad,
            self.settings_btn_rc.left - gap,
            pad + top_h,
        );
        self.search_pill_rc = Rect::new(pad, pad, self.rescan_btn_rc.left - gap, pad + top_h);

        let clear_sz = self.sc(24);
        self.clear_btn_rc = Rect::new(
            self.search_pill_rc.right - clear_sz - self.sc(10),
            self.search_pill_rc.top + (top_h - clear_sz) / 2,
            self.search_pill_rc.right - self.sc(10),
            self.search_pill_rc.top + (top_h + clear_sz) / 2,
        );

        // Position borderless EDIT seamlessly inside the rounded search pill.
        let edit_left = self.search_pill_rc.left + self.sc(42);
        let edit_right = self.clear_btn_rc.left - self.sc(6);
        let edit_h = self.sc(self.backend.settings.font_size + 10);
        let edit_top = self.search_pill_rc.top + (top_h - edit_h) / 2 + self.sc(1);
        unsafe {
            MoveWindow(
                self.hwnd_edit,
                edit_left,
                edit_top,
                (edit_right - edit_left).max(40),
                edit_h,
                1,
            );
        }

        let chips_y = self.search_pill_rc.bottom + self.sc(10);
        let chips_h = self.sc(28);
        let header_y = chips_y + chips_h + self.sc(10);
        let header_h = self.sc(32);
        let status_h = self.sc(30);
        let scroll_w = self.sc(12);

        self.header_rc = Rect::new(pad, header_y, w - pad, header_y + header_h);
        self.status_rc = Rect::new(0, h - status_h, w, h);
        self.grid_rc = Rect::new(pad, self.header_rc.bottom, w - pad - scroll_w, self.status_rc.top - self.sc(4));
        self.scroll_rc = Rect::new(self.grid_rc.right, self.grid_rc.top, w - pad, self.grid_rc.bottom);
    }

    fn visible_rows(&self) -> usize {
        (self.grid_rc.height() / self.row_height.max(1)).max(1) as usize
    }

    fn max_scroll(&self) -> usize {
        self.backend.total_matches.saturating_sub(self.visible_rows())
    }

    fn clamp_scroll(&mut self) {
        let max = self.max_scroll();
        if self.scroll_top > max {
            self.scroll_top = max;
        }
    }

    fn ensure_selected_visible(&mut self) {
        let Some(sel) = self.selected_row else {
            return;
        };
        let vis = self.visible_rows();
        if sel < self.scroll_top {
            self.scroll_top = sel;
        } else if sel >= self.scroll_top + vis {
            self.scroll_top = sel + 1 - vis;
        }
        self.clamp_scroll();
    }

    fn invalidate(&self) {
        unsafe { InvalidateRect(self.hwnd_main, ptr::null(), 0); }
    }

    fn run_edit_query(&mut self) {
        let len = unsafe { GetWindowTextLengthW(self.hwnd_edit) }.max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let got = unsafe { GetWindowTextW(self.hwnd_edit, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
        let q = String::from_utf16_lossy(&buf[..got]);
        self.backend.run_query(&q);
        self.scroll_top = 0;
        self.selected_row = if self.backend.total_matches > 0 { Some(0) } else { None };
        self.invalidate();
    }

    fn open_row_by_settings(&mut self, row_idx: usize) {
        if let Some(row) = self.backend.get_row(row_idx).cloned() {
            match self.backend.settings.double_click_action {
                DoubleClickAction::OpenFile => open_path(self.hwnd_main, &row.full_path()),
                DoubleClickAction::OpenFolder => open_in_explorer(self.hwnd_main, &row.full_path()),
            }
        }
    }

    fn open_settings(&mut self) {
        self.backend.refresh_status();
        let outcome = show_settings_dialog(
            self.hwnd_main,
            &self.backend.settings,
            &self.backend.mounted_drives,
            self.palette,
        );
        if outcome.saved {
            self.backend.apply_settings(outcome.settings, outcome.rebuild_requested);
            self.rebuild_fonts_and_theme();
            self.register_configured_hotkey();
            self.layout();
            self.clamp_scroll();
            self.invalidate();
        }
    }

    fn show_and_focus(&self) {
        unsafe {
            ShowWindow(self.hwnd_main, SW_RESTORE);
            ShowWindow(self.hwnd_main, SW_SHOW);
            SetForegroundWindow(self.hwnd_main);
            SetFocus(self.hwnd_edit);
            SendMessageW(self.hwnd_edit, EM_SETSEL, 0, -1);
        }
    }

    fn add_tray_icon(&mut self) {
        let mut nid: NotifyIconDataW = unsafe { std::mem::zeroed() };
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = self.hwnd_main;
        nid.u_id = 1;
        nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.u_callback_message = WM_TRAYICON;
        nid.h_icon = self.hicon_small;
        let tip = format!("Find It — Instant File Search ({})", self.hotkey_label);
        for (dst, src) in nid.sz_tip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        if unsafe { Shell_NotifyIconW(NIM_ADD, &mut nid) } != 0 {
            self.tray_added = true;
        }
    }

    fn update_tray_tooltip(&self) {
        if !self.tray_added {
            return;
        }
        let mut nid: NotifyIconDataW = unsafe { std::mem::zeroed() };
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = self.hwnd_main;
        nid.u_id = 1;
        nid.u_flags = NIF_TIP;
        let tip = format!("Find It — Instant File Search ({})", self.hotkey_label);
        for (dst, src) in nid.sz_tip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &mut nid); }
    }

    fn remove_tray_icon(&mut self) {
        if !self.tray_added {
            return;
        }
        let mut nid: NotifyIconDataW = unsafe { std::mem::zeroed() };
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = self.hwnd_main;
        nid.u_id = 1;
        unsafe { Shell_NotifyIconW(NIM_DELETE, &mut nid); }
        self.tray_added = false;
    }

    fn column_widths(&self) -> (i32, i32, i32, i32) {
        let total = self.grid_rc.width().max(200);
        let size_w = if self.backend.settings.show_size_col { self.sc(92) } else { 0 };
        let date_w = if self.backend.settings.show_date_col { self.sc(138) } else { 0 };
        let rem = (total - size_w - date_w).max(160);
        let name_w = (rem * 42) / 100;
        let path_w = rem - name_w;
        (name_w, path_w, size_w, date_w)
    }

    fn paint(&mut self) {
        let mut ps: PaintStruct = unsafe { std::mem::zeroed() };
        let hdc_win = unsafe { BeginPaint(self.hwnd_main, &mut ps) };
        let mut rc = Rect::default();
        unsafe { GetClientRect(self.hwnd_main, &mut rc); }
        let w = rc.width().max(1);
        let h = rc.height().max(1);

        // Full offscreen double-buffer for 0 flicker.
        let hdc = unsafe { CreateCompatibleDC(hdc_win) };
        let bmp = unsafe { CreateCompatibleBitmap(hdc_win, w, h) };
        let old_bmp = unsafe { SelectObject(hdc, bmp) };

        let pal = self.palette;
        self.click_rects.clear();

        // 1. Window Canvas
        fill_solid(hdc, rc, pal.bg);

        // 2. Top Search Pill
        let pill_border = if self.edit_focused { pal.border_focus } else { pal.border };
        let pill_bw = if self.edit_focused { 2 } else { 1 };
        draw_round_box(hdc, self.search_pill_rc, self.sc(12), pal.surface, pill_border, pill_bw);

        // Draw crisp Binoculars icon inside left of Search Pill
        let ico_sz = self.sc(20);
        let ico_x = self.search_pill_rc.left + self.sc(13);
        let ico_y = self.search_pill_rc.top + (self.search_pill_rc.height() - ico_sz) / 2;
        if !self.hicon_small.is_null() {
            unsafe {
                DrawIconEx(hdc, ico_x, ico_y, self.hicon_small, ico_sz, ico_sz, 0, ptr::null_mut(), DI_NORMAL);
            }
        }

        // Clear '×' button inside right of Search Pill (only when query non-empty)
        if !self.backend.current_query.is_empty() {
            let hov = self.hover_target == HitTarget::ClearBtn;
            if hov {
                draw_round_box(hdc, self.clear_btn_rc, self.sc(12), pal.surface_hover, pal.surface_hover, 1);
            }
            draw_text(
                hdc,
                self.font_bold,
                if hov { pal.text } else { pal.text_secondary },
                "×",
                self.clear_btn_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            self.click_rects.push(ClickRect { rc: self.clear_btn_rc, target: HitTarget::ClearBtn });
        }

        // Top-right Action Pills: Rescan & Settings
        for (btn_rc, label, target) in [
            (self.rescan_btn_rc, "↻  Rescan", HitTarget::RescanBtn),
            (self.settings_btn_rc, "⚙  Settings", HitTarget::SettingsBtn),
        ] {
            let hov = self.hover_target == target;
            draw_round_box(
                hdc,
                btn_rc,
                self.sc(10),
                if hov { pal.surface_hover } else { pal.surface },
                if hov { pal.border_focus } else { pal.border },
                1,
            );
            draw_text(
                hdc,
                self.font_small,
                pal.text,
                label,
                btn_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            self.click_rects.push(ClickRect { rc: btn_rc, target });
        }

        // 3. Filter Chips + Live Drive Chips Strip
        let chips_y = self.search_pill_rc.bottom + self.sc(10);
        let chips_h = self.sc(26);
        let mut cx = self.sc(16);
        let chip_pad_x = self.sc(11);
        let chip_gap = self.sc(6);

        for &cat in FilterCategory::ALL {
            let tw = measure_text_w(hdc, self.font_small, cat.label());
            let cw = tw + chip_pad_x * 2;
            if cx + cw > w - self.sc(16) {
                break;
            }
            let crc = Rect::new(cx, chips_y, cx + cw, chips_y + chips_h);
            let active = self.backend.category == cat;
            let hov = self.hover_target == HitTarget::CatChip(cat);
            let (bg, fg, brd) = if active {
                (pal.chip_active_bg, pal.chip_active_text, pal.accent)
            } else if hov {
                (pal.chip_hover, pal.text, pal.border)
            } else {
                (pal.chip_bg, pal.text_secondary, pal.border)
            };
            draw_round_box(hdc, crc, self.sc(13), bg, brd, 1);
            draw_text(hdc, self.font_small, fg, cat.label(), crc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            self.click_rects.push(ClickRect { rc: crc, target: HitTarget::CatChip(cat) });
            cx += cw + chip_gap;
        }

        // Divider + Dynamic Drive Chips (`All Drives`, `C:`, `D:`, `E:`, `F:`...)
        let div_x = cx + self.sc(4);
        if div_x + self.sc(70) < w - self.sc(16) {
            fill_solid(hdc, Rect::new(div_x, chips_y + self.sc(4), div_x + 1, chips_y + chips_h - self.sc(4)), pal.border);
            cx = div_x + self.sc(10);

            let mut drive_chips: Vec<(Option<char>, String)> = vec![(None, "All Drives".to_string())];
            for d in &self.backend.mounted_drives {
                if self.backend.settings.is_drive_enabled(d.drive_letter) {
                    let tag = if d.fs_name.eq_ignore_ascii_case("APFS") || d.fs_name.eq_ignore_ascii_case("HFS+") {
                        format!("{}: ({})", d.drive_letter, d.fs_name)
                    } else {
                        format!("{}:", d.drive_letter)
                    };
                    drive_chips.push((Some(d.drive_letter), tag));
                }
            }

            for (drv_opt, label) in drive_chips {
                let tw = measure_text_w(hdc, self.font_small, &label);
                let cw = tw + chip_pad_x * 2;
                if cx + cw > w - self.sc(16) {
                    break;
                }
                let crc = Rect::new(cx, chips_y, cx + cw, chips_y + chips_h);
                let active = self.backend.drive_filter == drv_opt;
                let hov = self.hover_target == HitTarget::DriveChip(drv_opt);
                let (bg, fg, brd) = if active {
                    (pal.chip_active_bg, pal.chip_active_text, pal.accent)
                } else if hov {
                    (pal.chip_hover, pal.text, pal.border)
                } else {
                    (pal.chip_bg, pal.text_secondary, pal.border)
                };
                draw_round_box(hdc, crc, self.sc(13), bg, brd, 1);
                draw_text(hdc, self.font_small, fg, &label, crc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                self.click_rects.push(ClickRect { rc: crc, target: HitTarget::DriveChip(drv_opt) });
                cx += cw + chip_gap;
            }
        }

        // 4. Elevated Result Table Container Card
        let table_card = Rect::new(
            self.header_rc.left,
            self.header_rc.top,
            self.scroll_rc.right,
            self.grid_rc.bottom,
        );
        draw_round_box(hdc, table_card, self.sc(10), pal.surface, pal.border, 1);

        // Flat Modern Column Header Bar
        let hdr_inner = Rect::new(
            table_card.left + 1,
            table_card.top + 1,
            table_card.right - 1,
            self.header_rc.bottom,
        );
        fill_solid(hdc, hdr_inner, pal.header_bg);
        fill_solid(hdc, Rect::new(hdr_inner.left, hdr_inner.bottom - 1, hdr_inner.right, hdr_inner.bottom), pal.border);

        let (name_w, path_w, size_w, date_w) = self.column_widths();
        let x_name = self.grid_rc.left;
        let x_path = x_name + name_w;
        let x_size = x_path + path_w;
        let x_date = x_size + size_w;

        let arrow = |f: SortField| -> &'static str {
            if self.backend.sort_field == f {
                match self.backend.sort_order {
                    SortOrder::Asc => "  ▲",
                    SortOrder::Desc => "  ▼",
                }
            } else {
                ""
            }
        };

        let mut cols: Vec<(Rect, String, SortField, u32)> = vec![
            (Rect::new(x_name, hdr_inner.top, x_path, hdr_inner.bottom - 1), format!("Name{}", arrow(SortField::Name)), SortField::Name, DT_LEFT),
            (Rect::new(x_path, hdr_inner.top, x_size, hdr_inner.bottom - 1), format!("Path{}", arrow(SortField::Path)), SortField::Path, DT_LEFT),
        ];
        if size_w > 0 {
            cols.push((Rect::new(x_size, hdr_inner.top, x_date, hdr_inner.bottom - 1), format!("Size{}", arrow(SortField::Size)), SortField::Size, DT_RIGHT));
        }
        if date_w > 0 {
            cols.push((Rect::new(x_date, hdr_inner.top, self.grid_rc.right, hdr_inner.bottom - 1), format!("Date Modified{}", arrow(SortField::DateModified)), SortField::DateModified, DT_LEFT));
        }
        for (crc, title, field, align) in cols {
            let hov = self.hover_target == HitTarget::ColHeader(field);
            if hov {
                fill_solid(hdc, crc, pal.surface_hover);
            }
            let text_rc = Rect::new(crc.left + self.sc(12), crc.top, crc.right - self.sc(10), crc.bottom);
            let col_color = if self.backend.sort_field == field { pal.accent_text } else { pal.text_secondary };
            draw_text(hdc, self.font_small, col_color, &title, text_rc, align | DT_VCENTER | DT_SINGLELINE);
            self.click_rects.push(ClickRect { rc: crc, target: HitTarget::ColHeader(field) });
        }

        // 5. Virtual Result Rows
        let vis = self.visible_rows();
        let total = self.backend.total_matches;
        let needle_lower: String = self
            .backend
            .current_query
            .split_whitespace()
            .find(|t| !t.starts_with('!') && !t.contains(':') && !t.contains('*') && !t.contains('?'))
            .unwrap_or("")
            .to_lowercase();

        if total == 0 {
            let empty_msg = if self.backend.status.indexing {
                "Scanning drives in background — results will appear automatically..."
            } else if self.backend.current_query.is_empty() {
                "Type to search instantly across all drives"
            } else {
                "No matching files or folders"
            };
            draw_text(
                hdc,
                self.font_ui,
                pal.text_muted,
                empty_msg,
                self.grid_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            let rh = self.row_height;
            for i in 0..vis {
                let row_idx = self.scroll_top + i;
                if row_idx >= total {
                    break;
                }
                let y0 = self.grid_rc.top + (i as i32) * rh;
                let y1 = (y0 + rh).min(self.grid_rc.bottom - 1);
                if y1 <= y0 {
                    break;
                }
                let row_rc = Rect::new(self.grid_rc.left + 4, y0 + 1, self.grid_rc.right - 2, y1 - 1);
                let is_sel = self.selected_row == Some(row_idx);
                let is_hov = self.hover_target == HitTarget::Row(row_idx);

                if is_sel {
                    draw_round_box(hdc, row_rc, self.sc(6), pal.row_selected, pal.row_selected, 1);
                    // Crisp cyan left selection indicator pill
                    let bar = Rect::new(row_rc.left + 2, row_rc.top + self.sc(6), row_rc.left + self.sc(5), row_rc.bottom - self.sc(6));
                    draw_round_box(hdc, bar, self.sc(3), pal.accent, pal.accent, 1);
                } else if is_hov {
                    draw_round_box(hdc, row_rc, self.sc(6), pal.row_hover, pal.row_hover, 1);
                }

                if let Some(row) = self.backend.get_row(row_idx).cloned() {
                    // Color-coded modern file/folder badge
                    let (badge_col, badge_txt) = badge_for_entry(&row.name, row.is_dir);
                    let bw = self.sc(34);
                    let bh = self.sc(18);
                    let bx = x_name + self.sc(12);
                    let by = y0 + (rh - bh) / 2;
                    let brc = Rect::new(bx, by, bx + bw, by + bh);
                    draw_round_box(hdc, brc, self.sc(5), badge_col, badge_col, 1);
                    draw_text(hdc, self.font_badge, rgb(255, 255, 255), badge_txt, brc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

                    // Filename (with accent-highlighted matching substring!)
                    let name_left = brc.right + self.sc(10);
                    let name_rc = Rect::new(name_left, y0, x_path - self.sc(8), y1);
                    let name_drawn_hi = if !needle_lower.is_empty() && row.name.is_ascii() {
                        let lower = row.name.to_ascii_lowercase();
                        if let Some(pos) = lower.find(&needle_lower) {
                            let pre = &row.name[..pos];
                            let hit = &row.name[pos..pos + needle_lower.len()];
                            let post = &row.name[pos + needle_lower.len()..];
                            let mut cur_x = name_rc.left;
                            if !pre.is_empty() {
                                let w1 = measure_text_w(hdc, self.font_ui, pre);
                                draw_text(hdc, self.font_ui, pal.text, pre, Rect::new(cur_x, y0, name_rc.right, y1), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                                cur_x += w1;
                            }
                            if cur_x < name_rc.right {
                                let w2 = measure_text_w(hdc, self.font_bold, hit);
                                draw_text(hdc, self.font_bold, pal.accent_text, hit, Rect::new(cur_x, y0, name_rc.right, y1), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                                cur_x += w2;
                            }
                            if !post.is_empty() && cur_x < name_rc.right {
                                draw_text(hdc, self.font_ui, pal.text, post, Rect::new(cur_x, y0, name_rc.right, y1), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                            }
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if !name_drawn_hi {
                        draw_text(hdc, self.font_ui, pal.text, &row.name, name_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                    }

                    // Path column
                    let path_rc = Rect::new(x_path + self.sc(12), y0, x_size - self.sc(8), y1);
                    draw_text(hdc, self.font_ui, pal.text_secondary, &row.parent_path, path_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

                    // Size column
                    if size_w > 0 {
                        let sz_str = format_size(row.size, row.is_dir);
                        let sz_rc = Rect::new(x_size + self.sc(4), y0, x_date - self.sc(10), y1);
                        draw_text(hdc, self.font_small, pal.text_secondary, &sz_str, sz_rc, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                    }

                    // Date Modified column
                    if date_w > 0 {
                        let dt_str = format_unix_ns(row.mtime_ns);
                        let dt_rc = Rect::new(x_date + self.sc(12), y0, self.grid_rc.right - self.sc(6), y1);
                        draw_text(hdc, self.font_small, pal.text_muted, &dt_str, dt_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                    }
                }

                self.click_rects.push(ClickRect { rc: row_rc, target: HitTarget::Row(row_idx) });
            }
        }

        // 6. Slim 2026 Custom Scrollbar
        if total > vis {
            let track = Rect::new(self.scroll_rc.left + 2, self.scroll_rc.top + 4, self.scroll_rc.right - 2, self.scroll_rc.bottom - 4);
            fill_solid(hdc, track, pal.scroll_track);
            let th = ((track.height() as f64) * (vis as f64 / total as f64)).max(self.sc(28) as f64) as i32;
            let max_s = (total - vis).max(1) as f64;
            let ratio = (self.scroll_top as f64 / max_s).clamp(0.0, 1.0);
            let ty = track.top + ((track.height() - th) as f64 * ratio) as i32;
            let thumb = Rect::new(track.left + 1, ty, track.right - 1, (ty + th).min(track.bottom));
            draw_round_box(hdc, thumb, self.sc(6), pal.scroll_thumb, pal.scroll_thumb, 1);
            self.click_rects.push(ClickRect { rc: self.scroll_rc, target: HitTarget::ScrollTrack });
        }

        // 7. Modern 2026 Bottom Status Bar
        fill_solid(hdc, self.status_rc, pal.bg);
        let st = &self.backend.status;
        let dot_col = if st.indexing { pal.status_warn } else { pal.status_ok };
        let dot_sz = self.sc(8);
        let dot_x = self.sc(18);
        let dot_y = self.status_rc.top + (self.status_rc.height() - dot_sz) / 2;
        unsafe {
            let br = CreateSolidBrush(dot_col);
            let pen = CreatePen(PS_SOLID, 1, dot_col);
            let ob = SelectObject(hdc, br);
            let op = SelectObject(hdc, pen);
            Ellipse(hdc, dot_x, dot_y, dot_x + dot_sz, dot_y + dot_sz);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(br);
            DeleteObject(pen);
        }

        let mode_str = if self.backend.using_service {
            if st.indexing { "FindItService · Indexing drives..." } else { "FindItService" }
        } else if st.indexing {
            "Local Mode · Scanning all drives..."
        } else {
            "Local Mode"
        };
        let ms = self.backend.last_elapsed_us as f64 / 1000.0;
        let left_status = format!(
            "{} matches ({ms:.2} ms)   ·   {} items across {} drives   ·   {mode_str}",
            format_commas(self.backend.total_matches),
            format_commas(st.alive_entries),
            st.online_volumes.max(self.backend.indexed_drives.len()),
        );
        draw_text(
            hdc,
            self.font_small,
            pal.text_secondary,
            &left_status,
            Rect::new(dot_x + dot_sz + self.sc(8), self.status_rc.top, w - self.sc(150), self.status_rc.bottom),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let right_status = format!("Hotkey: {}  ·  Ctrl+, Settings", self.hotkey_label);
        draw_text(
            hdc,
            self.font_small,
            pal.text_muted,
            &right_status,
            Rect::new(w - self.sc(230), self.status_rc.top, w - self.sc(16), self.status_rc.bottom),
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );

        // Blit offscreen frame to screen in 1 instant call.
        unsafe {
            BitBlt(hdc_win, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
            SelectObject(hdc, old_bmp);
            DeleteObject(bmp);
            DeleteDC(hdc);
            EndPaint(self.hwnd_main, &ps);
        }
    }

    fn hit_test(&self, x: i32, y: i32) -> HitTarget {
        for cr in self.click_rects.iter().rev() {
            if cr.rc.contains(x, y) {
                return cr.target;
            }
        }
        HitTarget::None
    }

    fn scroll_to_mouse_y(&mut self, y: i32) {
        let h = self.scroll_rc.height().max(1) as f64;
        let ratio = ((y - self.scroll_rc.top) as f64 / h).clamp(0.0, 1.0);
        self.scroll_top = (ratio * self.max_scroll() as f64).round() as usize;
        self.clamp_scroll();
        self.invalidate();
    }

    fn show_row_context_menu(&mut self, row_idx: usize) {
        let Some(row) = self.backend.get_row(row_idx).cloned() else {
            return;
        };
        let mut pt = Point::default();
        unsafe {
            GetCursorPos(&mut pt);
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, IDM_OPEN as usize, wide_z("Open").as_ptr());
            AppendMenuW(menu, MF_STRING, IDM_OPEN_FOLDER as usize, wide_z("Open Folder in Explorer").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING, IDM_COPY_PATH as usize, wide_z("Copy Full Path").as_ptr());
            AppendMenuW(menu, MF_STRING, IDM_COPY_NAME as usize, wide_z("Copy Name").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING, IDM_RESCAN as usize, wide_z("Rescan All Drives").as_ptr());
            AppendMenuW(menu, MF_STRING, IDM_SETTINGS as usize, wide_z("Settings...").as_ptr());
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd_main,
                ptr::null(),
            ) as u32;
            DestroyMenu(menu);
            match cmd {
                IDM_OPEN => open_path(self.hwnd_main, &row.full_path()),
                IDM_OPEN_FOLDER => open_in_explorer(self.hwnd_main, &row.full_path()),
                IDM_COPY_PATH => copy_to_clipboard(self.hwnd_main, &row.full_path()),
                IDM_COPY_NAME => copy_to_clipboard(self.hwnd_main, &row.name),
                IDM_RESCAN => {
                    self.backend.trigger_rescan(false);
                    self.backend.refresh_status();
                    self.invalidate();
                }
                IDM_SETTINGS => self.open_settings(),
                _ => {}
            }
        }
    }

    fn show_tray_context_menu(&mut self) {
        let mut pt = Point::default();
        unsafe {
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd_main);
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, IDM_TRAY_SHOW as usize, wide_z("Open Find It").as_ptr());
            AppendMenuW(menu, MF_STRING, IDM_TRAY_RESCAN as usize, wide_z("Rescan All Drives").as_ptr());
            AppendMenuW(menu, MF_STRING, IDM_TRAY_SETTINGS as usize, wide_z("Settings...").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING, IDM_TRAY_EXIT as usize, wide_z("Exit Find It").as_ptr());
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd_main,
                ptr::null(),
            ) as u32;
            DestroyMenu(menu);
            match cmd {
                IDM_TRAY_SHOW => self.show_and_focus(),
                IDM_TRAY_RESCAN => {
                    self.backend.trigger_rescan(false);
                    self.backend.refresh_status();
                    self.invalidate();
                }
                IDM_TRAY_SETTINGS => {
                    self.show_and_focus();
                    self.open_settings();
                }
                IDM_TRAY_EXIT => {
                    self.force_quit = true;
                    DestroyWindow(self.hwnd_main);
                }
                _ => {}
            }
        }
    }

    fn handle_nav_key(&mut self, vk: usize) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL) } < 0;
        if ctrl && vk == VK_OEM_COMMA {
            self.open_settings();
            return true;
        }
        if ctrl && vk == VK_F as usize {
            unsafe {
                SetFocus(self.hwnd_edit);
                SendMessageW(self.hwnd_edit, EM_SETSEL, 0, -1);
            }
            return true;
        }
        let total = self.backend.total_matches;
        match vk {
            VK_DOWN => {
                if total > 0 {
                    let next = match self.selected_row {
                        Some(cur) => (cur + 1).min(total - 1),
                        None => 0,
                    };
                    self.selected_row = Some(next);
                    self.ensure_selected_visible();
                    self.invalidate();
                }
                true
            }
            VK_UP => {
                if total > 0 {
                    let prev = match self.selected_row {
                        Some(cur) => cur.saturating_sub(1),
                        None => 0,
                    };
                    self.selected_row = Some(prev);
                    self.ensure_selected_visible();
                    self.invalidate();
                }
                true
            }
            VK_NEXT => {
                if total > 0 {
                    let step = self.visible_rows();
                    let next = self.selected_row.unwrap_or(0).saturating_add(step).min(total - 1);
                    self.selected_row = Some(next);
                    self.ensure_selected_visible();
                    self.invalidate();
                }
                true
            }
            VK_PRIOR => {
                if total > 0 {
                    let step = self.visible_rows();
                    let prev = self.selected_row.unwrap_or(0).saturating_sub(step);
                    self.selected_row = Some(prev);
                    self.ensure_selected_visible();
                    self.invalidate();
                }
                true
            }
            VK_RETURN => {
                if let Some(sel) = self.selected_row.or(if total > 0 { Some(0) } else { None }) {
                    self.open_row_by_settings(sel);
                }
                true
            }
            VK_ESCAPE => {
                if !self.backend.current_query.is_empty() {
                    unsafe { SetWindowTextW(self.hwnd_edit, wide_z("").as_ptr()); }
                } else if self.backend.settings.close_to_tray && self.tray_added {
                    unsafe { ShowWindow(self.hwnd_main, SW_HIDE); }
                }
                true
            }
            _ => false,
        }
    }
}

// ============================================================================
// Window Procedures
// ============================================================================

unsafe extern "system" fn edit_subclass_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppState;
    if !state_ptr.is_null() {
        let state = unsafe { &mut *state_ptr };
        if msg == WM_KEYDOWN {
            if state.handle_nav_key(w_param) {
                return 0;
            }
        }
        return unsafe { CallWindowProcW(state.orig_edit_proc, hwnd, msg, w_param, l_param) };
    }
    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppState;
    if msg == WM_CREATE || state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            state.layout();
            state.clamp_scroll();
            state.invalidate();
            0
        }
        WM_PAINT => {
            state.paint();
            0
        }
        WM_SETFOCUS => {
            unsafe { SetFocus(state.hwnd_edit); }
            0
        }
        WM_SETTINGCHANGE => {
            state.rebuild_fonts_and_theme();
            state.layout();
            state.invalidate();
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = w_param as *mut c_void;
            unsafe {
                SetBkColor(hdc, state.palette.surface);
                SetTextColor(hdc, state.palette.text);
            }
            state.brush_edit as isize
        }
        WM_COMMAND => {
            let id = w_param & 0xFFFF;
            let notif = ((w_param >> 16) & 0xFFFF) as u16;
            if id == ID_EDIT_SEARCH {
                match notif {
                    EN_CHANGE => state.run_edit_query(),
                    EN_SETFOCUS => {
                        state.edit_focused = true;
                        state.invalidate();
                    }
                    EN_KILLFOCUS => {
                        state.edit_focused = false;
                        state.invalidate();
                    }
                    _ => {}
                }
            }
            0
        }
        WM_KEYDOWN => {
            if w_param == VK_HOME && state.backend.total_matches > 0 {
                state.selected_row = Some(0);
                state.ensure_selected_visible();
                state.invalidate();
                return 0;
            }
            if w_param == VK_END && state.backend.total_matches > 0 {
                state.selected_row = Some(state.backend.total_matches - 1);
                state.ensure_selected_visible();
                state.invalidate();
                return 0;
            }
            state.handle_nav_key(w_param);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((w_param >> 16) & 0xFFFF) as i16;
            let lines: isize = if delta > 0 { -3 } else { 3 };
            let next = (state.scroll_top as isize + lines).clamp(0, state.max_scroll() as isize) as usize;
            if next != state.scroll_top {
                state.scroll_top = next;
                state.invalidate();
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (l_param & 0xFFFF) as i16 as i32;
            let y = ((l_param >> 16) & 0xFFFF) as i16 as i32;
            if !state.tracking_mouse {
                let mut tme = TrackMouseEventStruct {
                    cb_size: size_of::<TrackMouseEventStruct>() as u32,
                    dw_flags: TME_LEAVE,
                    hwnd_track: hwnd,
                    dw_hover_time: 0,
                };
                unsafe { TrackMouseEvent(&mut tme); }
                state.tracking_mouse = true;
            }
            if state.dragging_scroll {
                state.scroll_to_mouse_y(y);
                return 0;
            }
            let hit = state.hit_test(x, y);
            if hit != state.hover_target {
                state.hover_target = hit;
                state.invalidate();
            }
            0
        }
        WM_MOUSELEAVE => {
            state.tracking_mouse = false;
            if state.hover_target != HitTarget::None {
                state.hover_target = HitTarget::None;
                state.invalidate();
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (l_param & 0xFFFF) as i16 as i32;
            let y = ((l_param >> 16) & 0xFFFF) as i16 as i32;
            match state.hit_test(x, y) {
                HitTarget::ClearBtn => {
                    unsafe {
                        SetWindowTextW(state.hwnd_edit, wide_z("").as_ptr());
                        SetFocus(state.hwnd_edit);
                    }
                }
                HitTarget::RescanBtn => {
                    state.backend.trigger_rescan(false);
                    state.backend.refresh_status();
                    state.invalidate();
                }
                HitTarget::SettingsBtn => state.open_settings(),
                HitTarget::CatChip(cat) => {
                    state.backend.set_category(cat);
                    state.scroll_top = 0;
                    state.selected_row = if state.backend.total_matches > 0 { Some(0) } else { None };
                    state.invalidate();
                }
                HitTarget::DriveChip(drv) => {
                    state.backend.set_drive_filter(drv);
                    state.scroll_top = 0;
                    state.selected_row = if state.backend.total_matches > 0 { Some(0) } else { None };
                    state.invalidate();
                }
                HitTarget::ColHeader(field) => {
                    state.backend.set_sort(field);
                    state.scroll_top = 0;
                    state.invalidate();
                }
                HitTarget::Row(idx) => {
                    state.selected_row = Some(idx);
                    state.invalidate();
                }
                HitTarget::ScrollTrack => {
                    state.dragging_scroll = true;
                    unsafe { SetCapture(hwnd); }
                    state.scroll_to_mouse_y(y);
                }
                HitTarget::None => {
                    if state.search_pill_rc.contains(x, y) {
                        unsafe { SetFocus(state.hwnd_edit); }
                    }
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if state.dragging_scroll {
                state.dragging_scroll = false;
                unsafe { ReleaseCapture(); }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            let x = (l_param & 0xFFFF) as i16 as i32;
            let y = ((l_param >> 16) & 0xFFFF) as i16 as i32;
            if let HitTarget::Row(idx) = state.hit_test(x, y) {
                state.selected_row = Some(idx);
                state.open_row_by_settings(idx);
            }
            0
        }
        WM_RBUTTONUP => {
            let x = (l_param & 0xFFFF) as i16 as i32;
            let y = ((l_param >> 16) & 0xFFFF) as i16 as i32;
            if let HitTarget::Row(idx) = state.hit_test(x, y) {
                state.selected_row = Some(idx);
                state.invalidate();
                state.show_row_context_menu(idx);
            }
            0
        }
        WM_HOTKEY => {
            if w_param as i32 == ID_HOTKEY_SHOW {
                if unsafe { IsWindowVisible(hwnd) } != 0 {
                    unsafe { ShowWindow(hwnd, SW_HIDE); }
                } else {
                    state.show_and_focus();
                }
            }
            0
        }
        WM_TRAYICON => {
            let ev = (l_param as u32) & 0xFFFF;
            if ev == WM_LBUTTONUP {
                if unsafe { IsWindowVisible(hwnd) } != 0 {
                    unsafe { ShowWindow(hwnd, SW_HIDE); }
                } else {
                    state.show_and_focus();
                }
            } else if ev == WM_RBUTTONUP {
                state.show_tray_context_menu();
            }
            0
        }
        WM_TIMER => {
            if w_param == ID_TIMER_STATUS && unsafe { IsWindowVisible(hwnd) } != 0 {
                let prev_entries = state.backend.status.alive_entries;
                let prev_indexing = state.backend.status.indexing;
                let prev_vols = state.backend.status.online_volumes;
                state.backend.refresh_status();
                if state.backend.status.alive_entries != prev_entries
                    || state.backend.status.indexing != prev_indexing
                    || state.backend.status.online_volumes != prev_vols
                {
                    let q = state.backend.current_query.clone();
                    state.backend.run_query(&q);
                    state.clamp_scroll();
                    state.invalidate();
                }
            }
            0
        }
        WM_CLOSE => {
            if !state.force_quit && state.backend.settings.close_to_tray && state.tray_added {
                unsafe { ShowWindow(hwnd, SW_HIDE); }
                return 0;
            }
            unsafe { DestroyWindow(hwnd); }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, ID_TIMER_STATUS);
                UnregisterHotKey(hwnd, ID_HOTKEY_SHOW);
            }
            state.remove_tray_icon();
            for h in [
                state.font_ui,
                state.font_bold,
                state.font_search,
                state.font_small,
                state.font_badge,
                state.brush_edit,
            ] {
                if !h.is_null() {
                    unsafe { DeleteObject(h); }
                }
            }
            unsafe { PostQuitMessage(0); }
            0
        }
        WM_KILLFOCUS => 0,
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let start_minimized = args.iter().any(|a| a == "--minimized" || a == "--tray");
    let smoke_test = args.iter().any(|a| a == "--smoke-test");

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let hinst = unsafe { GetModuleHandleW(ptr::null()) };
    // Load our custom multi-resolution 2026 Binoculars icon embedded as Resource ID 1!
    let hicon_big = unsafe { LoadImageW(hinst, 1 as *const u16, 1, 32, 32, 0) };
    let hicon_small = unsafe { LoadImageW(hinst, 1 as *const u16, 1, 16, 16, 0) };

    let class_name = wide_z("FindItMainWindow2026");
    let wc = WndClassExW {
        cb_size: size_of::<WndClassExW>() as u32,
        style: CS_DBLCLKS,
        lpfn_wnd_proc: main_wnd_proc,
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinst,
        h_icon: hicon_big,
        h_cursor: unsafe { LoadCursorW(ptr::null_mut(), 32512 as *const u16) },
        hbr_background: ptr::null_mut(),
        lpsz_menu_name: ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: hicon_small,
    };
    unsafe { RegisterClassExW(&wc); }

    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide_z("Find It").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            110,
            80,
            1120,
            720,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    let hwnd_edit = unsafe {
        CreateWindowExW(
            0,
            wide_z("EDIT").as_ptr(),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
            40,
            20,
            600,
            26,
            hwnd,
            ID_EDIT_SEARCH as *mut c_void,
            hinst,
            ptr::null_mut(),
        )
    };
    unsafe {
        let cue = wide_z("Search files across all NTFS, APFS, HFS+, and USB drives...  (e.g. *.mp4, E:, folder:)");
        SendMessageW(hwnd_edit, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
    }

    let backend = SearchBackend::new(!smoke_test);
    let palette = Palette::for_mode(backend.settings.theme);

    let state = Box::new(AppState {
        hwnd_main: hwnd,
        hwnd_edit,
        orig_edit_proc: 0,
        hicon_small,
        palette,
        font_ui: ptr::null_mut(),
        font_bold: ptr::null_mut(),
        font_search: ptr::null_mut(),
        font_small: ptr::null_mut(),
        font_badge: ptr::null_mut(),
        brush_edit: ptr::null_mut(),
        edit_focused: true,
        hotkey_label: "Alt+Space".to_string(),
        tray_added: false,
        force_quit: smoke_test,
        backend,
        scroll_top: 0,
        selected_row: None,
        hover_target: HitTarget::None,
        dragging_scroll: false,
        tracking_mouse: false,
        search_pill_rc: Rect::default(),
        clear_btn_rc: Rect::default(),
        rescan_btn_rc: Rect::default(),
        settings_btn_rc: Rect::default(),
        header_rc: Rect::default(),
        grid_rc: Rect::default(),
        scroll_rc: Rect::default(),
        status_rc: Rect::default(),
        row_height: 36,
        click_rects: Vec::with_capacity(64),
    });

    let state_raw = Box::into_raw(state);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_raw as isize);
        SetWindowLongPtrW(hwnd_edit, GWLP_USERDATA, state_raw as isize);
        (*state_raw).orig_edit_proc =
            SetWindowLongPtrW(hwnd_edit, GWLP_WNDPROC, edit_subclass_proc as *const () as isize);
        (*state_raw).rebuild_fonts_and_theme();
        (*state_raw).layout();
        if !smoke_test {
            (*state_raw).register_configured_hotkey();
            (*state_raw).add_tray_icon();
            (*state_raw).backend.run_query("");
            if (*state_raw).backend.total_matches > 0 {
                (*state_raw).selected_row = Some(0);
            }
            SetTimer(hwnd, ID_TIMER_STATUS, 1200, ptr::null_mut());
            let should_hide = start_minimized && (*state_raw).backend.settings.start_minimized;
            if !should_hide {
                (*state_raw).show_and_focus();
            }
        } else {
            DestroyWindow(hwnd);
        }
    }

    let mut msg: Msg = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        drop(Box::from_raw(state_raw));
    }
}
