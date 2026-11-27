//! Live multi-filesystem indexing engine hosted inside `findit_service.exe`.
//!
//! Automatically indexes ALL mounted Windows drives:
//! - NTFS (`C:\`, etc.): direct MFT enumeration (`FSCTL_ENUM_USN_DATA`) + live
//!   overlapped USN Change Journal watcher, with automatic `FindFirstFileExW` fallback.
//! - APFS / HFS+ / exFAT / FAT32 / ReFS / USB (`D:\`, `E:\`, `F:\`, etc.): lock-free
//!   parallel per-drive `FindFirstFileExW(LARGE_FETCH)` scans + live `ApfsReaderService`
//!   drive-letter sync + event-driven Plug-and-Play arrival/removal.

use findit_index::{EntryFlags, FileIndex, SearchOptions, SortField, SortOrder, VolumeKind};
use findit_volumes::cache::{VolumeCheckpoint, load_cache, save_cache};
use findit_volumes::drives::{MountedDrive, list_all_mounted_drives};
use findit_volumes::exfat::{
    commit_detached_scan, scan_directory_tree, scan_directory_tree_detached,
};
use findit_volumes::ipc_proto::{
    DriveInfoRow, QFLAG_CASE_SENSITIVE, QFLAG_HIDE_HIDDEN, QFLAG_MATCH_PATH, QueryResponse,
    QueryRow, StatusInfo,
};
use findit_volumes::ntfs::{
    NtfsVolumeDesc, query_usn_journal, replay_usn_deltas, scan_ntfs_volume, stat_file_readonly,
    watch_usn_journal_loop,
};
use findit_volumes::pnp::{PnpEvent, PnpWatcher};
use findit_volumes::settings::AppSettings;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

pub fn default_cache_path() -> PathBuf {
    if let Ok(pd) = std::env::var("ProgramData") {
        let dir = PathBuf::from(pd).join("FindIt");
        if std::fs::create_dir_all(&dir).is_ok() {
            return dir.join("findit.db");
        }
    }
    std::env::temp_dir().join("findit_cache.db")
}

struct WatcherTrack {
    stop: Arc<AtomicBool>,
    cursor: Arc<AtomicI64>,
    volume_id: u16,
    journal_id: u64,
}

pub struct IndexEngine {
    pub index: Arc<RwLock<FileIndex>>,
    checkpoints: Mutex<HashMap<u16, VolumeCheckpoint>>,
    ntfs_watchers: Mutex<HashMap<char, WatcherTrack>>,
    settings: RwLock<AppSettings>,
    pnp_watcher: Mutex<Option<PnpWatcher>>,
    active_scans: AtomicUsize,
    pub allow_disk_scan: bool,
    pub is_service: bool,
    pub cache_path: PathBuf,
    global_stop: Arc<AtomicBool>,
}

impl IndexEngine {
    pub fn new(allow_disk_scan: bool, is_service: bool, cache_path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            index: Arc::new(RwLock::new(FileIndex::new())),
            checkpoints: Mutex::new(HashMap::new()),
            ntfs_watchers: Mutex::new(HashMap::new()),
            settings: RwLock::new(AppSettings::load_default()),
            pnp_watcher: Mutex::new(None),
            active_scans: AtomicUsize::new(0),
            allow_disk_scan,
            is_service,
            cache_path,
            global_stop: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn is_indexing(&self) -> bool {
        self.active_scans.load(Ordering::Relaxed) > 0
    }

    /// Seed a single local folder into the index (used for safe offline testing without physical disks).
    pub fn seed_directory(&self, dir: &Path) -> Result<usize, String> {
        let mut idx = self.index.write().map_err(|_| "index lock poisoned")?;
        let summary = scan_directory_tree(dir, VolumeKind::Other, "TestSeed", 0, &mut idx, None)?;
        Ok(summary.entries_indexed)
    }

    /// Start background indexing + Plug-and-Play watcher if `allow_disk_scan` is true.
    pub fn start_background(self: &Arc<Self>) {
        if !self.allow_disk_scan {
            return;
        }
        let eng = self.clone();
        std::thread::spawn(move || {
            eng.initial_load_and_scan();
            eng.start_pnp_watcher();
        });
    }

    fn initial_load_and_scan(self: &Arc<Self>) {
        self.active_scans.fetch_add(1, Ordering::SeqCst);

        // 1. Load saved binary cache immediately so search is instant at boot.
        if let Ok(loaded) = load_cache(&self.cache_path) {
            if let Ok(mut idx) = self.index.write() {
                *idx = loaded.index;
            }
            if let Ok(mut cps) = self.checkpoints.lock() {
                *cps = loaded.checkpoints;
            }
        }

        // 2. Sync ALL mounted drives (NTFS + exFAT + FAT32 + APFS + HFS+ + ReFS).
        self.sync_all_drives(false);

        self.active_scans.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn reload_settings_and_sync(self: &Arc<Self>) {
        if let Ok(mut s) = self.settings.write() {
            *s = AppSettings::load_default();
        }
        if !self.allow_disk_scan {
            return;
        }
        let eng = self.clone();
        std::thread::spawn(move || {
            eng.active_scans.fetch_add(1, Ordering::SeqCst);
            eng.sync_all_drives(false);
            eng.active_scans.fetch_sub(1, Ordering::SeqCst);
        });
    }

    pub fn trigger_rescan(self: &Arc<Self>, force_rebuild: bool) {
        if !self.allow_disk_scan {
            return;
        }
        let eng = self.clone();
        std::thread::spawn(move || {
            eng.active_scans.fetch_add(1, Ordering::SeqCst);
            if force_rebuild {
                // Stop existing NTFS watchers and clear index cleanly before full rebuild.
                if let Ok(mut w) = eng.ntfs_watchers.lock() {
                    for (_, track) in w.drain() {
                        track.stop.store(true, Ordering::SeqCst);
                    }
                }
                if let Ok(mut idx) = eng.index.write() {
                    *idx = FileIndex::new();
                }
                if let Ok(mut cps) = eng.checkpoints.lock() {
                    cps.clear();
                }
            }
            eng.sync_all_drives(force_rebuild);
            eng.active_scans.fetch_sub(1, Ordering::SeqCst);
        });
    }

    /// Synchronize EVERY mounted drive (`C:`, `D:`, `E:`, `F:`, etc.) cleanly in parallel.
    fn sync_all_drives(self: &Arc<Self>, force_rescan: bool) {
        let cfg = self
            .settings
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let mounted = list_all_mounted_drives();

        let enabled_letters: HashSet<u8> = mounted
            .iter()
            .filter(|d| {
                cfg.is_drive_enabled(d.drive_letter)
                    && (!d.is_removable || cfg.auto_index_removable)
            })
            .map(|d| d.drive_letter.to_ascii_lowercase() as u8)
            .collect();

        // Remove volumes that were unplugged or disabled in Settings.
        if let Ok(mut idx) = self.index.write() {
            let stale: Vec<(u16, Option<char>)> = idx
                .volumes()
                .iter()
                .filter(|v| {
                    v.online
                        && v.drive_letter
                            .is_some_and(|dl| !enabled_letters.contains(&dl))
                })
                .map(|v| (v.id, v.drive_letter.map(|b| (b as char).to_ascii_uppercase())))
                .collect();
            for (vid, ch_opt) in stale {
                if let Some(ch) = ch_opt {
                    if let Ok(mut w) = self.ntfs_watchers.lock() {
                        if let Some(track) = w.remove(&ch) {
                            track.stop.store(true, Ordering::SeqCst);
                        }
                    }
                }
                idx.remove_volume(vid);
            }
        }

        let mut parallel_scans: Vec<MountedDrive> = Vec::new();

        for d in mounted {
            if self.global_stop.load(Ordering::Relaxed) {
                break;
            }
            if !cfg.is_drive_enabled(d.drive_letter) {
                continue;
            }
            if d.is_removable && !cfg.auto_index_removable {
                continue;
            }

            if d.kind == VolumeKind::Ntfs {
                // Try fast NTFS MFT + USN watcher; fall back to parallel dir scan if MFT fails.
                if !self.try_sync_ntfs_drive(&d, force_rescan) {
                    parallel_scans.push(d);
                }
            } else {
                // APFS, HFS+, exFAT, FAT32, ReFS, WinFsp, etc.
                let dl = d.drive_letter.to_ascii_lowercase() as u8;
                let already_indexed = !force_rescan
                    && self.index.read().is_ok_and(|idx| {
                        idx.volumes().iter().any(|v| {
                            v.online
                                && v.drive_letter == Some(dl)
                                && (v.serial == d.serial as u64 || d.serial == 0)
                                && v.kind == d.kind
                        })
                    });
                if !already_indexed {
                    parallel_scans.push(d);
                }
            }
        }

        // Scan all non-NTFS (or NTFS-fallback) drives in PARALLEL without holding the index lock!
        if !parallel_scans.is_empty() {
            let mut handles = Vec::with_capacity(parallel_scans.len());
            for drive in parallel_scans {
                let eng = self.clone();
                let excl = cfg.excluded_folders.clone();
                self.active_scans.fetch_add(1, Ordering::SeqCst);
                handles.push(std::thread::spawn(move || {
                    let root = PathBuf::from(&drive.root_path);
                    let detached = scan_directory_tree_detached(
                        &root,
                        drive.kind,
                        drive.label.clone(),
                        drive.serial as u64,
                        &excl,
                        Some(&eng.global_stop),
                    );
                    if !detached.cancelled {
                        if let Ok(mut idx) = eng.index.write() {
                            let dl = drive.drive_letter.to_ascii_lowercase() as u8;
                            let old: Vec<u16> = idx
                                .volumes()
                                .iter()
                                .filter(|v| v.online && v.drive_letter == Some(dl))
                                .map(|v| v.id)
                                .collect();
                            for vid in old {
                                idx.remove_volume(vid);
                            }
                            commit_detached_scan(&mut idx, &detached);
                        }
                    }
                    eng.active_scans.fetch_sub(1, Ordering::SeqCst);
                }));
            }
            for h in handles {
                let _ = h.join();
            }
        }

        self.save_snapshot();
    }

    /// Returns `true` if the NTFS drive was handled cleanly via MFT/USN; `false` to fall back to dir scan.
    fn try_sync_ntfs_drive(self: &Arc<Self>, drive: &MountedDrive, force_rescan: bool) -> bool {
        if !force_rescan
            && self
                .ntfs_watchers
                .lock()
                .is_ok_and(|w| w.contains_key(&drive.drive_letter))
        {
            return true;
        }

        let desc = NtfsVolumeDesc {
            drive_letter: drive.drive_letter,
            root_path: drive.root_path.clone(),
            label: drive.label.clone(),
            serial: drive.serial,
        };

        // Fast path: cached NTFS volume + matching serial + USN journal -> instant delta replay!
        if !force_rescan {
            let cached_match: Option<(u16, VolumeCheckpoint)> = (|| {
                let idx = self.index.read().ok()?;
                let vol = idx.volumes().iter().find(|v| {
                    v.kind == VolumeKind::Ntfs
                        && v.online
                        && v.serial == desc.serial as u64
                        && v.drive_letter == Some(desc.drive_letter.to_ascii_lowercase() as u8)
                })?;
                let cp = self.checkpoints.lock().ok()?.get(&vol.id).copied()?;
                if cp.usn_journal_id != 0 {
                    Some((vol.id, cp))
                } else {
                    None
                }
            })();

            if let Some((vol_id, cp)) = cached_match {
                if let Ok(live_j) = query_usn_journal(desc.drive_letter) {
                    if live_j.journal_id == cp.usn_journal_id && cp.next_usn >= live_j.first_usn {
                        if let Ok(mut idx) = self.index.write() {
                            if let Ok((new_usn, _)) = replay_usn_deltas(
                                desc.drive_letter,
                                vol_id,
                                live_j.journal_id,
                                cp.next_usn,
                                &mut idx,
                            ) {
                                drop(idx);
                                if let Ok(mut cps) = self.checkpoints.lock() {
                                    cps.insert(
                                        vol_id,
                                        VolumeCheckpoint {
                                            usn_journal_id: live_j.journal_id,
                                            next_usn: new_usn,
                                            apfs_xid: 0,
                                        },
                                    );
                                }
                                self.spawn_ntfs_watcher(
                                    desc.drive_letter,
                                    vol_id,
                                    live_j.journal_id,
                                    new_usn,
                                );
                                return true;
                            }
                        }
                    }
                }
            }
        }

        // Full MFT enumeration via `FSCTL_ENUM_USN_DATA`.
        let Ok(mut idx) = self.index.write() else {
            return false;
        };
        let stale: Vec<u16> = idx
            .volumes()
            .iter()
            .filter(|v| {
                v.online && v.drive_letter == Some(desc.drive_letter.to_ascii_lowercase() as u8)
            })
            .map(|v| v.id)
            .collect();
        for vid in stale {
            idx.remove_volume(vid);
        }
        match scan_ntfs_volume(&desc, &mut idx) {
            Ok(summary) => {
                drop(idx);
                if summary.journal.journal_id != 0 {
                    if let Ok(mut cps) = self.checkpoints.lock() {
                        cps.insert(
                            summary.volume_id,
                            VolumeCheckpoint {
                                usn_journal_id: summary.journal.journal_id,
                                next_usn: summary.journal.next_usn,
                                apfs_xid: 0,
                            },
                        );
                    }
                    self.spawn_ntfs_watcher(
                        desc.drive_letter,
                        summary.volume_id,
                        summary.journal.journal_id,
                        summary.journal.next_usn,
                    );
                }
                true
            }
            Err(_) => false,
        }
    }

    fn spawn_ntfs_watcher(
        self: &Arc<Self>,
        drive_letter: char,
        volume_id: u16,
        journal_id: u64,
        next_usn: i64,
    ) {
        let stop = Arc::new(AtomicBool::new(false));
        let cursor = Arc::new(AtomicI64::new(next_usn));
        if let Ok(mut w) = self.ntfs_watchers.lock() {
            if let Some(old) = w.insert(
                drive_letter,
                WatcherTrack {
                    stop: stop.clone(),
                    cursor: cursor.clone(),
                    volume_id,
                    journal_id,
                },
            ) {
                old.stop.store(true, Ordering::SeqCst);
            }
        }
        let idx = self.index.clone();
        std::thread::spawn(move || {
            let _ = watch_usn_journal_loop(
                drive_letter,
                volume_id,
                journal_id,
                next_usn,
                idx,
                stop,
                Some(cursor),
            );
        });
    }

    fn start_pnp_watcher(self: &Arc<Self>) {
        let eng = self.clone();
        let watcher = PnpWatcher::start(move |ev| {
            let eng_c = eng.clone();
            std::thread::spawn(move || match ev {
                PnpEvent::VolumesArrived(_) | PnpEvent::PhysicalDiskChanged => {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    eng_c.active_scans.fetch_add(1, Ordering::SeqCst);
                    eng_c.sync_all_drives(false);
                    eng_c.active_scans.fetch_sub(1, Ordering::SeqCst);
                }
                PnpEvent::VolumesRemoved(letters) => {
                    for ch in &letters {
                        if let Ok(mut w) = eng_c.ntfs_watchers.lock() {
                            if let Some(track) = w.remove(ch) {
                                track.stop.store(true, Ordering::SeqCst);
                            }
                        }
                    }
                    if let Ok(mut idx) = eng_c.index.write() {
                        let lower_letters: Vec<u8> = letters
                            .iter()
                            .map(|c| c.to_ascii_lowercase() as u8)
                            .collect();
                        let gone: Vec<u16> = idx
                            .volumes()
                            .iter()
                            .filter(|v| {
                                v.online
                                    && v.drive_letter
                                        .is_some_and(|l| lower_letters.contains(&l))
                            })
                            .map(|v| v.id)
                            .collect();
                        for vid in gone {
                            idx.remove_volume(vid);
                        }
                    }
                }
            });
        });
        if let Ok(mut g) = self.pnp_watcher.lock() {
            *g = Some(watcher);
        }
    }

    pub fn query(
        &self,
        sort_field: SortField,
        sort_order: SortOrder,
        offset: usize,
        count: usize,
        flags: u32,
        query: &str,
    ) -> QueryResponse {
        let Ok(idx) = self.index.read() else {
            return QueryResponse::default();
        };
        let clamped_count = count.min(5_000);
        let opts = SearchOptions {
            sort_field,
            sort_order,
            limit: Some(offset.saturating_add(clamped_count)),
            parallel: true,
            hide_hidden: (flags & QFLAG_HIDE_HIDDEN) != 0,
            match_path: (flags & QFLAG_MATCH_PATH) != 0,
            case_sensitive: (flags & QFLAG_CASE_SENSITIVE) != 0,
        };
        let res = idx.search(query, opts, None);
        let slice = if offset < res.ids.len() {
            &res.ids[offset..res.ids.len().min(offset + clamped_count)]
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
            let is_dir = hot.is_some_and(|h| (h.flags & EntryFlags::IS_DIR) != 0);
            let name = idx.name(id).to_string();

            let mut size = meta.size;
            let mut mtime_ns = meta.mtime_ns;
            if !is_dir && size == 0 && self.allow_disk_scan {
                let full = if parent_buf.ends_with('\\') {
                    format!("{parent_buf}{name}")
                } else {
                    format!("{parent_buf}\\{name}")
                };
                if let Some((sz, mt)) = stat_file_readonly(&full) {
                    size = sz;
                    if mtime_ns == 0 {
                        mtime_ns = mt;
                    }
                }
            }

            rows.push(QueryRow {
                name,
                parent_path: parent_buf.clone(),
                size,
                mtime_ns,
                is_dir,
            });
        }
        QueryResponse {
            total_matches: res.total_matches,
            elapsed_us: res.elapsed_us,
            rows,
        }
    }

    pub fn drives(&self) -> Vec<DriveInfoRow> {
        let Ok(idx) = self.index.read() else {
            return Vec::new();
        };
        idx.volumes()
            .iter()
            .filter(|v| v.online)
            .map(|v| DriveInfoRow {
                root_path: v.root_path.clone(),
                label: v.label.clone(),
                kind: v.kind.as_str().to_string(),
                online: v.online,
            })
            .collect()
    }

    pub fn status(&self) -> StatusInfo {
        let st = self
            .index
            .read()
            .map(|idx| idx.stats())
            .unwrap_or_default();
        StatusInfo {
            alive_entries: st.alive_entries,
            volumes: st.volumes,
            online_volumes: st.online_volumes,
            indexing: self.is_indexing(),
            is_service: self.is_service,
            ram_bytes: st.estimated_ram_bytes,
        }
    }

    pub fn save_snapshot(&self) {
        if let (Ok(watchers), Ok(mut cps)) = (self.ntfs_watchers.lock(), self.checkpoints.lock()) {
            for track in watchers.values() {
                cps.insert(
                    track.volume_id,
                    VolumeCheckpoint {
                        usn_journal_id: track.journal_id,
                        next_usn: track.cursor.load(Ordering::Relaxed),
                        apfs_xid: 0,
                    },
                );
            }
        }
        if let (Ok(idx), Ok(cps)) = (self.index.read(), self.checkpoints.lock()) {
            if !idx.is_empty() {
                let _ = save_cache(&self.cache_path, &idx, &cps);
            }
        }
    }

    pub fn shutdown(&self) {
        self.global_stop.store(true, Ordering::SeqCst);
        if let Ok(mut pnp) = self.pnp_watcher.lock() {
            if let Some(w) = pnp.take() {
                w.stop();
            }
        }
        if let Ok(mut w) = self.ntfs_watchers.lock() {
            for (_, track) in w.drain() {
                track.stop.store(true, Ordering::SeqCst);
            }
        }
        if self.allow_disk_scan {
            self.save_snapshot();
        }
    }
}
