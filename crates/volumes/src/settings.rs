//! Persisted application & indexing settings (`settings.ini`, zero external crates).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "dark" => ThemeMode::Dark,
            "light" => ThemeMode::Light,
            _ => ThemeMode::System,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyPreset {
    AltSpace,
    CtrlAltF,
    CtrlShiftF,
    WinShiftF,
    Disabled,
}

impl HotkeyPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            HotkeyPreset::AltSpace => "alt_space",
            HotkeyPreset::CtrlAltF => "ctrl_alt_f",
            HotkeyPreset::CtrlShiftF => "ctrl_shift_f",
            HotkeyPreset::WinShiftF => "win_shift_f",
            HotkeyPreset::Disabled => "disabled",
        }
    }
    pub fn display(self) -> &'static str {
        match self {
            HotkeyPreset::AltSpace => "Alt+Space",
            HotkeyPreset::CtrlAltF => "Ctrl+Alt+F",
            HotkeyPreset::CtrlShiftF => "Ctrl+Shift+F",
            HotkeyPreset::WinShiftF => "Win+Shift+F",
            HotkeyPreset::Disabled => "Disabled",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "ctrl_alt_f" => HotkeyPreset::CtrlAltF,
            "ctrl_shift_f" => HotkeyPreset::CtrlShiftF,
            "win_shift_f" => HotkeyPreset::WinShiftF,
            "disabled" => HotkeyPreset::Disabled,
            _ => HotkeyPreset::AltSpace,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubleClickAction {
    OpenFile,
    OpenFolder,
}

impl DoubleClickAction {
    pub fn as_str(self) -> &'static str {
        match self {
            DoubleClickAction::OpenFile => "open_file",
            DoubleClickAction::OpenFolder => "open_folder",
        }
    }
    pub fn from_str(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("open_folder") {
            DoubleClickAction::OpenFolder
        } else {
            DoubleClickAction::OpenFile
        }
    }
}

/// Complete user & indexing configuration for Find It.
#[derive(Debug, Clone)]
pub struct AppSettings {
    // General
    pub start_minimized: bool,
    pub close_to_tray: bool,
    pub always_on_top: bool,
    pub hotkey: HotkeyPreset,
    pub double_click_action: DoubleClickAction,

    // Appearance (2026 UI)
    pub theme: ThemeMode,
    pub font_size: i32, // 13, 14, or 16
    pub show_size_col: bool,
    pub show_date_col: bool,

    // Search
    pub match_path: bool,
    pub case_sensitive: bool,
    pub show_hidden: bool,

    // Drives & Indexing
    pub auto_index_removable: bool,
    /// Uppercase drive letters explicitly excluded by the user (e.g. `{'G'}`).
    pub excluded_drives: HashSet<char>,
    /// Folder names / fragments skipped during directory scans (semicolon-separated in INI).
    pub excluded_folders: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            start_minimized: true,
            close_to_tray: true,
            always_on_top: false,
            hotkey: HotkeyPreset::AltSpace,
            double_click_action: DoubleClickAction::OpenFile,
            theme: ThemeMode::System,
            font_size: 14,
            show_size_col: true,
            show_date_col: true,
            match_path: false,
            case_sensitive: false,
            show_hidden: false,
            auto_index_removable: true,
            excluded_drives: HashSet::new(),
            excluded_folders: vec![
                "$Recycle.Bin".to_string(),
                "System Volume Information".to_string(),
                ".Spotlight-V100".to_string(),
                ".fseventsd".to_string(),
                ".Trashes".to_string(),
            ],
        }
    }
}

impl AppSettings {
    /// Shared settings path readable by both `FindIt.exe` and `FindItService`.
    pub fn default_path() -> PathBuf {
        if let Ok(pd) = std::env::var("ProgramData") {
            let dir = PathBuf::from(pd).join("FindIt");
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir.join("settings.ini");
            }
        }
        if let Ok(ap) = std::env::var("APPDATA") {
            let dir = PathBuf::from(ap).join("FindIt");
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir.join("settings.ini");
            }
        }
        std::env::temp_dir().join("findit_settings.ini")
    }

    pub fn load_default() -> Self {
        let p = Self::default_path();
        Self::load_from(&p).unwrap_or_default()
    }

    pub fn save_default(&self) -> Result<(), String> {
        let p = Self::default_path();
        self.save_to(&p)
    }

    pub fn is_drive_enabled(&self, drive_letter: char) -> bool {
        !self
            .excluded_drives
            .contains(&drive_letter.to_ascii_uppercase())
    }

    pub fn set_drive_enabled(&mut self, drive_letter: char, enabled: bool) {
        let up = drive_letter.to_ascii_uppercase();
        if enabled {
            self.excluded_drives.remove(&up);
        } else {
            self.excluded_drives.insert(up);
        }
    }

    pub fn is_folder_excluded(&self, folder_name: &str) -> bool {
        self.excluded_folders
            .iter()
            .any(|ex| !ex.is_empty() && folder_name.eq_ignore_ascii_case(ex.trim()))
    }

    pub fn excluded_folders_string(&self) -> String {
        self.excluded_folders.join("; ")
    }

    pub fn set_excluded_folders_from_str(&mut self, raw: &str) {
        self.excluded_folders = raw
            .split(|c| c == ';' || c == ',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }

    pub fn load_from(path: &Path) -> Result<Self, String> {
        let txt = std::fs::read_to_string(path).map_err(|e| format!("{e}"))?;
        let mut s = Self::default();
        for line in txt.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            let b = val.eq_ignore_ascii_case("true") || val == "1";
            match key {
                "start_minimized" => s.start_minimized = b,
                "close_to_tray" => s.close_to_tray = b,
                "always_on_top" => s.always_on_top = b,
                "hotkey" => s.hotkey = HotkeyPreset::from_str(val),
                "double_click_action" => s.double_click_action = DoubleClickAction::from_str(val),
                "theme" => s.theme = ThemeMode::from_str(val),
                "font_size" => {
                    if let Ok(n) = val.parse::<i32>() {
                        s.font_size = n.clamp(12, 18);
                    }
                }
                "show_size_col" => s.show_size_col = b,
                "show_date_col" => s.show_date_col = b,
                "match_path" => s.match_path = b,
                "case_sensitive" => s.case_sensitive = b,
                "show_hidden" => s.show_hidden = b,
                "auto_index_removable" => s.auto_index_removable = b,
                "excluded_drives" => {
                    s.excluded_drives = val
                        .chars()
                        .filter(|c| c.is_ascii_alphabetic())
                        .map(|c| c.to_ascii_uppercase())
                        .collect();
                }
                "excluded_folders" => s.set_excluded_folders_from_str(val),
                _ => {}
            }
        }
        Ok(s)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut ex_drives: Vec<char> = self.excluded_drives.iter().copied().collect();
        ex_drives.sort_unstable();
        let ex_drives_str: String = ex_drives.into_iter().collect();

        let body = format!(
            "# Find It Settings\n\
             start_minimized={}\n\
             close_to_tray={}\n\
             always_on_top={}\n\
             hotkey={}\n\
             double_click_action={}\n\
             theme={}\n\
             font_size={}\n\
             show_size_col={}\n\
             show_date_col={}\n\
             match_path={}\n\
             case_sensitive={}\n\
             show_hidden={}\n\
             auto_index_removable={}\n\
             excluded_drives={}\n\
             excluded_folders={}\n",
            self.start_minimized,
            self.close_to_tray,
            self.always_on_top,
            self.hotkey.as_str(),
            self.double_click_action.as_str(),
            self.theme.as_str(),
            self.font_size,
            self.show_size_col,
            self.show_date_col,
            self.match_path,
            self.case_sensitive,
            self.show_hidden,
            self.auto_index_removable,
            ex_drives_str,
            self.excluded_folders_string(),
        );
        std::fs::write(path, body).map_err(|e| format!("write settings failed: {e}"))
    }
}
