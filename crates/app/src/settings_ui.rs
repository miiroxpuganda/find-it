//! Modern Windows 11 Dark/Light Settings window for Find It.
//!
//! Covers all essential settings:
//! - General: Start minimized, Close to tray, Always on top, Global Hotkey, Double-click action
//! - Appearance: Theme (System / Dark / Light), Font size, Size/Date columns
//! - Search: Match full path, Case-sensitive, Show hidden/system files
//! - Drives & Indexing: Per-drive include/exclude checkboxes for EVERY mounted drive
//!   (NTFS, APFS, HFS+, exFAT, FAT32), auto-index removable drives, excluded folders,
//!   and Rebuild Index Now button.

use crate::theme::Palette;
use findit_volumes::drives::MountedDrive;
use findit_volumes::settings::{AppSettings, DoubleClickAction, HotkeyPreset, ThemeMode};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

const WS_POPUP: u32 = 0x8000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BS_PUSHBUTTON: u32 = 0x0000;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const CBS_DROPDOWNLIST: u32 = 0x0003;
const ES_AUTOHSCROLL: u32 = 0x0080;

const WM_CLOSE: u32 = 0x0010;
const WM_DESTROY: u32 = 0x0002;
const WM_SETFONT: u32 = 0x0030;
const WM_COMMAND: u32 = 0x0111;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORLISTBOX: u32 = 0x0134;
const WM_ERASEBKGND: u32 = 0x0014;

const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const BST_CHECKED: usize = 1;
const CB_ADDSTRING: u32 = 0x0143;
const CB_SETCURSEL: u32 = 0x014E;
const CB_GETCURSEL: u32 = 0x0147;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_CAPTION_COLOR: u32 = 35;
const GWLP_USERDATA: i32 = -21;

const ID_SAVE: usize = 5001;
const ID_CANCEL: usize = 5002;
const ID_REBUILD: usize = 5003;
const ID_DRIVE_BASE: usize = 5200;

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

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lpModuleName: *const u16) -> *mut c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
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
    fn GetMessageW(lpMsg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    fn TranslateMessage(lpMsg: *const Msg) -> i32;
    fn DispatchMessageW(lpMsg: *const Msg) -> isize;
    fn SendMessageW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
    fn GetWindowTextLengthW(hwnd: *mut c_void) -> i32;
    fn GetWindowTextW(hwnd: *mut c_void, lpString: *mut u16, nMaxCount: i32) -> i32;
    fn SetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32, dwNewLong: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32) -> isize;
    fn EnableWindow(hwnd: *mut c_void, bEnable: i32) -> i32;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn GetWindowRect(hwnd: *mut c_void, lpRect: *mut Rect) -> i32;
    fn GetClientRect(hwnd: *mut c_void, lpRect: *mut Rect) -> i32;
    fn FillRect(hdc: *mut c_void, lprc: *const Rect, hbr: *mut c_void) -> i32;
    fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
    fn LoadCursorW(hInstance: *mut c_void, lpCursorName: *const u16) -> *mut c_void;
    fn LoadImageW(
        hinst: *mut c_void,
        name: *const u16,
        utype: u32,
        cx: i32,
        cy: i32,
        fuload: u32,
    ) -> *mut c_void;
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

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        dwAttribute: u32,
        pvAttribute: *const c_void,
        cbAttribute: u32,
    ) -> i32;
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct SettingsOutcome {
    pub saved: bool,
    pub rebuild_requested: bool,
    pub settings: AppSettings,
}

struct DialogState {
    done: bool,
    saved: bool,
    rebuild_requested: bool,
    palette: Palette,
    brush_bg: *mut c_void,
    brush_surface: *mut c_void,
    font_ui: *mut c_void,
    font_sec: *mut c_void,
    // Controls
    chk_start_min: *mut c_void,
    chk_close_tray: *mut c_void,
    chk_topmost: *mut c_void,
    cmb_hotkey: *mut c_void,
    cmb_dblclick: *mut c_void,
    cmb_theme: *mut c_void,
    cmb_font: *mut c_void,
    chk_col_size: *mut c_void,
    chk_col_date: *mut c_void,
    chk_match_path: *mut c_void,
    chk_case_sens: *mut c_void,
    chk_show_hidden: *mut c_void,
    chk_auto_rem: *mut c_void,
    edit_excl: *mut c_void,
    drive_checks: Vec<(char, *mut c_void)>,
    result: AppSettings,
}

impl DialogState {
    fn read_controls(&mut self) {
        let checked = |h: *mut c_void| unsafe { SendMessageW(h, BM_GETCHECK, 0, 0) as usize == BST_CHECKED };
        let combo = |h: *mut c_void| unsafe { SendMessageW(h, CB_GETCURSEL, 0, 0) as i32 };

        self.result.start_minimized = checked(self.chk_start_min);
        self.result.close_to_tray = checked(self.chk_close_tray);
        self.result.always_on_top = checked(self.chk_topmost);
        self.result.hotkey = match combo(self.cmb_hotkey) {
            1 => HotkeyPreset::CtrlAltF,
            2 => HotkeyPreset::CtrlShiftF,
            3 => HotkeyPreset::WinShiftF,
            4 => HotkeyPreset::Disabled,
            _ => HotkeyPreset::AltSpace,
        };
        self.result.double_click_action = if combo(self.cmb_dblclick) == 1 {
            DoubleClickAction::OpenFolder
        } else {
            DoubleClickAction::OpenFile
        };
        self.result.theme = match combo(self.cmb_theme) {
            1 => ThemeMode::Dark,
            2 => ThemeMode::Light,
            _ => ThemeMode::System,
        };
        self.result.font_size = match combo(self.cmb_font) {
            0 => 13,
            2 => 16,
            _ => 14,
        };
        self.result.show_size_col = checked(self.chk_col_size);
        self.result.show_date_col = checked(self.chk_col_date);
        self.result.match_path = checked(self.chk_match_path);
        self.result.case_sensitive = checked(self.chk_case_sens);
        self.result.show_hidden = checked(self.chk_show_hidden);
        self.result.auto_index_removable = checked(self.chk_auto_rem);

        for &(drv, hwnd) in &self.drive_checks {
            self.result.set_drive_enabled(drv, checked(hwnd));
        }

        let len = unsafe { GetWindowTextLengthW(self.edit_excl) }.max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let got = unsafe { GetWindowTextW(self.edit_excl, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
        let text = String::from_utf8_lossy(&String::from_utf16_lossy(&buf[..got]).into_bytes()).into_owned();
        self.result.set_excluded_folders_from_str(&text);
    }
}

unsafe extern "system" fn dlg_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut DialogState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
    }
    let st = unsafe { &mut *ptr };

    match msg {
        WM_ERASEBKGND => {
            let hdc = w_param as *mut c_void;
            let mut rc = Rect::default();
            unsafe {
                GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, st.brush_bg);
            }
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = w_param as *mut c_void;
            unsafe {
                SetBkColor(hdc, st.palette.bg);
                SetTextColor(hdc, st.palette.text);
            }
            st.brush_bg as isize
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = w_param as *mut c_void;
            unsafe {
                SetBkColor(hdc, st.palette.surface);
                SetTextColor(hdc, st.palette.text);
            }
            st.brush_surface as isize
        }
        WM_COMMAND => {
            let id = w_param & 0xFFFF;
            match id {
                ID_SAVE => {
                    st.read_controls();
                    st.saved = true;
                    st.done = true;
                    unsafe { DestroyWindow(hwnd); }
                    return 0;
                }
                ID_REBUILD => {
                    st.read_controls();
                    st.saved = true;
                    st.rebuild_requested = true;
                    st.done = true;
                    unsafe { DestroyWindow(hwnd); }
                    return 0;
                }
                ID_CANCEL => {
                    st.done = true;
                    unsafe { DestroyWindow(hwnd); }
                    return 0;
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            st.done = true;
            unsafe { DestroyWindow(hwnd); }
            0
        }
        WM_DESTROY => {
            st.done = true;
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

/// Show the modal Settings window centered over `parent` and return the user's choices.
pub fn show_settings_dialog(
    parent: *mut c_void,
    current: &AppSettings,
    drives: &[MountedDrive],
    palette: Palette,
) -> SettingsOutcome {
    let hinst = unsafe { GetModuleHandleW(ptr::null()) };
    let class_name = wide_z("FindItSettingsDialog2026");
    let icon_sm = unsafe { LoadImageW(hinst, 1 as *const u16, 1, 16, 16, 0) };
    let wc = WndClassExW {
        cb_size: size_of::<WndClassExW>() as u32,
        style: 0,
        lpfn_wnd_proc: dlg_wnd_proc,
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinst,
        h_icon: icon_sm,
        h_cursor: unsafe { LoadCursorW(ptr::null_mut(), 32512 as *const u16) },
        hbr_background: ptr::null_mut(),
        lpsz_menu_name: ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: icon_sm,
    };
    unsafe { RegisterClassExW(&wc); }

    let dpi = unsafe { GetDpiForWindow(parent) }.max(96) as i32;
    let sc = |px: i32| (px * dpi) / 96;

    let extra_drive_rows = drives.len().max(1).min(8) as i32;
    let dlg_w = sc(560);
    let dlg_h = sc(540 + extra_drive_rows * 24);

    let mut prc = Rect::default();
    unsafe { GetWindowRect(parent, &mut prc); }
    let x = prc.left + ((prc.right - prc.left) - dlg_w) / 2;
    let y = (prc.top + ((prc.bottom - prc.top) - dlg_h) / 2).max(20);

    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide_z("Find It — Settings").as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            dlg_w,
            dlg_h,
            parent,
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return SettingsOutcome {
            saved: false,
            rebuild_requested: false,
            settings: current.clone(),
        };
    }

    let dark_val: i32 = if palette.dark { 1 } else { 0 };
    let corner_round: u32 = 2;
    unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark_val as *const i32).cast(), 4);
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&corner_round as *const u32).cast(), 4);
        DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, (&palette.bg as *const u32).cast(), 4);
    }

    let font_face = wide_z("Segoe UI Variable Text");
    let font_ui = unsafe { CreateFontW(-sc(14), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, font_face.as_ptr()) };
    let font_sec = unsafe { CreateFontW(-sc(15), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, font_face.as_ptr()) };

    let mk_label = |text: &str, lx: i32, ly: i32, lw: i32, lh: i32, bold: bool| {
        let h = unsafe {
            CreateWindowExW(
                0, wide_z("STATIC").as_ptr(), wide_z(text).as_ptr(),
                WS_CHILD | WS_VISIBLE, sc(lx), sc(ly), sc(lw), sc(lh),
                hwnd, ptr::null_mut(), hinst, ptr::null_mut(),
            )
        };
        unsafe { SendMessageW(h, WM_SETFONT, (if bold { font_sec } else { font_ui }) as usize, 1); }
        h
    };
    let mk_check = |text: &str, lx: i32, ly: i32, lw: i32, id: usize, on: bool| {
        let h = unsafe {
            CreateWindowExW(
                0, wide_z("BUTTON").as_ptr(), wide_z(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                sc(lx), sc(ly), sc(lw), sc(22),
                hwnd, id as *mut c_void, hinst, ptr::null_mut(),
            )
        };
        unsafe {
            SendMessageW(h, WM_SETFONT, font_ui as usize, 1);
            if on { SendMessageW(h, BM_SETCHECK, BST_CHECKED, 0); }
        }
        h
    };
    let mk_combo = |lx: i32, ly: i32, lw: i32, items: &[&str], sel: usize| {
        let h = unsafe {
            CreateWindowExW(
                0, wide_z("COMBOBOX").as_ptr(), ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
                sc(lx), sc(ly), sc(lw), sc(180),
                hwnd, ptr::null_mut(), hinst, ptr::null_mut(),
            )
        };
        unsafe {
            SendMessageW(h, WM_SETFONT, font_ui as usize, 1);
            for item in items {
                SendMessageW(h, CB_ADDSTRING, 0, wide_z(item).as_ptr() as isize);
            }
            SendMessageW(h, CB_SETCURSEL, sel, 0);
        }
        h
    };

    let mut y_cur = 14;
    mk_label("General & Window", 20, y_cur, 260, 22, true);
    y_cur += 26;
    let chk_start_min = mk_check("Start minimized to System Tray", 24, y_cur, 240, 0, current.start_minimized);
    let chk_close_tray = mk_check("Close button hides to Tray", 280, y_cur, 240, 0, current.close_to_tray);
    y_cur += 26;
    let chk_topmost = mk_check("Always keep window on top", 24, y_cur, 240, 0, current.always_on_top);
    y_cur += 30;

    mk_label("Global Hotkey:", 24, y_cur + 3, 110, 20, false);
    let hk_idx = match current.hotkey {
        HotkeyPreset::AltSpace => 0,
        HotkeyPreset::CtrlAltF => 1,
        HotkeyPreset::CtrlShiftF => 2,
        HotkeyPreset::WinShiftF => 3,
        HotkeyPreset::Disabled => 4,
    };
    let cmb_hotkey = mk_combo(135, y_cur, 130, &["Alt+Space", "Ctrl+Alt+F", "Ctrl+Shift+F", "Win+Shift+F", "Disabled"], hk_idx);

    mk_label("Double-Click:", 285, y_cur + 3, 95, 20, false);
    let dc_idx = if current.double_click_action == DoubleClickAction::OpenFolder { 1 } else { 0 };
    let cmb_dblclick = mk_combo(385, y_cur, 145, &["Open File", "Open Folder"], dc_idx);
    y_cur += 38;

    mk_label("Appearance (2026 UI)", 20, y_cur, 260, 22, true);
    y_cur += 26;
    mk_label("Theme:", 24, y_cur + 3, 60, 20, false);
    let th_idx = match current.theme {
        ThemeMode::System => 0,
        ThemeMode::Dark => 1,
        ThemeMode::Light => 2,
    };
    let cmb_theme = mk_combo(88, y_cur, 165, &["System (Auto)", "Dark (Obsidian)", "Light (Daylight)"], th_idx);

    mk_label("Text Size:", 285, y_cur + 3, 75, 20, false);
    let fs_idx = if current.font_size <= 13 { 0 } else if current.font_size >= 16 { 2 } else { 1 };
    let cmb_font = mk_combo(365, y_cur, 165, &["Compact (13 px)", "Default (14 px)", "Comfortable (16 px)"], fs_idx);
    y_cur += 32;
    let chk_col_size = mk_check("Show Size column", 24, y_cur, 180, 0, current.show_size_col);
    let chk_col_date = mk_check("Show Date Modified column", 220, y_cur, 220, 0, current.show_date_col);
    y_cur += 32;

    mk_label("Search Behavior", 20, y_cur, 260, 22, true);
    y_cur += 26;
    let chk_match_path = mk_check("Match full path when typing", 24, y_cur, 220, 0, current.match_path);
    let chk_case_sens = mk_check("Case-sensitive search", 260, y_cur, 200, 0, current.case_sensitive);
    y_cur += 26;
    let chk_show_hidden = mk_check("Show hidden & system files", 24, y_cur, 220, 0, current.show_hidden);
    let chk_auto_rem = mk_check("Auto-index plugged-in USB / Mac drives", 260, y_cur, 270, 0, current.auto_index_removable);
    y_cur += 34;

    mk_label("Indexed Drives (Check drives to include)", 20, y_cur, 420, 22, true);
    y_cur += 26;
    let mut drive_checks = Vec::new();
    if drives.is_empty() {
        mk_label("No mounted drives detected.", 24, y_cur, 300, 20, false);
        y_cur += 24;
    } else {
        for (i, d) in drives.iter().take(8).enumerate() {
            let lbl = if d.label.is_empty() {
                format!("{}  ({})", d.root_path, d.fs_name)
            } else {
                format!("{}  {}  ({})", d.root_path, d.label, d.fs_name)
            };
            let h = mk_check(&lbl, 24, y_cur, 490, ID_DRIVE_BASE + i, current.is_drive_enabled(d.drive_letter));
            drive_checks.push((d.drive_letter, h));
            y_cur += 24;
        }
    }
    y_cur += 10;

    mk_label("Excluded Folder Names (semicolon-separated):", 20, y_cur, 420, 20, true);
    y_cur += 24;
    let edit_excl = unsafe {
        CreateWindowExW(
            0,
            wide_z("EDIT").as_ptr(),
            wide_z(&current.excluded_folders_string()).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
            sc(24),
            sc(y_cur),
            sc(504),
            sc(28),
            hwnd,
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        )
    };
    unsafe { SendMessageW(edit_excl, WM_SETFONT, font_ui as usize, 1); }
    y_cur += 44;

    // Action buttons row
    let mk_btn = |text: &str, bx: i32, bw: i32, id: usize, def: bool| {
        let h = unsafe {
            CreateWindowExW(
                0, wide_z("BUTTON").as_ptr(), wide_z(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | if def { BS_DEFPUSHBUTTON } else { BS_PUSHBUTTON },
                sc(bx), sc(y_cur), sc(bw), sc(32),
                hwnd, id as *mut c_void, hinst, ptr::null_mut(),
            )
        };
        unsafe { SendMessageW(h, WM_SETFONT, font_ui as usize, 1); }
        h
    };
    mk_btn("Rebuild Full Index", 24, 150, ID_REBUILD, false);
    mk_btn("Cancel", 320, 95, ID_CANCEL, false);
    mk_btn("Save & Apply", 425, 105, ID_SAVE, true);

    let mut state = Box::new(DialogState {
        done: false,
        saved: false,
        rebuild_requested: false,
        palette,
        brush_bg: unsafe { CreateSolidBrush(palette.bg) },
        brush_surface: unsafe { CreateSolidBrush(palette.surface) },
        font_ui,
        font_sec,
        chk_start_min,
        chk_close_tray,
        chk_topmost,
        cmb_hotkey,
        cmb_dblclick,
        cmb_theme,
        cmb_font,
        chk_col_size,
        chk_col_date,
        chk_match_path,
        chk_case_sens,
        chk_show_hidden,
        chk_auto_rem,
        edit_excl,
        drive_checks,
        result: current.clone(),
    });

    let raw = &mut *state as *mut DialogState;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
        EnableWindow(parent, 0);
        SetForegroundWindow(hwnd);
    }

    let mut msg: Msg = unsafe { std::mem::zeroed() };
    while !state.done && unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        EnableWindow(parent, 1);
        SetForegroundWindow(parent);
        DeleteObject(state.brush_bg);
        DeleteObject(state.brush_surface);
        DeleteObject(state.font_ui);
        DeleteObject(state.font_sec);
    }

    SettingsOutcome {
        saved: state.saved,
        rebuild_requested: state.rebuild_requested,
        settings: state.result,
    }
}
