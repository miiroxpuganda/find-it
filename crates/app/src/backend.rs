//! Search backend for `FindIt.exe`.
//!
//! Prefers the running `FindItService` over `\\.\pipe\FindItService` (zero UAC popups,
//! full NTFS MFT + APFS/HFS+ + exFAT coverage). Automatically falls back to a clean
//! in-process local index if the service is not installed or stopped.

use findit_index::{FileIndex, SearchOptions, SortField, SortOrder, VolumeKind};
use findit_volumes::exfat::{list_fat_drives, scan_directory_tree};
use findit_volumes::ipc_proto::{
    FINDIT_PIPE_NAME, QueryResponse, QueryRow, StatusInfo, pipe_query, pipe_rescan, pipe_status,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

pub const PAGE_SIZE: usize = 1000;

/// Active query state + cached virtual page for flicker-free `LVS_OWNERDATA` scrolling.
pub struct SearchBackend {
    local_index: Arc<RwLock<FileIndex>>,
    local_scanning: Arc<AtomicBool>,
    local_started: bool,
    pub using_service: bool,
    pub status: StatusInfo,
    pub current_query: String,
    pub sort_field: SortField,
    pub sort_order: SortOrder,
    pub total_matches: usize,
    pub last_elapsed_us: u64,
    /// Start index of `cached_rows` inside the full sorted result set.
    page_offset: usize,
    cached_rows: Vec<QueryRow>,
}

impl SearchBackend {
    pub fn new(start_local_if_no_service: bool) -> Self {
        let mut s = Self {
            local_index: Arc::new(RwLock::new(FileIndex::new())),
            local_scanning: Arc::new(AtomicBool::new(false)),
            local_started: false,
            using_service: false,
            status: StatusInfo::default(),
            current_query: String::new(),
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
        if let Some(st) = pipe_status(FINDIT_PIPE_NAME) {
            self.using_service = true;
            self.status = st;
        } else {
            self.using_service = false;
            let (entries, vols, online, ram) = self
                .local_index
                .read()
                .map(|idx| {
                    let st = idx.stats();
                    (
                        st.alive_entries,
                        st.volumes,
                        st.online_volumes,
                        st.estimated_ram_bytes,
                    )
                })
                .unwrap_or((0, 0, 0, 0));
            self.status = StatusInfo {
                alive_entries: entries,
                volumes: vols,
                online_volumes: online,
                indexing: self.local_scanning.load(Ordering::Relaxed),
                is_service: false,
                ram_bytes: ram,
            };
        }
    }

    /// Background local fallback scan when `FindItService` is not installed yet.
    /// Scans `%USERPROFILE%` + any mounted exFAT/FAT32 drives strictly read-only.
    pub fn start_local_fallback_scan(&mut self) {
        if self.local_started || self.local_scanning.swap(true, Ordering::SeqCst) {
            return;
        }
        self.local_started = true;
        let idx = self.local_index.clone();
        let scanning = self.local_scanning.clone();
        std::thread::spawn(move || {
            let mut fresh = FileIndex::with_capacity(65_536, 24);
            if let Ok(home) = std::env::var("USERPROFILE") {
                let p = PathBuf::from(&home);
                if p.exists() {
                    let _ = scan_directory_tree(&p, VolumeKind::Ntfs, "UserProfile", 0, &mut fresh, None);
                }
            }
            for fat in list_fat_drives() {
                let p = PathBuf::from(&fat.root_path);
                let _ = scan_directory_tree(
                    &p,
                    fat.kind,
                    fat.label,
                    fat.serial as u64,
                    &mut fresh,
                    None,
                );
            }
            if let Ok(mut g) = idx.write() {
                *g = fresh;
            }
            scanning.store(false, Ordering::SeqCst);
        });
    }

    pub fn trigger_rescan(&mut self) {
        if self.using_service {
            let _ = pipe_rescan(FINDIT_PIPE_NAME);
        } else {
            self.local_started = false;
            self.start_local_fallback_scan();
        }
    }

    /// Execute a new search from offset 0.
    pub fn run_query(&mut self, query: &str) {
        self.current_query = query.to_string();
        self.fetch_page(0);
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

    /// Retrieve row `row_idx` for virtual ListView (`LVN_GETDISPINFO`), transparently
    /// loading a new page if the user scrolled outside `page_offset..page_offset+PAGE_SIZE`.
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
        // Always try the service pipe first so if FindItService just started, we upgrade seamlessly.
        if let Some(resp) = pipe_query(
            FINDIT_PIPE_NAME,
            self.sort_field,
            self.sort_order,
            offset,
            PAGE_SIZE,
            &self.current_query,
        ) {
            self.using_service = true;
            self.apply_response(offset, resp);
            return;
        }

        self.using_service = false;
        let resp = self.query_local(offset, PAGE_SIZE);
        self.apply_response(offset, resp);
    }

    fn apply_response(&mut self, offset: usize, resp: QueryResponse) {
        self.total_matches = resp.total_matches;
        self.last_elapsed_us = resp.elapsed_us;
        self.page_offset = offset;
        self.cached_rows = resp.rows;
    }

    fn query_local(&self, offset: usize, count: usize) -> QueryResponse {
        let Ok(idx) = self.local_index.read() else {
            return QueryResponse::default();
        };
        let opts = SearchOptions {
            sort_field: self.sort_field,
            sort_order: self.sort_order,
            limit: Some(offset.saturating_add(count)),
            parallel: true,
        };
        let res = idx.search(&self.current_query, opts, None);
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
