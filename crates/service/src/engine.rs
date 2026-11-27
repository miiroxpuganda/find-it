//! Live multi-filesystem indexing engine hosted inside `findit_service.exe`.
//!
//! Coordinates:
//! - NTFS MFT enumeration + live kernel-blocking USN Change Journal watchers
//! - Direct APFS & HFS+/HFSX B-tree indexing + `ApfsReaderService` drive-letter binding
//! - exFAT / FAT32 background scanning + Plug-and-Play arrival/removal
//! - Checksummed binary index cache (`findit.db`) for fast boot startup

use findit_index::{EntryFlags, FileIndex, SearchOptions, SortField, SortOrder, VolumeKind};
use findit_volumes::apfs_reader::{MacVolumeKey, query_apfs_reader_mounts, sync_mac_mount_roots};
use findit_volumes::cache::{VolumeCheckpoint, load_cache, save_cache};
use findit_volumes::exfat::{list_fat_drives, scan_directory_tree};
use findit_volumes::ipc_proto::{QueryResponse, QueryRow, StatusInfo};
use findit_volumes::macfs::scan_mounted_mac_volumes;
use findit_volumes::ntfs::{
    list_ntfs_drives, query_usn_journal, replay_usn_deltas, scan_ntfs_volume, stat_file_readonly,
    watch_usn_journal_loop,
};
use findit_volumes::pnp::{PnpEvent, PnpWatcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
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
    mac_bindings: Mutex<Vec<(u16, MacVolumeKey)>>,
    ntfs_watchers: Mutex<HashMap<char, WatcherTrack>>,
    pnp_watcher: Mutex<Option<PnpWatcher>>,
    pub indexing: AtomicBool,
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
            mac_bindings: Mutex::new(Vec::new()),
            ntfs_watchers: Mutex::new(HashMap::new()),
            pnp_watcher: Mutex::new(None),
            indexing: AtomicBool::new(false),
            allow_disk_scan,
            is_service,
            cache_path,
            global_stop: Arc::new(AtomicBool::new(false)),
        })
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
        self.indexing.store(true, Ordering::SeqCst);

        // 1. Try loading saved cache for fast boot startup.
        if let Ok(loaded) = load_cache(&self.cache_path) {
            if let Ok(mut idx) = self.index.write() {
                *idx = loaded.index;
            }
            if let Ok(mut cps) = self.checkpoints.lock() {
                *cps = loaded.checkpoints;
            }
        }

        // 2. Sync NTFS drives (USN delta catch-up if cached & matching, else full MFT scan).
        self.sync_ntfs_drives();

        // 3. Scan Mac APFS & HFS+/HFSX physical drives directly from on-disk B-trees + bind APFS Reader.
        self.rescan_mac_drives();

        // 4. Scan mounted exFAT / FAT32 USB drives.
        self.sync_fat_drives();

        // 5. Persist fresh snapshot cache.
        self.save_snapshot();
        self.indexing.store(false, Ordering::SeqCst);
    }

    pub fn trigger_rescan(self: &Arc<Self>) {
        if !self.allow_disk_scan {
            return;
        }
        if self.indexing.swap(true, Ordering::SeqCst) {
            return;
        }
        let eng = self.clone();
        std::thread::spawn(move || {
            eng.sync_ntfs_drives();
            eng.rescan_mac_drives();
            eng.sync_fat_drives();
            eng.save_snapshot();
            eng.indexing.store(false, Ordering::SeqCst);
        });
    }

    fn sync_ntfs_drives(self: &Arc<Self>) {
        let drives = list_ntfs_drives();
        for desc in drives {
            if self.global_stop.load(Ordering::Relaxed) {
                break;
            }
            // Skip if already actively watched.
            if self
                .ntfs_watchers
                .lock()
                .is_ok_and(|w| w.contains_key(&desc.drive_letter))
            {
                continue;
            }

            // Check if cached volume matches serial + USN journal ID for instant delta catch-up!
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

            let mut handled_via_delta = false;
            if let Some((vol_id, cp)) = cached_match {
                if let Ok(live_j) = query_usn_journal(desc.drive_letter) {
                    if live_j.journal_id == cp.usn_journal_id && cp.next_usn >= live_j.first_usn {
                        if let Ok(mut idx) = self.index.write() {
                            if let Ok((new_usn, _applied)) = replay_usn_deltas(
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
                                handled_via_delta = true;
                            }
                        }
                    }
                }
            }

            if !handled_via_delta {
                // Remove any stale cached copy of this drive letter before fresh MFT scan.
                if let Ok(mut idx) = self.index.write() {
                    let stale: Vec<u16> = idx
                        .volumes()
                        .iter()
                        .filter(|v| {
                            v.online
                                && v.drive_letter
                                    == Some(desc.drive_letter.to_ascii_lowercase() as u8)
                        })
                        .map(|v| v.id)
                        .collect();
                    for vid in stale {
                        idx.remove_volume(vid);
                    }
                    if let Ok(summary) = scan_ntfs_volume(&desc, &mut idx) {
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
                    }
                }
            }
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
            w.insert(
                drive_letter,
                WatcherTrack {
                    stop: stop.clone(),
                    cursor: cursor.clone(),
                    volume_id,
                    journal_id,
                },
            );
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

    fn rescan_mac_drives(self: &Arc<Self>) {
        let mounts = query_apfs_reader_mounts();
        // Remove previous Mac volumes and re-index cleanly from physical disks.
        let mut new_bindings = Vec::new();
        if let Ok(mut idx) = self.index.write() {
            let old_macs: Vec<u16> = idx
                .volumes()
                .iter()
                .filter(|v| v.online && (v.kind == VolumeKind::Apfs || v.kind == VolumeKind::HfsPlus))
                .map(|v| v.id)
                .collect();
            for vid in old_macs {
                idx.remove_volume(vid);
            }
            let found = scan_mounted_mac_volumes(&mounts, &mut idx, Some(&self.global_stop));
            for mv in found {
                new_bindings.push((mv.volume_id, mv.key));
                if let Ok(mut cps) = self.checkpoints.lock() {
                    cps.insert(
                        mv.volume_id,
                        VolumeCheckpoint {
                            usn_journal_id: 0,
                            next_usn: 0,
                            apfs_xid: mv.xid,
                        },
                    );
                }
            }
        }
        if let Ok(mut b) = self.mac_bindings.lock() {
            *b = new_bindings;
        }
    }

    fn sync_apfs_reader_drive_letters(&self) {
        let mounts = query_apfs_reader_mounts();
        if let (Ok(mut idx), Ok(bindings)) = (self.index.write(), self.mac_bindings.lock()) {
            let _ = sync_mac_mount_roots(&mut idx, &bindings, &mounts);
        }
    }

    fn sync_fat_drives(self: &Arc<Self>) {
        let drives = list_fat_drives();
        let active_letters: Vec<u8> = drives
            .iter()
            .map(|d| d.drive_letter.to_ascii_lowercase() as u8)
            .collect();

        if let Ok(mut idx) = self.index.write() {
            // Remove unplugged exFAT/FAT32 volumes.
            let gone: Vec<u16> = idx
                .volumes()
                .iter()
                .filter(|v| {
                    v.online
                        && (v.kind == VolumeKind::ExFat || v.kind == VolumeKind::Fat32)
                        && v.drive_letter.is_some_and(|l| !active_letters.contains(&l))
                })
                .map(|v| v.id)
                .collect();
            for vid in gone {
                idx.remove_volume(vid);
            }

            // Scan newly plugged exFAT/FAT32 drives.
            for d in drives {
                let dl = d.drive_letter.to_ascii_lowercase() as u8;
                let already = idx.volumes().iter().any(|v| {
                    v.online
                        && (v.kind == VolumeKind::ExFat || v.kind == VolumeKind::Fat32)
                        && v.drive_letter == Some(dl)
                        && v.serial == d.serial as u64
                });
                if !already {
                    let root = PathBuf::from(&d.root_path);
                    let _ = scan_directory_tree(
                        &root,
                        d.kind,
                        d.label,
                        d.serial as u64,
                        &mut idx,
                        Some(&self.global_stop),
                    );
                }
            }
        }
    }

    fn start_pnp_watcher(self: &Arc<Self>) {
        let eng = self.clone();
        let watcher = PnpWatcher::start(move |ev| {
            let eng_c = eng.clone();
            std::thread::spawn(move || match ev {
                PnpEvent::VolumesArrived(_letters) => {
                    // Brief settle delay so Windows / WinFsp finishes exposing the volume.
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    eng_c.sync_ntfs_drives();
                    eng_c.sync_fat_drives();
                    eng_c.sync_apfs_reader_drive_letters();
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
                                    && v.kind != VolumeKind::Apfs
                                    && v.kind != VolumeKind::HfsPlus
                                    && v.drive_letter
                                        .is_some_and(|l| lower_letters.contains(&l))
                            })
                            .map(|v| v.id)
                            .collect();
                        for vid in gone {
                            idx.remove_volume(vid);
                        }
                    }
                    eng_c.sync_apfs_reader_drive_letters();
                }
                PnpEvent::PhysicalDiskChanged => {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    eng_c.rescan_mac_drives();
                    eng_c.sync_fat_drives();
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

            // Lazy read-only size hydration for NTFS rows when MFT size wasn't hydrated yet.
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
            indexing: self.indexing.load(Ordering::Relaxed),
            is_service: self.is_service,
            ram_bytes: st.estimated_ram_bytes,
        }
    }

    pub fn save_snapshot(&self) {
        // Pull latest live USN cursors before saving.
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
