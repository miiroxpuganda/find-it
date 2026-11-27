//! Fast read-only exFAT / FAT32 / USB directory tree scanner.
//!
//! On Windows, uses `FindFirstFileExW` with `FindExInfoBasic` (skips legacy 8.3
//! short names) and `FIND_FIRST_EX_LARGE_FETCH` for minimal kernel roundtrips.
//! Strictly read-only, skips reparse-point loops, and honors cancellation cleanly.

use findit_index::{EntryInput, FileIndex, NO_PARENT, VolumeKind};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Metadata for a discovered mounted exFAT / FAT32 / FAT volume.
#[derive(Debug, Clone)]
pub struct FatVolumeDesc {
    pub drive_letter: char,
    pub root_path: String,
    pub label: String,
    pub serial: u32,
    pub kind: VolumeKind,
}

/// One entry produced by a lock-free background directory scan.
#[derive(Debug, Clone)]
pub struct ScannedEntry {
    pub parent_local: u32,
    pub name: String,
    pub is_dir: bool,
    pub is_hidden: bool,
    pub is_system: bool,
    pub size: u64,
    pub mtime_ns: u64,
}

/// Output of a lock-free background directory scan ready to commit into [`FileIndex`].
#[derive(Debug, Clone)]
pub struct DetachedScan {
    pub root_path: String,
    pub kind: VolumeKind,
    pub label: String,
    pub serial: u64,
    pub entries: Vec<ScannedEntry>,
    pub cancelled: bool,
}

/// Commit a [`DetachedScan`] into `index` in a single fast in-memory pass (zero disk I/O under lock).
pub fn commit_detached_scan(index: &mut FileIndex, scan: &DetachedScan) -> FatScanSummary {
    let vol_id = index.add_volume(scan.kind, &scan.root_path, scan.label.clone(), scan.serial);
    index.reserve_for_volume(vol_id, scan.entries.len(), 24);
    let mut id_map = Vec::with_capacity(scan.entries.len());
    for e in &scan.entries {
        let parent_idx = if e.parent_local == NO_PARENT {
            NO_PARENT
        } else {
            id_map
                .get(e.parent_local as usize)
                .copied()
                .unwrap_or(NO_PARENT)
        };
        let id = index.insert(EntryInput {
            volume_id: vol_id,
            parent_idx,
            name: &e.name,
            is_dir: e.is_dir,
            is_hidden: e.is_hidden,
            is_system: e.is_system,
            size: e.size,
            mtime_ns: e.mtime_ns,
            native_id: 0,
        });
        id_map.push(id);
    }
    FatScanSummary {
        volume_id: vol_id,
        entries_indexed: scan.entries.len(),
        cancelled: scan.cancelled,
    }
}

/// Summary returned after scanning an exFAT / FAT32 volume or directory.
#[derive(Debug, Clone, Copy)]
pub struct FatScanSummary {
    pub volume_id: u16,
    pub entries_indexed: usize,
    pub cancelled: bool,
}

#[cfg(windows)]
mod win_scan {
    use super::*;
    use crate::ntfs::filetime_to_unix_ns;
    use std::ffi::c_void;
    use std::ptr;

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const INVALID_HANDLE_VALUE: isize = -1;

    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0000_0004;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

    const FIND_EX_INFO_BASIC: u32 = 1;
    const FIND_EX_SEARCH_NAME_MATCH: u32 = 0;
    const FIND_FIRST_EX_LARGE_FETCH: u32 = 2;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct Win32FindDataW {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        file_size_high: u32,
        file_size_low: u32,
        reserved0: u32,
        reserved1: u32,
        file_name: [u16; 260],
        alternate_file_name: [u16; 14],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDriveStringsW(nBufferLength: u32, lpBuffer: *mut u16) -> u32;
        fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
        fn GetVolumeInformationW(
            lpRootPathName: *const u16,
            lpVolumeNameBuffer: *mut u16,
            nVolumeNameSize: u32,
            lpVolumeSerialNumber: *mut u32,
            lpMaximumComponentLength: *mut u32,
            lpFileSystemFlags: *mut u32,
            lpFileSystemNameBuffer: *mut u16,
            nFileSystemNameSize: u32,
        ) -> i32;
        fn FindFirstFileExW(
            lpFileName: *const u16,
            fInfoLevelId: u32,
            lpFindFileData: *mut Win32FindDataW,
            fSearchOp: u32,
            lpSearchFilter: *mut c_void,
            dwAdditionalFlags: u32,
        ) -> *mut c_void;
        fn FindNextFileW(hFindFile: *mut c_void, lpFindFileData: *mut Win32FindDataW) -> i32;
        fn FindClose(hFindFile: *mut c_void) -> i32;
    }

    fn utf16_cstr(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// List all currently mounted exFAT / FAT32 / FAT volumes (USB drives, SD cards, etc.).
    pub fn list_fat_drives() -> Vec<FatVolumeDesc> {
        let mut buf = vec![0u16; 512];
        let len = unsafe { GetLogicalDriveStringsW(buf.len() as u32, buf.as_mut_ptr()) } as usize;
        if len == 0 || len > buf.len() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut start = 0usize;
        while start < len {
            let Some(rel_end) = buf[start..len].iter().position(|&c| c == 0) else {
                break;
            };
            if rel_end == 0 {
                break;
            }
            let slice = &buf[start..start + rel_end + 1];
            let dtype = unsafe { GetDriveTypeW(slice.as_ptr()) };
            if dtype == DRIVE_FIXED || dtype == DRIVE_REMOVABLE {
                let mut label_buf = [0u16; 261];
                let mut fs_buf = [0u16; 64];
                let mut serial: u32 = 0;
                let ok = unsafe {
                    GetVolumeInformationW(
                        slice.as_ptr(),
                        label_buf.as_mut_ptr(),
                        label_buf.len() as u32,
                        &mut serial,
                        ptr::null_mut(),
                        ptr::null_mut(),
                        fs_buf.as_mut_ptr(),
                        fs_buf.len() as u32,
                    )
                };
                if ok != 0 {
                    let fs_name = utf16_cstr(&fs_buf);
                    let kind = if fs_name.eq_ignore_ascii_case("exFAT") {
                        Some(VolumeKind::ExFat)
                    } else if fs_name.eq_ignore_ascii_case("FAT32")
                        || fs_name.eq_ignore_ascii_case("FAT")
                    {
                        Some(VolumeKind::Fat32)
                    } else {
                        None
                    };
                    if let Some(kind) = kind {
                        let root_path = utf16_cstr(slice);
                        if let Some(ch) = root_path.chars().next() {
                            out.push(FatVolumeDesc {
                                drive_letter: ch.to_ascii_uppercase(),
                                root_path,
                                label: utf16_cstr(&label_buf),
                                serial,
                                kind,
                            });
                        }
                    }
                }
            }
            start += rel_end + 1;
        }
        out
    }

    /// Scan a directory tree completely lock-free (outside any `FileIndex` write lock)
    /// so multiple drives (`D:`, `E:`, `F:`, USB) scan in parallel without blocking searches.
    pub fn scan_directory_tree_detached(
        root_dir: &Path,
        kind: VolumeKind,
        label: impl Into<String>,
        serial: u64,
        excluded_folders: &[String],
        cancel: Option<&AtomicBool>,
    ) -> DetachedScan {
        let canon = std::fs::canonicalize(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());
        let raw_root = canon.to_string_lossy().to_string();
        let display_root = raw_root
            .strip_prefix(r"\\?\")
            .unwrap_or(&raw_root)
            .to_string();

        let mut entries = Vec::with_capacity(4096);
        let mut queue: VecDeque<(String, u32)> = VecDeque::new();
        let trimmed_root = display_root.trim_end_matches('\\').to_string();
        queue.push_back((trimmed_root, NO_PARENT));

        let mut cancelled = false;
        let mut pattern_w: Vec<u16> = Vec::with_capacity(280);

        while let Some((dir_path, parent_local)) = queue.pop_front() {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                cancelled = true;
                break;
            }
            pattern_w.clear();
            let search_pattern = if dir_path.len() >= 240 && !dir_path.starts_with(r"\\?\") {
                format!(r"\\?\{dir_path}\*")
            } else {
                format!(r"{dir_path}\*")
            };
            pattern_w.extend(search_pattern.encode_utf16());
            pattern_w.push(0);

            let mut data: Win32FindDataW = unsafe { std::mem::zeroed() };
            let mut h = unsafe {
                FindFirstFileExW(
                    pattern_w.as_ptr(),
                    FIND_EX_INFO_BASIC,
                    &mut data,
                    FIND_EX_SEARCH_NAME_MATCH,
                    ptr::null_mut(),
                    FIND_FIRST_EX_LARGE_FETCH,
                )
            };
            if h.is_null() || h as isize == INVALID_HANDLE_VALUE {
                // Retry with standard flags for virtual filesystems (e.g. WinFsp / network mounts).
                h = unsafe {
                    FindFirstFileExW(
                        pattern_w.as_ptr(),
                        0,
                        &mut data,
                        FIND_EX_SEARCH_NAME_MATCH,
                        ptr::null_mut(),
                        0,
                    )
                };
            }
            if h.is_null() || h as isize == INVALID_HANDLE_VALUE {
                continue;
            }

            loop {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    cancelled = true;
                    break;
                }
                let name = utf16_cstr(&data.file_name);
                if name != "." && name != ".." && !name.is_empty() {
                    let attrs = data.file_attributes;
                    let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                    let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                    let is_hidden = (attrs & FILE_ATTRIBUTE_HIDDEN) != 0;
                    let is_system = (attrs & FILE_ATTRIBUTE_SYSTEM) != 0;
                    let skip = is_dir
                        && excluded_folders
                            .iter()
                            .any(|ex| !ex.is_empty() && name.eq_ignore_ascii_case(ex.trim()));
                    if !skip {
                        let size = if is_dir {
                            0
                        } else {
                            ((data.file_size_high as u64) << 32) | (data.file_size_low as u64)
                        };
                        let ft = ((data.last_write_time.high as u64) << 32)
                            | (data.last_write_time.low as u64);
                        let mtime_ns = filetime_to_unix_ns(ft);
                        let local_idx = entries.len() as u32;
                        entries.push(ScannedEntry {
                            parent_local,
                            name: name.clone(),
                            is_dir,
                            is_hidden,
                            is_system,
                            size,
                            mtime_ns,
                        });
                        if is_dir && !is_reparse {
                            queue.push_back((format!(r"{dir_path}\{name}"), local_idx));
                        }
                    }
                }
                if unsafe { FindNextFileW(h, &mut data) } == 0 {
                    break;
                }
            }
            unsafe {
                FindClose(h);
            }
        }

        DetachedScan {
            root_path: display_root,
            kind,
            label: label.into(),
            serial,
            entries,
            cancelled,
        }
    }

    /// Scan any Windows directory or mounted volume root (exFAT, FAT32, APFS, HFS+, NTFS fallback)
    /// into `index` using fast `FindFirstFileExW` (`FindExInfoBasic | FIND_FIRST_EX_LARGE_FETCH`).
    pub fn scan_directory_tree(
        root_dir: &Path,
        kind: VolumeKind,
        label: impl Into<String>,
        serial: u64,
        index: &mut FileIndex,
        cancel: Option<&AtomicBool>,
    ) -> Result<FatScanSummary, String> {
        scan_directory_tree_with_exclusions(root_dir, kind, label, serial, &[], index, cancel)
    }

    /// Same as [`scan_directory_tree`], skipping any folder whose name matches `excluded_folders`.
    pub fn scan_directory_tree_with_exclusions(
        root_dir: &Path,
        kind: VolumeKind,
        label: impl Into<String>,
        serial: u64,
        excluded_folders: &[String],
        index: &mut FileIndex,
        cancel: Option<&AtomicBool>,
    ) -> Result<FatScanSummary, String> {
        let canon = std::fs::canonicalize(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());
        let raw_root = canon.to_string_lossy().to_string();
        let display_root = raw_root
            .strip_prefix(r"\\?\")
            .unwrap_or(&raw_root)
            .to_string();
        let vol_id = index.add_volume(kind, &display_root, label, serial);

        let mut queue: VecDeque<(String, u32)> = VecDeque::new();
        let trimmed_root = display_root.trim_end_matches('\\').to_string();
        queue.push_back((trimmed_root, NO_PARENT));

        let mut count = 0usize;
        let mut cancelled = false;
        let mut pattern_w: Vec<u16> = Vec::with_capacity(280);

        while let Some((dir_path, parent_idx)) = queue.pop_front() {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                cancelled = true;
                break;
            }

            // Use extended-length `\\?\` prefix for long paths (>260 chars) safely.
            pattern_w.clear();
            let search_pattern = if dir_path.len() >= 240 && !dir_path.starts_with(r"\\?\") {
                format!(r"\\?\{dir_path}\*")
            } else {
                format!(r"{dir_path}\*")
            };
            pattern_w.extend(search_pattern.encode_utf16());
            pattern_w.push(0);

            let mut data: Win32FindDataW = unsafe { std::mem::zeroed() };
            let mut h = unsafe {
                FindFirstFileExW(
                    pattern_w.as_ptr(),
                    FIND_EX_INFO_BASIC,
                    &mut data,
                    FIND_EX_SEARCH_NAME_MATCH,
                    ptr::null_mut(),
                    FIND_FIRST_EX_LARGE_FETCH,
                )
            };
            if h.is_null() || h as isize == INVALID_HANDLE_VALUE {
                // Retry with standard flags for virtual filesystems (e.g. WinFsp / network mounts).
                h = unsafe {
                    FindFirstFileExW(
                        pattern_w.as_ptr(),
                        0,
                        &mut data,
                        FIND_EX_SEARCH_NAME_MATCH,
                        ptr::null_mut(),
                        0,
                    )
                };
            }
            if h.is_null() || h as isize == INVALID_HANDLE_VALUE {
                continue;
            }

            loop {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    cancelled = true;
                    break;
                }
                let name = utf16_cstr(&data.file_name);
                if name != "." && name != ".." && !name.is_empty() {
                    let attrs = data.file_attributes;
                    let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                    let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                    let is_hidden = (attrs & FILE_ATTRIBUTE_HIDDEN) != 0;
                    let is_system = (attrs & FILE_ATTRIBUTE_SYSTEM) != 0;
                    if is_dir
                        && excluded_folders
                            .iter()
                            .any(|ex| !ex.is_empty() && name.eq_ignore_ascii_case(ex.trim()))
                    {
                        let next_ok = unsafe { FindNextFileW(h, &mut data) };
                        if next_ok == 0 {
                            break;
                        }
                        continue;
                    }
                    let size = if is_dir {
                        0
                    } else {
                        ((data.file_size_high as u64) << 32) | (data.file_size_low as u64)
                    };
                    let ft = ((data.last_write_time.high as u64) << 32)
                        | (data.last_write_time.low as u64);
                    let mtime_ns = filetime_to_unix_ns(ft);

                    let entry_id = index.insert(EntryInput {
                        volume_id: vol_id,
                        parent_idx,
                        name: &name,
                        is_dir,
                        is_hidden,
                        is_system,
                        size,
                        mtime_ns,
                        native_id: 0,
                    });
                    count += 1;

                    // Do not descend into directory symlinks/junctions to prevent infinite cycles.
                    if is_dir && !is_reparse {
                        queue.push_back((format!(r"{dir_path}\{name}"), entry_id));
                    }
                }

                let next_ok = unsafe { FindNextFileW(h, &mut data) };
                if next_ok == 0 {
                    break;
                }
            }

            unsafe {
                FindClose(h);
            }
        }

        Ok(FatScanSummary {
            volume_id: vol_id,
            entries_indexed: count,
            cancelled,
        })
    }
}

#[cfg(windows)]
pub use win_scan::{
    list_fat_drives, scan_directory_tree, scan_directory_tree_detached,
    scan_directory_tree_with_exclusions,
};
