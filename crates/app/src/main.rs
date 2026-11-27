//! `FindIt.exe` — Native Windows 11 lightweight instant file search GUI & System Tray app.
//!
//! Features:
//! - Pure Win32 + `SysListView32` (`LVS_OWNERDATA`, handles 1,000,000+ rows smoothly)
//! - Zero Electron, zero WebView2, zero external crates, static CRT (`+crt-static`)
//! - Native Windows 11 Dark & Light mode + Per-Monitor v2 HiDPI
//! - System Tray icon + instant global hotkey (`Alt+Space`, fallback `Ctrl+Alt+F`)
//! - Instant search-as-you-type, sortable columns, double-click to open, Explorer context menu

#![windows_subsystem = "windows"]

mod backend;
mod format;

use backend::SearchBackend;
use findit_index::SortField;
use format::{format_size, format_unix_ns};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

// ============================================================================
// Win32 Constants & FFI Declarations (zero external crates)
// ============================================================================

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const ES_AUTOHSCROLL: u32 = 0x0080;

const LVS_REPORT: u32 = 0x0001;
const LVS_SINGLESEL: u32 = 0x0004;
const LVS_SHOWSELALWAYS: u32 = 0x0008;
const LVS_OWNERDATA: u32 = 0x1000;
const LVS_EX_FULLROWSELECT: usize = 0x0000_0020;
const LVS_EX_DOUBLEBUFFER: usize = 0x0001_0000;

const LVM_FIRST: u32 = 0x1000;
const LVM_SETBKCOLOR: u32 = LVM_FIRST + 1;
const LVM_SETTEXTCOLOR: u32 = LVM_FIRST + 36;
const LVM_SETTEXTBKCOLOR: u32 = LVM_FIRST + 38;
const LVM_SETITEMCOUNT: u32 = LVM_FIRST + 47;
const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = LVM_FIRST + 54;
const LVM_INSERTCOLUMNW: u32 = LVM_FIRST + 97;
const LVM_SETCOLUMNW: u32 = LVM_FIRST + 96;
const LVM_GETNEXTITEM: u32 = LVM_FIRST + 12;
const LVM_SETITEMSTATE: u32 = LVM_FIRST + 43;
const LVM_ENSUREVISIBLE: u32 = LVM_FIRST + 19;

const LVSICF_NOINVALIDATEALL: usize = 0x0001;
const LVSICF_NOSCROLL: usize = 0x0002;
const LVNI_SELECTED: usize = 0x0002;
const LVIS_FOCUSED: u32 = 0x0001;
const LVIS_SELECTED: u32 = 0x0002;
const LVIF_TEXT: u32 = 0x0001;
const LVCF_FMT: u32 = 0x0001;
const LVCF_WIDTH: u32 = 0x0002;
const LVCF_TEXT: u32 = 0x0004;
const LVCFMT_LEFT: i32 = 0x0000;
const LVCFMT_RIGHT: i32 = 0x0001;

const LVN_FIRST: u32 = 0u32.wrapping_sub(100);
const LVN_COLUMNCLICK: u32 = LVN_FIRST.wrapping_sub(8);
const LVN_GETDISPINFOW: u32 = LVN_FIRST.wrapping_sub(77);
const NM_DBLCLK: u32 = 0u32.wrapping_sub(3);
const NM_RCLICK: u32 = 0u32.wrapping_sub(5);
const NM_RETURN: u32 = 0u32.wrapping_sub(4);

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_SETFOCUS: u32 = 0x0007;
const WM_CLOSE: u32 = 0x0010;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_SETFONT: u32 = 0x0030;
const WM_NOTIFY: u32 = 0x004E;
const WM_KEYDOWN: u32 = 0x0100;
const WM_COMMAND: u32 = 0x0111;
const WM_TIMER: u32 = 0x0113;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_HOTKEY: u32 = 0x0312;
const WM_USER: u32 = 0x0400;
const WM_TRAYICON: u32 = WM_USER + 42;

const EM_SETCUEBANNER: u32 = 0x1501;
const EM_SETSEL: u32 = 0x00B1;
const EN_CHANGE: u16 = 0x0300;

const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_DOWN: usize = 0x28;
const VK_SPACE: u32 = 0x20;
const VK_F: u32 = 0x46;

const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_NOREPEAT: u32 = 0x4000;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;

const ID_EDIT_SEARCH: usize = 101;
const ID_LIST_RESULTS: usize = 102;
const ID_STATUS_LABEL: usize = 103;
const ID_HOTKEY_SHOW: i32 = 1;
const ID_TIMER_STATUS: usize = 1;

const IDM_OPEN: u32 = 1001;
const IDM_OPEN_FOLDER: u32 = 1002;
const IDM_COPY_PATH: u32 = 1003;
const IDM_COPY_NAME: u32 = 1004;
const IDM_RESCAN: u32 = 1005;
const IDM_TRAY_SHOW: u32 = 2001;
const IDM_TRAY_RESCAN: u32 = 2002;
const IDM_TRAY_EXIT: u32 = 2003;

const NIF_MESSAGE: u32 = 0x0001;
const NIF_ICON: u32 = 0x0002;
const NIF_TIP: u32 = 0x0004;
const NIM_ADD: u32 = 0x0000;
const NIM_DELETE: u32 = 0x0002;

const TPM_LEFTALIGN: u32 = 0x0000;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;
const MF_STRING: u32 = 0x0000;
const MF_SEPARATOR: u32 = 0x0800;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const GWLP_USERDATA: i32 = -21;
const GWLP_WNDPROC: i32 = -4;
const ICC_LISTVIEW_CLASSES: u32 = 0x0000_0001;
const HKEY_CURRENT_USER: isize = -2147483647; // 0x80000001
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;

#[repr(C)]
struct InitCommonControlsEx {
    dw_size: u32,
    dw_icc: u32,
}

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
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct LvColumnW {
    mask: u32,
    fmt: i32,
    cx: i32,
    psz_text: *mut u16,
    cch_text_max: i32,
    i_sub_item: i32,
    i_image: i32,
    i_order: i32,
    cx_min: i32,
    cx_default: i32,
    cx_ideal: i32,
}

#[repr(C)]
struct LvItemW {
    mask: u32,
    i_item: i32,
    i_sub_item: i32,
    state: u32,
    state_mask: u32,
    psz_text: *mut u16,
    cch_text_max: i32,
    i_image: i32,
    l_param: isize,
    i_indent: i32,
    i_group_id: i32,
    c_columns: u32,
    pu_columns: *mut u32,
    pi_col_fmt: *mut i32,
    i_group: i32,
}

#[repr(C)]
struct NmHdr {
    hwnd_from: *mut c_void,
    id_from: usize,
    code: u32,
}

#[repr(C)]
struct NmListView {
    hdr: NmHdr,
    i_item: i32,
    i_sub_item: i32,
    u_new_state: u32,
    u_old_state: u32,
    u_changed: u32,
    pt_action: Point,
    l_param: isize,
}

#[repr(C)]
struct NmLvDispInfoW {
    hdr: NmHdr,
    item: LvItemW,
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
    fn GetClientRect(hwnd: *mut c_void, lpRect: *mut Rect) -> i32;
    fn MoveWindow(hwnd: *mut c_void, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn InvalidateRect(hwnd: *mut c_void, lpRect: *const Rect, bErase: i32) -> i32;
    fn SendMessageW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
    fn GetWindowTextLengthW(hwnd: *mut c_void) -> i32;
    fn GetWindowTextW(hwnd: *mut c_void, lpString: *mut u16, nMaxCount: i32) -> i32;
    fn SetWindowTextW(hwnd: *mut c_void, lpString: *const u16) -> i32;
    fn SetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32, dwNewLong: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32) -> isize;
    fn LoadCursorW(hInstance: *mut c_void, lpCursorName: *const u16) -> *mut c_void;
    fn LoadIconW(hInstance: *mut c_void, lpIconName: *const u16) -> *mut c_void;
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
}

#[link(name = "gdi32")]
unsafe extern "system" {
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
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetBkColor(hdc: *mut c_void, color: u32) -> u32;
}

#[link(name = "comctl32")]
unsafe extern "system" {
    fn InitCommonControlsEx(picce: *const InitCommonControlsEx) -> i32;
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

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        hkey: isize,
        lpSubKey: *const u16,
        lpValue: *const u16,
        dwFlags: u32,
        pdwType: *mut u32,
        pvData: *mut c_void,
        pcbData: *mut u32,
    ) -> i32;
}

// ============================================================================
// App State & Helpers
// ============================================================================

struct AppState {
    hwnd_main: *mut c_void,
    hwnd_edit: *mut c_void,
    hwnd_list: *mut c_void,
    hwnd_status: *mut c_void,
    orig_edit_proc: isize,
    font_ui: *mut c_void,
    font_search: *mut c_void,
    brush_bg: *mut c_void,
    brush_edit: *mut c_void,
    dark_mode: bool,
    hotkey_label: &'static str,
    tray_added: bool,
    force_quit: bool,
    backend: SearchBackend,
    /// Scratch UTF-16 buffer for virtual `LVN_GETDISPINFOW` callbacks.
    disp_buf: Vec<u16>,
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn system_uses_dark_theme() -> bool {
    let subkey = wide_z(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let val = wide_z("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size: u32 = size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    rc == 0 && data == 0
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
    let op = wide_z("open");
    let file = wide_z(path);
    unsafe {
        ShellExecuteW(hwnd, op.as_ptr(), file.as_ptr(), ptr::null(), ptr::null(), SW_SHOW);
    }
}

fn open_in_explorer(hwnd: *mut c_void, path: &str) {
    let op = wide_z("open");
    let exe = wide_z("explorer.exe");
    let params = wide_z(&format!("/select,\"{path}\""));
    unsafe {
        ShellExecuteW(hwnd, op.as_ptr(), exe.as_ptr(), params.as_ptr(), ptr::null(), SW_SHOW);
    }
}

impl AppState {
    fn apply_theme(&mut self) {
        self.dark_mode = system_uses_dark_theme();
        let dark_val: i32 = if self.dark_mode { 1 } else { 0 };
        unsafe {
            DwmSetWindowAttribute(
                self.hwnd_main,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const i32).cast(),
                size_of::<i32>() as u32,
            );
            if !self.brush_bg.is_null() {
                DeleteObject(self.brush_bg);
            }
            if !self.brush_edit.is_null() {
                DeleteObject(self.brush_edit);
            }
            let (bg, edit_bg, text) = if self.dark_mode {
                (rgb(30, 30, 30), rgb(45, 45, 48), rgb(240, 240, 240))
            } else {
                (rgb(248, 248, 248), rgb(255, 255, 255), rgb(24, 24, 24))
            };
            self.brush_bg = CreateSolidBrush(bg);
            self.brush_edit = CreateSolidBrush(edit_bg);
            if !self.hwnd_list.is_null() {
                SendMessageW(self.hwnd_list, LVM_SETBKCOLOR, 0, bg as isize);
                SendMessageW(self.hwnd_list, LVM_SETTEXTBKCOLOR, 0, bg as isize);
                SendMessageW(self.hwnd_list, LVM_SETTEXTCOLOR, 0, text as isize);
                InvalidateRect(self.hwnd_list, ptr::null(), 1);
            }
            InvalidateRect(self.hwnd_main, ptr::null(), 1);
        }
    }

    fn layout(&self) {
        let mut rc = Rect::default();
        unsafe {
            GetClientRect(self.hwnd_main, &mut rc);
        }
        let dpi = unsafe { GetDpiForWindow(self.hwnd_main) }.max(96) as i32;
        let scale = |px: i32| (px * dpi) / 96;
        let pad = scale(10);
        let edit_h = scale(32);
        let status_h = scale(24);
        let w = (rc.right - rc.left).max(100);
        let h = (rc.bottom - rc.top).max(100);
        let list_y = pad + edit_h + scale(8);
        let list_h = (h - list_y - status_h - scale(6)).max(40);
        unsafe {
            MoveWindow(self.hwnd_edit, pad, pad, w - pad * 2, edit_h, 1);
            MoveWindow(self.hwnd_list, pad, list_y, w - pad * 2, list_h, 1);
            MoveWindow(self.hwnd_status, pad, h - status_h - scale(2), w - pad * 2, status_h, 1);
        }
    }

    fn update_column_headers(&self) {
        let arrow = |f: SortField| -> &'static str {
            if self.backend.sort_field == f {
                match self.backend.sort_order {
                    findit_index::SortOrder::Asc => " ▲",
                    findit_index::SortOrder::Desc => " ▼",
                }
            } else {
                ""
            }
        };
        let titles = [
            format!("Name{}", arrow(SortField::Name)),
            format!("Path{}", arrow(SortField::Path)),
            format!("Size{}", arrow(SortField::Size)),
            format!("Date Modified{}", arrow(SortField::DateModified)),
        ];
        for (i, title) in titles.iter().enumerate() {
            let mut w = wide_z(title);
            let col = LvColumnW {
                mask: LVCF_TEXT,
                fmt: 0,
                cx: 0,
                psz_text: w.as_mut_ptr(),
                cch_text_max: w.len() as i32,
                i_sub_item: i as i32,
                i_image: 0,
                i_order: 0,
                cx_min: 0,
                cx_default: 0,
                cx_ideal: 0,
            };
            unsafe {
                SendMessageW(
                    self.hwnd_list,
                    LVM_SETCOLUMNW,
                    i,
                    (&col as *const LvColumnW) as isize,
                );
            }
        }
    }

    fn sync_list_and_status(&mut self) {
        let count = self.backend.total_matches.min(i32::MAX as usize);
        unsafe {
            SendMessageW(
                self.hwnd_list,
                LVM_SETITEMCOUNT,
                count,
                (LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL) as isize,
            );
            InvalidateRect(self.hwnd_list, ptr::null(), 0);
        }
        let st = &self.backend.status;
        let mode = if self.backend.using_service {
            if st.indexing {
                "FindItService (indexing...)"
            } else {
                "FindItService"
            }
        } else if st.indexing {
            "Local mode (scanning...)"
        } else {
            "Local mode"
        };
        let ms = self.backend.last_elapsed_us as f64 / 1000.0;
        let line = format!(
            "{} matches ({ms:.2} ms)  |  {} indexed ({} drives)  |  {mode}  |  Hotkey: {}",
            self.backend.total_matches, st.alive_entries, st.online_volumes, self.hotkey_label
        );
        let w = wide_z(&line);
        unsafe {
            SetWindowTextW(self.hwnd_status, w.as_ptr());
        }
    }

    fn run_current_edit_query(&mut self) {
        let len = unsafe { GetWindowTextLengthW(self.hwnd_edit) };
        let mut buf = vec![0u16; (len.max(0) + 1) as usize];
        let got = unsafe { GetWindowTextW(self.hwnd_edit, buf.as_mut_ptr(), buf.len() as i32) };
        let q = String::from_utf16_lossy(&buf[..got.max(0) as usize]);
        self.backend.run_query(&q);
        self.sync_list_and_status();
    }

    fn selected_row_index(&self) -> Option<usize> {
        let idx = unsafe { SendMessageW(self.hwnd_list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize) };
        if idx >= 0 { Some(idx as usize) } else { None }
    }

    fn open_selected(&mut self) {
        let idx = self.selected_row_index().or(if self.backend.total_matches > 0 { Some(0) } else { None });
        if let Some(i) = idx {
            if let Some(row) = self.backend.get_row(i).cloned() {
                open_path(self.hwnd_main, &row.full_path());
            }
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
        nid.h_icon = unsafe { LoadIconW(ptr::null_mut(), 32512 as *const u16) }; // IDI_APPLICATION
        let tip = format!("Find It — Instant File Search ({})", self.hotkey_label);
        for (dst, src) in nid.sz_tip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        if unsafe { Shell_NotifyIconW(NIM_ADD, &mut nid) } != 0 {
            self.tray_added = true;
        }
    }

    fn remove_tray_icon(&mut self) {
        if !self.tray_added {
            return;
        }
        let mut nid: NotifyIconDataW = unsafe { std::mem::zeroed() };
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = self.hwnd_main;
        nid.u_id = 1;
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &mut nid);
        }
        self.tray_added = false;
    }

    fn show_result_context_menu(&mut self) {
        let Some(idx) = self.selected_row_index() else {
            return;
        };
        let Some(row) = self.backend.get_row(idx).cloned() else {
            return;
        };
        let mut pt = Point::default();
        unsafe {
            GetCursorPos(&mut pt);
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, IDM_OPEN as usize, wide_z("Open").as_ptr());
            AppendMenuW(
                menu,
                MF_STRING,
                IDM_OPEN_FOLDER as usize,
                wide_z("Open Folder in Explorer").as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING, IDM_COPY_PATH as usize, wide_z("Copy Full Path").as_ptr());
            AppendMenuW(menu, MF_STRING, IDM_COPY_NAME as usize, wide_z("Copy Name").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING, IDM_RESCAN as usize, wide_z("Rescan All Drives").as_ptr());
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
                    self.backend.trigger_rescan();
                    self.backend.refresh_status();
                    self.sync_list_and_status();
                }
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
                    self.backend.trigger_rescan();
                    self.backend.refresh_status();
                    self.sync_list_and_status();
                }
                IDM_TRAY_EXIT => {
                    self.force_quit = true;
                    DestroyWindow(self.hwnd_main);
                }
                _ => {}
            }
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
            match w_param {
                VK_DOWN => {
                    if state.backend.total_matches > 0 {
                        let item = LvItemW {
                            mask: 0,
                            i_item: 0,
                            i_sub_item: 0,
                            state: LVIS_FOCUSED | LVIS_SELECTED,
                            state_mask: LVIS_FOCUSED | LVIS_SELECTED,
                            psz_text: ptr::null_mut(),
                            cch_text_max: 0,
                            i_image: 0,
                            l_param: 0,
                            i_indent: 0,
                            i_group_id: 0,
                            c_columns: 0,
                            pu_columns: ptr::null_mut(),
                            pi_col_fmt: ptr::null_mut(),
                            i_group: 0,
                        };
                        unsafe {
                            SendMessageW(state.hwnd_list, LVM_SETITEMSTATE, 0, (&item as *const LvItemW) as isize);
                            SendMessageW(state.hwnd_list, LVM_ENSUREVISIBLE, 0, 0);
                            SetFocus(state.hwnd_list);
                        }
                    }
                    return 0;
                }
                VK_RETURN => {
                    state.open_selected();
                    return 0;
                }
                VK_ESCAPE => {
                    if !state.backend.current_query.is_empty() {
                        unsafe {
                            SetWindowTextW(hwnd, wide_z("").as_ptr());
                        }
                    } else {
                        unsafe {
                            ShowWindow(state.hwnd_main, SW_HIDE);
                        }
                    }
                    return 0;
                }
                _ => {}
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
        WM_SIZE => {
            state.layout();
            0
        }
        WM_SETFOCUS => {
            unsafe {
                SetFocus(state.hwnd_edit);
            }
            0
        }
        WM_SETTINGCHANGE => {
            state.apply_theme();
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = w_param as *mut c_void;
            let (bg, fg) = if state.dark_mode {
                (rgb(45, 45, 48), rgb(245, 245, 245))
            } else {
                (rgb(255, 255, 255), rgb(20, 20, 20))
            };
            unsafe {
                SetBkColor(hdc, bg);
                SetTextColor(hdc, fg);
            }
            state.brush_edit as isize
        }
        WM_CTLCOLORSTATIC => {
            let hdc = w_param as *mut c_void;
            let (bg, fg) = if state.dark_mode {
                (rgb(30, 30, 30), rgb(185, 185, 185))
            } else {
                (rgb(248, 248, 248), rgb(80, 80, 80))
            };
            unsafe {
                SetBkColor(hdc, bg);
                SetTextColor(hdc, fg);
            }
            state.brush_bg as isize
        }
        WM_COMMAND => {
            let id = w_param & 0xFFFF;
            let notif = ((w_param >> 16) & 0xFFFF) as u16;
            if id == ID_EDIT_SEARCH && notif == EN_CHANGE {
                state.run_current_edit_query();
                return 0;
            }
            0
        }
        WM_NOTIFY => {
            if l_param == 0 {
                return 0;
            }
            let hdr = unsafe { &*(l_param as *const NmHdr) };
            if hdr.id_from == ID_LIST_RESULTS {
                if hdr.code == LVN_GETDISPINFOW {
                    let disp = unsafe { &mut *(l_param as *mut NmLvDispInfoW) };
                    if (disp.item.mask & LVIF_TEXT) != 0 && disp.item.i_item >= 0 {
                        let row_idx = disp.item.i_item as usize;
                        let col = disp.item.i_sub_item;
                        let text = if let Some(row) = state.backend.get_row(row_idx) {
                            match col {
                                0 => row.name.clone(),
                                1 => row.parent_path.clone(),
                                2 => format_size(row.size, row.is_dir),
                                3 => format_unix_ns(row.mtime_ns),
                                _ => String::new(),
                            }
                        } else {
                            String::new()
                        };
                        state.disp_buf.clear();
                        state.disp_buf.extend(text.encode_utf16());
                        state.disp_buf.push(0);
                        if !disp.item.psz_text.is_null() && disp.item.cch_text_max > 0 {
                            let max_chars = (disp.item.cch_text_max as usize).saturating_sub(1);
                            let copy_len = (state.disp_buf.len() - 1).min(max_chars);
                            unsafe {
                                ptr::copy_nonoverlapping(
                                    state.disp_buf.as_ptr(),
                                    disp.item.psz_text,
                                    copy_len,
                                );
                                *disp.item.psz_text.add(copy_len) = 0;
                            }
                        }
                    }
                    return 0;
                } else if hdr.code == LVN_COLUMNCLICK {
                    let lv = unsafe { &*(l_param as *const NmListView) };
                    let field = match lv.i_sub_item {
                        1 => SortField::Path,
                        2 => SortField::Size,
                        3 => SortField::DateModified,
                        _ => SortField::Name,
                    };
                    state.backend.set_sort(field);
                    state.update_column_headers();
                    state.sync_list_and_status();
                    return 0;
                } else if hdr.code == NM_DBLCLK || hdr.code == NM_RETURN {
                    state.open_selected();
                    return 0;
                } else if hdr.code == NM_RCLICK {
                    state.show_result_context_menu();
                    return 0;
                }
            }
            0
        }
        WM_HOTKEY => {
            if w_param as i32 == ID_HOTKEY_SHOW {
                if unsafe { IsWindowVisible(hwnd) } != 0 {
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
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
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                } else {
                    state.show_and_focus();
                }
            } else if ev == WM_RBUTTONUP {
                state.show_tray_context_menu();
            }
            0
        }
        WM_TIMER => {
            // Only poll lightweight status when the window is visible (0.0% idle CPU when hidden!).
            if w_param == ID_TIMER_STATUS && unsafe { IsWindowVisible(hwnd) } != 0 {
                let prev_entries = state.backend.status.alive_entries;
                let prev_indexing = state.backend.status.indexing;
                state.backend.refresh_status();
                if state.backend.status.alive_entries != prev_entries
                    || state.backend.status.indexing != prev_indexing
                {
                    state.backend.run_query(&state.backend.current_query.clone());
                    state.sync_list_and_status();
                }
            }
            0
        }
        WM_CLOSE => {
            if !state.force_quit && state.tray_added {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                return 0;
            }
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, ID_TIMER_STATUS);
                UnregisterHotKey(hwnd, ID_HOTKEY_SHOW);
            }
            state.remove_tray_icon();
            unsafe {
                if !state.font_ui.is_null() {
                    DeleteObject(state.font_ui);
                }
                if !state.font_search.is_null() {
                    DeleteObject(state.font_search);
                }
                if !state.brush_bg.is_null() {
                    DeleteObject(state.brush_bg);
                }
                if !state.brush_edit.is_null() {
                    DeleteObject(state.brush_edit);
                }
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let start_minimized = args.iter().any(|a| a == "--minimized" || a == "--tray");
    let smoke_test = args.iter().any(|a| a == "--smoke-test");

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let icc = InitCommonControlsEx {
            dw_size: size_of::<InitCommonControlsEx>() as u32,
            dw_icc: ICC_LISTVIEW_CLASSES,
        };
        InitCommonControlsEx(&icc);
    }

    let hinst = unsafe { GetModuleHandleW(ptr::null()) };
    let class_name = wide_z("FindItMainWindow");
    let wc = WndClassExW {
        cb_size: size_of::<WndClassExW>() as u32,
        style: 0,
        lpfn_wnd_proc: main_wnd_proc,
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinst,
        h_icon: unsafe { LoadIconW(ptr::null_mut(), 32512 as *const u16) },
        h_cursor: unsafe { LoadCursorW(ptr::null_mut(), 32512 as *const u16) }, // IDC_ARROW
        hbr_background: ptr::null_mut(),
        lpsz_menu_name: ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: ptr::null_mut(),
    };
    unsafe {
        RegisterClassExW(&wc);
    }

    let title = wide_z("Find It — Instant File Search");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            120,
            100,
            1040,
            660,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let scale = |px: i32| (px * dpi) / 96;
    let font_face = wide_z("Segoe UI");
    let font_ui = unsafe {
        CreateFontW(-scale(14), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, font_face.as_ptr())
    };
    let font_search = unsafe {
        CreateFontW(-scale(16), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, font_face.as_ptr())
    };

    let hwnd_edit = unsafe {
        CreateWindowExW(
            0,
            wide_z("EDIT").as_ptr(),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
            10,
            10,
            800,
            32,
            hwnd,
            ID_EDIT_SEARCH as *mut c_void,
            hinst,
            ptr::null_mut(),
        )
    };
    let hwnd_list = unsafe {
        CreateWindowExW(
            0,
            wide_z("SysListView32").as_ptr(),
            ptr::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_BORDER
                | LVS_REPORT
                | LVS_OWNERDATA
                | LVS_SINGLESEL
                | LVS_SHOWSELALWAYS,
            10,
            50,
            800,
            520,
            hwnd,
            ID_LIST_RESULTS as *mut c_void,
            hinst,
            ptr::null_mut(),
        )
    };
    let hwnd_status = unsafe {
        CreateWindowExW(
            0,
            wide_z("STATIC").as_ptr(),
            wide_z("Ready").as_ptr(),
            WS_CHILD | WS_VISIBLE,
            10,
            580,
            800,
            24,
            hwnd,
            ID_STATUS_LABEL as *mut c_void,
            hinst,
            ptr::null_mut(),
        )
    };

    unsafe {
        SendMessageW(hwnd_edit, WM_SETFONT, font_search as usize, 1);
        SendMessageW(hwnd_list, WM_SETFONT, font_ui as usize, 1);
        SendMessageW(hwnd_status, WM_SETFONT, font_ui as usize, 1);
        let cue = wide_z("Search files across NTFS, APFS, HFS+, and USB drives... (e.g. *.mp4, ext:pdf, E:, folder:)");
        SendMessageW(hwnd_edit, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
        SendMessageW(
            hwnd_list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER,
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize,
        );
    }

    // Insert 4 virtual columns.
    let cols = [
        ("Name", scale(280), LVCFMT_LEFT),
        ("Path", scale(440), LVCFMT_LEFT),
        ("Size", scale(100), LVCFMT_RIGHT),
        ("Date Modified", scale(150), LVCFMT_LEFT),
    ];
    for (i, (name, width, fmt)) in cols.iter().enumerate() {
        let mut w = wide_z(name);
        let col = LvColumnW {
            mask: LVCF_FMT | LVCF_WIDTH | LVCF_TEXT,
            fmt: *fmt,
            cx: *width,
            psz_text: w.as_mut_ptr(),
            cch_text_max: w.len() as i32,
            i_sub_item: i as i32,
            i_image: 0,
            i_order: 0,
            cx_min: 0,
            cx_default: 0,
            cx_ideal: 0,
        };
        unsafe {
            SendMessageW(hwnd_list, LVM_INSERTCOLUMNW, i, (&col as *const LvColumnW) as isize);
        }
    }

    // Register global hotkey: Alt+Space (fallback to Ctrl+Alt+F if Alt+Space is taken).
    let hotkey_label = if unsafe { RegisterHotKey(hwnd, ID_HOTKEY_SHOW, MOD_ALT | MOD_NOREPEAT, VK_SPACE) } != 0 {
        "Alt+Space"
    } else if unsafe {
        RegisterHotKey(
            hwnd,
            ID_HOTKEY_SHOW,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            VK_F,
        )
    } != 0
    {
        "Ctrl+Alt+F"
    } else {
        "None"
    };

    let state = Box::new(AppState {
        hwnd_main: hwnd,
        hwnd_edit,
        hwnd_list,
        hwnd_status,
        orig_edit_proc: 0,
        font_ui,
        font_search,
        brush_bg: ptr::null_mut(),
        brush_edit: ptr::null_mut(),
        dark_mode: false,
        hotkey_label,
        tray_added: false,
        force_quit: smoke_test,
        backend: SearchBackend::new(!smoke_test),
        disp_buf: Vec::with_capacity(260),
    });

    let state_raw = Box::into_raw(state);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_raw as isize);
        SetWindowLongPtrW(hwnd_edit, GWLP_USERDATA, state_raw as isize);
        (*state_raw).orig_edit_proc =
            SetWindowLongPtrW(hwnd_edit, GWLP_WNDPROC, edit_subclass_proc as *const () as isize);
        (*state_raw).apply_theme();
        (*state_raw).layout();
        (*state_raw).update_column_headers();
        if !smoke_test {
            (*state_raw).add_tray_icon();
            (*state_raw).backend.run_query("");
            (*state_raw).sync_list_and_status();
            SetTimer(hwnd, ID_TIMER_STATUS, 1500, ptr::null_mut());
            if !start_minimized {
                (*state_raw).show_and_focus();
            }
        } else {
            // Smoke test verifies window, ListView, DPI, theme, and clean destruction without flashing UI.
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
