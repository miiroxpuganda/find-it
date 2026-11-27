//! Read-only Mac APFS & HFS+/HFSX volume indexer via `APFS Reader` (`ApfsReaderService`).
//!
//! Automatically discovers Mac drives mounted by `APFS Reader` (WinFsp) over
//! `\\.\pipe\ApfsReaderService`, indexes them cleanly into [`FileIndex`] using
//! fast read-only `FindFirstFileExW(FindExInfoBasic | LARGE_FETCH)`, and binds
//! each volume directly to its live drive letter (e.g. `E:\`) so double-clicking
//! a search result opens the file immediately.
//!
//! Note: Direct raw-disk APFS/HFS+ B-tree scanning is kept private in the
//! companion `APFS Reader` engine (`apfsreader.com`) and is not bundled in this
//! public source-available repository.

use crate::apfs_reader::{ApfsReaderMount, MacVolumeKey, match_mount_root};
use crate::exfat::scan_directory_tree;
use findit_index::{FileIndex, VolumeKind};
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// Summary of one indexed Mac (APFS / HFS+) volume.
#[derive(Debug, Clone)]
pub struct IndexedMacVolume {
    pub volume_id: u16,
    pub kind: VolumeKind,
    pub key: MacVolumeKey,
    pub root_path: String,
    pub serial: u64,
    pub xid: u64,
    pub entries_indexed: usize,
}

/// Index all live Mac volumes currently mounted by `APFS Reader` (`ApfsReaderService`).
pub fn scan_mounted_mac_volumes(
    mounts: &[ApfsReaderMount],
    index: &mut FileIndex,
    cancel: Option<&AtomicBool>,
) -> Vec<IndexedMacVolume> {
    let mut indexed = Vec::new();
    for m in mounts {
        let root_str = m.root_path();
        let root = Path::new(&root_str);
        if !root.exists() {
            continue;
        }
        let kind = if m.detail.to_ascii_lowercase().contains("hfs") {
            VolumeKind::HfsPlus
        } else {
            VolumeKind::Apfs
        };
        let key = MacVolumeKey {
            disk: if m.disk >= 0 { Some(m.disk as u32) } else { None },
            partition: if m.partition > 0 { Some(m.partition as usize) } else { None },
            volume_index: m.volume.max(0) as usize,
            label: m.label.clone(),
        };
        if let Ok(summary) = scan_directory_tree(root, kind, m.label.clone(), 0, index, cancel) {
            let resolved_root = match_mount_root(&key, mounts).unwrap_or(root_str);
            index.set_volume_root(summary.volume_id, &resolved_root);
            indexed.push(IndexedMacVolume {
                volume_id: summary.volume_id,
                kind,
                key,
                root_path: resolved_root,
                serial: 0,
                xid: 0,
                entries_indexed: summary.entries_indexed,
            });
        }
    }
    indexed
}
