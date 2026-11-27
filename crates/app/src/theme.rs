//! 2026 Fluent / Obsidian Dark & Daylight Light color palette tokens.

use findit_volumes::settings::ThemeMode;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

const HKEY_CURRENT_USER: isize = -2147483647;
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;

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

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: u32,
    pub surface: u32,
    pub surface_hover: u32,
    pub header_bg: u32,
    pub border: u32,
    pub border_focus: u32,
    pub row_hover: u32,
    pub row_selected: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub text: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub chip_bg: u32,
    pub chip_hover: u32,
    pub chip_active_bg: u32,
    pub chip_active_text: u32,
    pub scroll_track: u32,
    pub scroll_thumb: u32,
    pub status_ok: u32,
    pub status_warn: u32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: rgb(16, 19, 24),             // #101318 Obsidian Slate
            surface: rgb(25, 30, 38),        // #191E26 Elevated Pill / Card
            surface_hover: rgb(35, 42, 54),  // #232A36 Hover
            header_bg: rgb(20, 24, 31),      // #14181F Table Header
            border: rgb(42, 50, 63),         // #2A323F Crisp 1px Hairline
            border_focus: rgb(56, 189, 248), // #38BDF8 Sky Cyan Glow
            row_hover: rgb(26, 32, 42),      // #1A202A Subtle Row Hover
            row_selected: rgb(20, 46, 68),   // #142E44 Selection Surface
            accent: rgb(56, 189, 248),       // #38BDF8 Primary Accent
            accent_text: rgb(125, 211, 252), // #7DD3FC Highlighted Match
            text: rgb(241, 245, 249),        // #F1F5F9 Primary Text
            text_secondary: rgb(148, 163, 184), // #94A3B8 Path / Meta
            text_muted: rgb(100, 116, 139),  // #64748B Muted Hints
            chip_bg: rgb(25, 30, 38),
            chip_hover: rgb(36, 44, 56),
            chip_active_bg: rgb(12, 74, 110),
            chip_active_text: rgb(186, 230, 253),
            scroll_track: rgb(18, 22, 28),
            scroll_thumb: rgb(62, 74, 92),
            status_ok: rgb(52, 211, 153),    // #34D399 Emerald
            status_warn: rgb(251, 191, 36),  // #FBBF24 Amber
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            bg: rgb(245, 247, 251),          // #F5F7FB Daylight Canvas
            surface: rgb(255, 255, 255),     // #FFFFFF Elevated Card
            surface_hover: rgb(238, 242, 247),
            header_bg: rgb(248, 250, 252),
            border: rgb(222, 229, 238),      // #DEE5EE Subtle Border
            border_focus: rgb(2, 132, 199),  // #0284C7 Accent Blue
            row_hover: rgb(238, 243, 250),
            row_selected: rgb(219, 238, 254),
            accent: rgb(2, 132, 199),
            accent_text: rgb(3, 105, 161),
            text: rgb(15, 23, 42),           // #0F172A Slate 900
            text_secondary: rgb(71, 85, 105),// #475569 Slate 600
            text_muted: rgb(100, 116, 139),
            chip_bg: rgb(255, 255, 255),
            chip_hover: rgb(238, 242, 247),
            chip_active_bg: rgb(224, 242, 254),
            chip_active_text: rgb(3, 105, 161),
            scroll_track: rgb(241, 245, 249),
            scroll_thumb: rgb(184, 196, 212),
            status_ok: rgb(16, 185, 129),
            status_warn: rgb(217, 119, 6),
        }
    }

    pub fn for_mode(mode: ThemeMode) -> Self {
        let dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_uses_dark_theme(),
        };
        if dark { Self::dark() } else { Self::light() }
    }
}

pub fn system_uses_dark_theme() -> bool {
    let subkey: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let val: Vec<u16> = "AppsUseLightTheme"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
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

/// Choose a modern 2026 color badge for a file row based on directory/extension.
pub fn badge_for_entry(name: &str, is_dir: bool) -> (u32, &'static str) {
    if is_dir {
        return (rgb(245, 158, 11), "DIR"); // Amber Folder
    }
    let ext = name
        .rsplit('.')
        .next()
        .filter(|_| name.contains('.'))
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" => (rgb(168, 85, 247), "VID"),
        "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "aiff" | "opus" => (rgb(236, 72, 153), "AUD"),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "heic" | "raw" | "psd" => {
            (rgb(16, 185, 129), "IMG")
        }
        "pdf" => (rgb(239, 68, 68), "PDF"),
        "doc" | "docx" | "txt" | "md" | "rtf" | "odt" | "xls" | "xlsx" | "csv" | "ppt" | "pptx" => {
            (rgb(59, 130, 246), "DOC")
        }
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "cpp" | "h" | "cs" | "go" | "java"
        | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "ps1" | "sh" | "sql" => {
            (rgb(6, 182, 212), "DEV")
        }
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "iso" | "dmg" => (rgb(234, 179, 8), "ZIP"),
        "exe" | "msi" | "dll" | "bat" | "cmd" => (rgb(99, 102, 241), "APP"),
        _ => (rgb(100, 116, 139), "FILE"),
    }
}
