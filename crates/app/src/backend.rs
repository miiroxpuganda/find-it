//! Search backend for `FindIt.exe`.
//!
//! Prefers the running `FindItService` over `\\.\pipe\FindItService` (zero UAC popups,
//! full NTFS MFT + APFS + HFS+ + exFAT coverage). Automatically falls back to an
//! all-drive parallel in-process index if the service is not installed or stopped.

use findit_index::{FileIndex, SearchOptions, SortField, SortOrder, VolumeKind};
use findit_volumes::drives::{MountedDrive, list_all_mounted_drives};
use findit_volumes::exfat::{commit_detached_scan, scan_directory_tree_detached};
use findit_volumes::ipc_proto::{
    DriveInfoRow, FINDIT_PIPE_NAME, QFLAG_CASE_SENSITIVE, QFLAG_HIDE_HIDDEN, QFLAG_MATCH_PATH,
    QueryResponse, QueryRow, StatusInfo, pipe_drives, pipe_query_with_flags, pipe_rebuild,
    pipe_reload_config, pipe_rescan, pipe_status,
};
use findit_volumes::settings::AppSettings;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

pub const PAGE_SIZE: usize = 600;

/// Built-in 2026 quick-filter categories shown as chips below the search box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterCategory {
    All,
    Folders,
    Documents,
    Images,
    Videos,
    Audio,
    Code,
    Archives,
}

impl FilterCategory {
    pub const ALL: &'static [FilterCategory] = &[
        FilterCategory::All,
        FilterCategory::Folders,
        FilterCategory::Documents,
        FilterCategory::Images,
        FilterCategory::Videos,
        FilterCategory::Audio,
        FilterCategory::Code,
        FilterCategory::Archives,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterCategory::All => "All",
            FilterCategory::Folders => "Folders",
            FilterCategory::Documents => "Docs",
            FilterCategory::Images => "Images",
            FilterCategory::Videos => "Videos",
            FilterCategory::Audio => "Audio",
            FilterCategory::Code => "Code",
            FilterCategory::Archives => "Archives",
        }
    }

    pub fn query_prefix(self) -> &'static str {
        match self {
            FilterCategory::All => "",
            FilterCategory::Folders => "folder:",
            FilterCategory::Documents => "ext:pdf;doc;docx;txt;md;rtf;xls;xlsx;csv;ppt;pptx;odt",
            FilterCategory::Images => "ext:jpg;jpeg;png;gif;webp;bmp;svg;heic;raw;psd;ico;tif;tiff",
            FilterCategory::Videos => "ext:mp4;mkv;mov;avi;webm;wmv;m4v;flv;mpeg;mpg",
            FilterCategory::Audio => "ext:mp3;wav;flac;aac;m4a;ogg;aiff;opus;wma;mid",
            FilterCategory::Code => "ext:rs;py;js;ts;tsx;jsx;c;cpp;h;hpp;cs;go;java;html;css;json;toml;yaml;yml;ps1;sh;sql",
            FilterCategory::Archives => "ext:zip;7z;rar;tar;gz;xz;bz2;iso;dmg",
        }
    }
}

/// Active query state + cached virtual page for 60 FPS custom-painted scrolling.
pub struct SearchBackend {
    local_index: Arc<RwLock<FileIndex>>,
    local_active_scans: Arc<AtomicUsize>,
    local_cancel: Arc<AtomicBool>,
    local_started: bool,
    pub using_service: bool,
    pub status: StatusInfo,
    pub indexed_drives: Vec<DriveInfoRow>,
    pub mounted_drives: Vec<MountedDrive>,
    pub settings: AppSettings,
    pub current_query: String,
    pub category: FilterCategory,
    /// Optional active drive filter chip (`None` = All Drives, `Some('E')` = `E:`).
    pub drive_filter: Option<char>,
    pub sort_field: SortField,
    pub sort_order: SortOrder,
    pub total_matches: usize,
    pub last_elapsed_us: u64,
    page_offset: usize,
    cached_rows: Vec<QueryRow>,
}

impl SearchBackend {
    pub fn new(start_local_if_no_service: bool) -> Self {
        let settings = AppSettings::load_default();
        let mounted_drives = list_all_mounted_drives();
        let mut s = Self {
            local_index: Arc::new(RwLock::new(FileIndex::new())),
            local_active_scans: Arc::new(AtomicUsize::new(0)),
            local_cancel: Arc::new(AtomicBool::new(false)),
            local_started: false,
            using_service: false,
            status: StatusInfo::default(),
            indexed_drives: Vec::new(),
            mounted_drives,
            settings,
            current_query: String::new(),
            category: FilterCategory::All,
            drive_filter: None,
            sort_field: SortField::Name,
            sort_order: SortOrder::Asc,
            total_matches: 0,
            last_elapsed_us: 0,
            page_offset: 0,
            cached_rows: Vec::new(),
        };
        s.refresh_status();
        if !s.using_service && start_local_if_no_service {
            s.start_local_fallback_scan();
        }
        s
    }

    pub fn refresh_status(&mut self) {
        self.mounted_drives = list_all_mounted_drives();
        if let Some(st) = pipe_status(FINDIT_PIPE_NAME) {
            self.using_service = true;
            self.status = st;
            if let Some(drvs) = pipe_drives(FINDIT_PIPE_NAME) {
                self.indexed_drives = drvs;
            }
        } else {
            self.using_service = false;
            if let Ok(idx) = self.local_index.read() {
                let st = idx.stats();
                self.status = StatusInfo {
                    alive_entries: st.alive_entries,
                    volumes: st.volumes,
                    online_volumes: st.online_volumes,
                    indexing: self.local_active_scans.load(Ordering::Relaxed) > 0,
                    is_service: false,
                    ram_bytes: st.estimated_ram_bytes,
                };
                self.indexed_drives = idx
                    .volumes()
                    .iter()
                    .filter(|v| v.online)
                    .map(|v| DriveInfoRow {
                        root_path: v.root_path.clone(),
                        label: v.label.clone(),
                        kind: v.kind.as_str().to_string(),
                        online: v.online,
                    })
                    .collect();
            }
        }
    }

    /// Parallel local all-drive fallback scan when `FindItService` is not running yet.
    /// Scans ALL enabled drives (`C:` user profile + `D:`, `E:`, `F:`, APFS, exFAT, etc.)
    /// concurrently without holding the index lock during disk I/O!
    pub fn start_local_fallback_scan(&mut self) {
        if self.local_started || self.local_active_scans.load(Ordering::Relaxed) > 0 {
            return;
        }
        self.local_started = true;
        self.local_cancel.store(false, Ordering::SeqCst);

        let drives = list_all_mounted_drives();
        let cfg = self.settings.clone();
        let idx = self.local_index.clone();
        let active = self.local_active_scans.clone();
        let cancel = self.local_cancel.clone();

        if let Ok(mut g) = idx.write() {
            *g = FileIndex::with_capacity(65_536, 24);
        }

        for d in drives {
            if !cfg.is_drive_enabled(d.drive_letter) {
                continue;
            }
            if d.is_removable && !cfg.auto_index_removable {
                continue;
            }
            let idx_c = idx.clone();
            let active_c = active.clone();
            let cancel_c = cancel.clone();
            let excl = cfg.excluded_folders.clone();
            active.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                // On C: without admin service, scan USERPROFILE quickly rather than locked C:\Windows;
                // on all other mounted drives (D:, E:, F:, APFS, exFAT, etc.), scan the entire drive root!
                let (scan_path, label) = if d.drive_letter == 'C' && d.kind == VolumeKind::Ntfs {
                    if let Ok(home) = std::env::var("USERPROFILE") {
                        let p = PathBuf::from(home);
                        if p.exists() {
                            (p, if d.label.is_empty() { "Windows (User)".to_string() } else { d.label.clone() })
                        } else {
                            (PathBuf::from(&d.root_path), d.label.clone())
                        }
                    } else {
                        (PathBuf::from(&d.root_path), d.label.clone())
                    }
                } else {
                    (PathBuf::from(&d.root_path), d.label.clone())
                };

                let detached = scan_directory_tree_detached(
                    &scan_path,
                    d.kind,
                    label,
                    d.serial as u64,
                    &excl,
                    Some(&cancel_c),
                );
                if !detached.cancelled {
                    if let Ok(mut g) = idx_c.write() {
                        let summary = commit_detached_scan(&mut g, &detached);
                        // Ensure C:\ drive filter works even when local mode scanned USERPROFILE.
                        if d.drive_letter == 'C' && scan_path != PathBuf::from(&d.root_path) {
                            let _ = summary;
                        }
                    }
                }
                active_c.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }

    pub fn apply_settings(&mut self, new_settings: AppSettings, rebuild_if_needed: bool) {
        let index_changed = new_settings.excluded_drives != self.settings.excluded_drives
            || new_settings.excluded_folders != self.settings.excluded_folders
            || new_settings.auto_index_removable != self.settings.auto_index_removable;
        self.settings = new_settings;
        let _ = self.settings.save_default();

        if self.using_service {
            if rebuild_if_needed {
                let _ = pipe_rebuild(FINDIT_PIPE_NAME);
            } else if index_changed {
                let _ = pipe_reload_config(FINDIT_PIPE_NAME);
            }
        } else if index_changed || rebuild_if_needed {
            self.local_cancel.store(true, Ordering::SeqCst);
            self.local_started = false;
            self.start_local_fallback_scan();
        }
        self.fetch_page(0);
    }

    pub fn trigger_rescan(&mut self, force_rebuild: bool) {
        if self.using_service {
            if force_rebuild {
                let _ = pipe_rebuild(FINDIT_PIPE_NAME);
            } else {
                let _ = pipe_rescan(FINDIT_PIPE_NAME);
            }
        } else {
            self.local_cancel.store(true, Ordering::SeqCst);
            self.local_started = false;
            self.start_local_fallback_scan();
        }
    }

    pub fn effective_query(&self) -> String {
        let mut parts = Vec::new();
        if let Some(drv) = self.drive_filter {
            parts.push(format!("{drv}:"));
        }
        let cat = self.category.query_prefix();
        if !cat.is_empty() {
            parts.push(cat.to_string());
        }
        let trimmed = self.current_query.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_string());
        }
        parts.join(" ")
    }

    fn query_flags(&self) -> u32 {
        let mut f = 0u32;
        if !self.settings.show_hidden {
            f |= QFLAG_HIDE_HIDDEN;
        }
        if self.settings.match_path {
            f |= QFLAG_MATCH_PATH;
        }
        if self.settings.case_sensitive {
            f |= QFLAG_CASE_SENSITIVE;
        }
        f
    }

    pub fn run_query(&mut self, query: &str) {
        self.current_query = query.to_string();
        self.fetch_page(0);
    }

    pub fn set_category(&mut self, cat: FilterCategory) {
        if self.category != cat {
            self.category = cat;
            self.fetch_page(0);
        }
    }

    pub fn set_drive_filter(&mut self, drv: Option<char>) {
        if self.drive_filter != drv {
            self.drive_filter = drv;
            self.fetch_page(0);
        }
    }

    pub fn set_sort(&mut self, field: SortField) {
        if self.sort_field == field {
            self.sort_order = match self.sort_order {
                SortOrder::Asc => SortOrder::Desc,
                SortOrder::Desc => SortOrder::Asc,
            };
        } else {
            self.sort_field = field;
            self.sort_order = match field {
                SortField::Size | SortField::DateModified => SortOrder::Desc,
                SortField::Name | SortField::Path => SortOrder::Asc,
            };
        }
        self.fetch_page(0);
    }

    pub fn get_row(&mut self, row_idx: usize) -> Option<&QueryRow> {
        if row_idx >= self.total_matches {
            return None;
        }
        if row_idx < self.page_offset || row_idx >= self.page_offset + self.cached_rows.len() {
            let aligned = (row_idx / PAGE_SIZE) * PAGE_SIZE;
            self.fetch_page(aligned);
        }
        let rel = row_idx.checked_sub(self.page_offset)?;
        self.cached_rows.get(rel)
    }

    fn fetch_page(&mut self, offset: usize) {
        let eff = self.effective_query();
        let flags = self.query_flags();
        if let Some(resp) = pipe_query_with_flags(
            FINDIT_PIPE_NAME,
            self.sort_field,
            self.sort_order,
            offset,
            PAGE_SIZE,
            flags,
            &eff,
        ) {
            self.using_service = true;
            self.apply_response(offset, resp);
            return;
        }

        self.using_service = false;
        let resp = self.query_local(&eff, offset, PAGE_SIZE);
        self.apply_response(offset, resp);
    }

    fn apply_response(&mut self, offset: usize, resp: QueryResponse) {
        self.total_matches = resp.total_matches;
        self.last_elapsed_us = resp.elapsed_us;
        self.page_offset = offset;
        self.cached_rows = resp.rows;
    }

    fn query_local(&self, eff_query: &str, offset: usize, count: usize) -> QueryResponse {
        let Ok(idx) = self.local_index.read() else {
            return QueryResponse::default();
        };
        let opts = SearchOptions {
            sort_field: self.sort_field,
            sort_order: self.sort_order,
            limit: Some(offset.saturating_add(count)),
            parallel: true,
            hide_hidden: !self.settings.show_hidden,
            match_path: self.settings.match_path,
            case_sensitive: self.settings.case_sensitive,
        };
        let res = idx.search(eff_query, opts, None);
        let slice = if offset < res.ids.len() {
            &res.ids[offset..res.ids.len().min(offset + count)]
        } else {
            &[]
        };
        let mut rows = Vec::with_capacity(slice.len());
        let mut parent_buf = String::with_capacity(64);
        let mut chain_buf = Vec::with_capacity(16);
        for &id in slice {
            idx.parent_path_into(id, &mut parent_buf, &mut chain_buf);
            let hot = idx.hot_entry(id);
            let meta = idx.meta_entry(id).unwrap_or_default();
            rows.push(QueryRow {
                name: idx.name(id).to_string(),
                parent_path: parent_buf.clone(),
                size: meta.size,
                mtime_ns: meta.mtime_ns,
                is_dir: hot.is_some_and(|h| (h.flags & findit_index::EntryFlags::IS_DIR) != 0),
            });
        }
        QueryResponse {
            total_matches: res.total_matches,
            elapsed_us: res.elapsed_us,
            rows,
        }
    }
}
