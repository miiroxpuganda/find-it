//! Strictly read-only NTFS MFT enumerator (`FSCTL_ENUM_USN_DATA`) and live
//! USN Change Journal watcher (`FSCTL_READ_USN_JOURNAL`).
//!
//! Safety guarantees:
//! - Volume handles are opened with `GENERIC_READ` only (never `GENERIC_WRITE`).
//! - Live watching uses `FILE_FLAG_OVERLAPPED` + kernel wait handles so idle CPU
//!   is 0.0%, idle disk is 0 bytes, and shutdown wakes immediately via an event.
//! - Binary `USN_RECORD_V2` parsing and tree/event application are pure Rust functions
//!   that are unit-tested on synthetic buffers without touching any real drive.

use findit_index::{EntryInput, FileIndex, NO_PARENT, VolumeKind};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

/// NTFS root directory File Reference Number (low 48 bits = 5).
pub const NTFS_ROOT_FRN_LOW48: u64 = 5;
pub const FRN_MASK_48: u64 = 0x0000_FFFF_FFFF_FFFF;

/// Windows file attribute flags (`FILE_ATTRIBUTE_*`).
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0000_0004;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;

/// Windows USN reason flags (`USN_REASON_*`).
pub const USN_REASON_DATA_OVERWRITE: u32 = 0x0000_0001;
pub const USN_REASON_DATA_EXTEND: u32 = 0x0000_0002;
pub const USN_REASON_DATA_TRUNCATION: u32 = 0x0000_0004;
pub const USN_REASON_FILE_CREATE: u32 = 0x0000_0100;
pub const USN_REASON_FILE_DELETE: u32 = 0x0000_0200;
pub const USN_REASON_RENAME_OLD_NAME: u32 = 0x0000_1000;
pub const USN_REASON_RENAME_NEW_NAME: u32 = 0x0000_2000;
pub const USN_REASON_BASIC_INFO_CHANGE: u32 = 0x0000_8000;
pub const USN_REASON_CLOSE: u32 = 0x8000_0000;

/// Convert a Windows FILETIME (100-ns intervals since 1601-01-01 UTC) to Unix epoch nanoseconds.
#[inline]
pub fn filetime_to_unix_ns(ft: u64) -> u64 {
    // 11,644,473,600 seconds between 1601-01-01 and 1970-01-01 (116,444,736,000,000,000 100-ns ticks).
    const EPOCH_DIFF_100NS: u64 = 11_644_473_600 * 10_000_000;
    ft.saturating_sub(EPOCH_DIFF_100NS).saturating_mul(100)
}

/// Mask a 64-bit NTFS File Reference Number down to its 48-bit MFT segment number
/// so parent/child matching stays consistent even across sequence number updates.
#[inline]
pub fn normalize_frn(frn: u64) -> u64 {
    frn & FRN_MASK_48
}

/// Metadata for a discovered mounted NTFS volume.
#[derive(Debug, Clone)]
pub struct NtfsVolumeDesc {
    /// Drive letter uppercase, e.g. `'C'`.
    pub drive_letter: char,
    /// Root path, e.g. `"C:\\"`.
    pub root_path: String,
    /// Volume label, e.g. `"Windows"`.
    pub label: String,
    /// Volume serial number.
    pub serial: u32,
}

/// State of an NTFS USN Change Journal (from `FSCTL_QUERY_USN_JOURNAL`).
#[derive(Debug, Clone, Copy, Default)]
pub struct UsnJournalState {
    pub journal_id: u64,
    pub first_usn: i64,
    pub next_usn: i64,
}

/// Parsed record from `FSCTL_ENUM_USN_DATA` or `FSCTL_READ_USN_JOURNAL` (`USN_RECORD_V2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsnRecord {
    pub frn: u64,
    pub parent_frn: u64,
    pub usn: i64,
    pub timestamp_ns: u64,
    pub reason: u32,
    pub attributes: u32,
    pub name: String,
}

impl UsnRecord {
    #[inline]
    pub fn is_dir(&self) -> bool {
        (self.attributes & FILE_ATTRIBUTE_DIRECTORY) != 0
    }

    #[inline]
    pub fn is_hidden(&self) -> bool {
        (self.attributes & FILE_ATTRIBUTE_HIDDEN) != 0
    }

    #[inline]
    pub fn is_system(&self) -> bool {
        (self.attributes & FILE_ATTRIBUTE_SYSTEM) != 0
    }
}

/// Summary returned after an NTFS MFT bulk scan.
#[derive(Debug, Clone, Copy)]
pub struct NtfsScanSummary {
    pub volume_id: u16,
    pub entries_indexed: usize,
    pub journal: UsnJournalState,
}

/// Parse a raw output buffer returned by `FSCTL_ENUM_USN_DATA` or `FSCTL_READ_USN_JOURNAL`.
///
/// The first 8 bytes hold the next cursor (`i64` / `USN`), followed by packed
/// 8-byte-aligned `USN_RECORD_V2` (or `V3`) records.
pub fn parse_usn_output_buffer(buf: &[u8]) -> Result<(i64, Vec<UsnRecord>), String> {
    if buf.len() < 8 {
        return Err("USN output buffer shorter than 8-byte cursor".to_string());
    }
    let next_cursor = i64::from_le_bytes(buf[0..8].try_into().unwrap());
    let mut records = Vec::new();
    let mut off = 8usize;

    while off + 8 <= buf.len() {
        let rec_len = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
        if rec_len == 0 {
            break;
        }
        if rec_len < 60 || off + rec_len > buf.len() {
            break;
        }
        let major_ver = u16::from_le_bytes(buf[off + 4..off + 6].try_into().unwrap());
        if major_ver == 2 {
            // USN_RECORD_V2 layout (Win32 winioctl.h):
            // 0..4   RecordLength
            // 4..6   MajorVersion (2)
            // 6..8   MinorVersion (0)
            // 8..16  FileReferenceNumber (u64)
            // 16..24 ParentFileReferenceNumber (u64)
            // 24..32 Usn (i64)
            // 32..40 TimeStamp (LARGE_INTEGER FILETIME)
            // 40..44 Reason (u32)
            // 44..48 SourceInfo (u32)
            // 48..52 SecurityId (u32)
            // 52..56 FileAttributes (u32)
            // 56..58 FileNameLength (u16, in bytes)
            // 58..60 FileNameOffset (u16, from start of record)
            let frn = u64::from_le_bytes(buf[off + 8..off + 16].try_into().unwrap());
            let parent_frn = u64::from_le_bytes(buf[off + 16..off + 24].try_into().unwrap());
            let usn = i64::from_le_bytes(buf[off + 24..off + 32].try_into().unwrap());
            let ft = u64::from_le_bytes(buf[off + 32..off + 40].try_into().unwrap());
            let reason = u32::from_le_bytes(buf[off + 40..off + 44].try_into().unwrap());
            let attributes = u32::from_le_bytes(buf[off + 52..off + 56].try_into().unwrap());
            let name_len = u16::from_le_bytes(buf[off + 56..off + 58].try_into().unwrap()) as usize;
            let name_off = u16::from_le_bytes(buf[off + 58..off + 60].try_into().unwrap()) as usize;

            if name_off + name_len <= rec_len && name_len % 2 == 0 {
                let utf16_bytes = &buf[off + name_off..off + name_off + name_len];
                let mut u16s = Vec::with_capacity(name_len / 2);
                for chunk in utf16_bytes.chunks_exact(2) {
                    u16s.push(u16::from_le_bytes([chunk[0], chunk[1]]));
                }
                let name = String::from_utf16_lossy(&u16s);
                if !name.is_empty() {
                    records.push(UsnRecord {
                        frn: normalize_frn(frn),
                        parent_frn: normalize_frn(parent_frn),
                        usn,
                        timestamp_ns: filetime_to_unix_ns(ft),
                        reason,
                        attributes,
                        name,
                    });
                }
            }
        }
        // Advance aligned to record length (NTFS always aligns V2 records to 8 bytes).
        off += rec_len;
    }

    Ok((next_cursor, records))
}

/// Insert a bulk list of NTFS MFT records into `index` under `volume_id` using a fast
/// two-pass FRN -> parent index link pass (handles out-of-order MFT enumeration cleanly).
pub fn ingest_ntfs_records(
    index: &mut FileIndex,
    volume_id: u16,
    records: &[UsnRecord],
) -> usize {
    index.reserve_for_volume(volume_id, records.len(), 24);
    let mut inserted: Vec<(u32, u64)> = Vec::with_capacity(records.len());

    // Pass 1: insert all entries with temporary NO_PARENT.
    for rec in records {
        // Skip NTFS internal metafiles starting with `$` directly under root (e.g. `$MFT`, `$LogFile`),
        // except `$Recycle.Bin` which users may search.
        if rec.parent_frn == NTFS_ROOT_FRN_LOW48
            && rec.name.starts_with('$')
            && !rec.name.eq_ignore_ascii_case("$Recycle.Bin")
        {
            continue;
        }
        let id = index.insert(EntryInput {
            volume_id,
            parent_idx: NO_PARENT,
            name: &rec.name,
            is_dir: rec.is_dir(),
            is_hidden: rec.is_hidden(),
            is_system: rec.is_system(),
            size: 0,
            mtime_ns: rec.timestamp_ns,
            native_id: rec.frn,
        });
        inserted.push((id, rec.parent_frn));
    }

    // Pass 2: link each entry to its parent entry via FRN lookup.
    for (entry_id, parent_frn) in &inserted {
        if *parent_frn == NTFS_ROOT_FRN_LOW48 {
            continue;
        }
        if let Some(parent_id) = index.lookup_native(volume_id, *parent_frn) {
            if parent_id != *entry_id {
                index.set_parent(*entry_id, parent_id);
            }
        }
    }

    inserted.len()
}

/// Apply live USN Change Journal events to an already-indexed NTFS volume.
/// Returns the number of index mutations applied.
pub fn apply_usn_events(
    index: &mut FileIndex,
    volume_id: u16,
    events: &[UsnRecord],
) -> usize {
    let mut applied = 0usize;
    for ev in events {
        let frn = ev.frn;
        let parent_idx = if ev.parent_frn == NTFS_ROOT_FRN_LOW48 {
            NO_PARENT
        } else {
            index.lookup_native(volume_id, ev.parent_frn).unwrap_or(NO_PARENT)
        };

        if (ev.reason & USN_REASON_FILE_DELETE) != 0 {
            if let Some(id) = index.lookup_native(volume_id, frn) {
                if index.delete(id) {
                    applied += 1;
                }
            }
            continue;
        }

        if (ev.reason & USN_REASON_RENAME_NEW_NAME) != 0 {
            if let Some(id) = index.lookup_native(volume_id, frn) {
                if index.rename_or_move(id, parent_idx, &ev.name) {
                    applied += 1;
                }
            } else {
                // Moved in from an untracked location or newly seen: insert it.
                index.insert(EntryInput {
                    volume_id,
                    parent_idx,
                    name: &ev.name,
                    is_dir: ev.is_dir(),
                    is_hidden: ev.is_hidden(),
                    is_system: ev.is_system(),
                    size: 0,
                    mtime_ns: ev.timestamp_ns,
                    native_id: frn,
                });
                applied += 1;
            }
            continue;
        }

        if (ev.reason & USN_REASON_FILE_CREATE) != 0 {
            if let Some(id) = index.lookup_native(volume_id, frn) {
                // Already exists — ensure name/parent match.
                if index.rename_or_move(id, parent_idx, &ev.name) {
                    applied += 1;
                }
            } else {
                index.insert(EntryInput {
                    volume_id,
                    parent_idx,
                    name: &ev.name,
                    is_dir: ev.is_dir(),
                    is_hidden: ev.is_hidden(),
                    is_system: ev.is_system(),
                    size: 0,
                    mtime_ns: ev.timestamp_ns,
                    native_id: frn,
                });
                applied += 1;
            }
            continue;
        }

        if (ev.reason
            & (USN_REASON_DATA_EXTEND
                | USN_REASON_DATA_TRUNCATION
                | USN_REASON_DATA_OVERWRITE
                | USN_REASON_BASIC_INFO_CHANGE
                | USN_REASON_CLOSE))
            != 0
        {
            if let Some(id) = index.lookup_native(volume_id, frn) {
                // Keep timestamp fresh; callers can also hydrate exact file size lazily.
                let cur_size = index.meta_entry(id).map(|m| m.size).unwrap_or(0);
                if ev.timestamp_ns > 0 {
                    index.update_meta(id, cur_size, ev.timestamp_ns);
                    applied += 1;
                }
            }
        }
    }
    applied
}

// ============================================================================
// Windows Read-Only Win32 NTFS MFT & USN Journal Implementation
// ============================================================================

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;

    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const INVALID_HANDLE_VALUE: isize = -1;

    const DRIVE_FIXED: u32 = 3;
    const DRIVE_REMOVABLE: u32 = 2;

    const FSCTL_ENUM_USN_DATA: u32 = 0x0009_00B3;
    const FSCTL_READ_USN_JOURNAL: u32 = 0x0009_00BB;
    const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;

    const ERROR_HANDLE_EOF: u32 = 38;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_IO_PENDING: u32 = 997;
    const WAIT_OBJECT_0: u32 = 0;
    const INFINITE: u32 = 0xFFFF_FFFF;

    #[repr(C)]
    struct MftEnumDataV0 {
        start_file_reference_number: u64,
        low_usn: i64,
        high_usn: i64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct UsnJournalDataV0 {
        usn_journal_id: u64,
        first_usn: i64,
        next_usn: i64,
        lowest_valid_usn: i64,
        max_usn: i64,
        maximum_size: u64,
        allocation_delta: u64,
    }

    #[repr(C)]
    struct ReadUsnJournalDataV0 {
        start_usn: i64,
        reason_mask: u32,
        return_only_on_close: u32,
        timeout: u64,
        bytes_to_wait_for: u64,
        usn_journal_id: u64,
    }

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut c_void,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Win32FileAttributeData {
        file_attributes: u32,
        creation_time_lo: u32,
        creation_time_hi: u32,
        last_access_time_lo: u32,
        last_access_time_hi: u32,
        last_write_time_lo: u32,
        last_write_time_hi: u32,
        file_size_hi: u32,
        file_size_lo: u32,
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
        fn CreateFileW(
            lpFileName: *const u16,
            dwDesiredAccess: u32,
            dwShareMode: u32,
            lpSecurityAttributes: *mut c_void,
            dwCreationDisposition: u32,
            dwFlagsAndAttributes: u32,
            hTemplateFile: *mut c_void,
        ) -> *mut c_void;
        fn DeviceIoControl(
            hDevice: *mut c_void,
            dwIoControlCode: u32,
            lpInBuffer: *const c_void,
            nInBufferSize: u32,
            lpOutBuffer: *mut c_void,
            nOutBufferSize: u32,
            lpBytesReturned: *mut u32,
            lpOverlapped: *mut c_void,
        ) -> i32;
        fn CreateEventW(
            lpEventAttributes: *mut c_void,
            bManualReset: i32,
            bInitialState: i32,
            lpName: *const u16,
        ) -> *mut c_void;
        fn SetEvent(hEvent: *mut c_void) -> i32;
        fn WaitForMultipleObjects(
            nCount: u32,
            lpHandles: *const *mut c_void,
            bWaitAll: i32,
            dwMilliseconds: u32,
        ) -> u32;
        fn GetOverlappedResult(
            hFile: *mut c_void,
            lpOverlapped: *mut Overlapped,
            lpNumberOfBytesTransferred: *mut u32,
            bWait: i32,
        ) -> i32;
        fn CancelIoEx(hFile: *mut c_void, lpOverlapped: *mut Overlapped) -> i32;
        fn CloseHandle(hObject: *mut c_void) -> i32;
        fn GetLastError() -> u32;
        fn GetFileAttributesExW(
            lpFileName: *const u16,
            fInfoLevelId: u32,
            lpFileInformation: *mut Win32FileAttributeData,
        ) -> i32;
    }

    struct OwnedHandle(*mut c_void);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 as isize != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn utf16_cstr(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// Discover all currently mounted local NTFS drives (`C:\`, `D:\`, etc.).
    pub fn list_ntfs_drives() -> Vec<NtfsVolumeDesc> {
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
                    if fs_name.eq_ignore_ascii_case("NTFS") {
                        let root_path = utf16_cstr(slice);
                        if let Some(ch) = root_path.chars().next() {
                            out.push(NtfsVolumeDesc {
                                drive_letter: ch.to_ascii_uppercase(),
                                root_path,
                                label: utf16_cstr(&label_buf),
                                serial,
                            });
                        }
                    }
                }
            }
            start += rel_end + 1;
        }
        out
    }

    fn open_volume_readonly(drive_letter: char, overlapped: bool) -> Result<OwnedHandle, String> {
        let path = format!(r"\\.\{}:", drive_letter.to_ascii_uppercase());
        let w = wide_z(&path);
        let flags = if overlapped { FILE_FLAG_OVERLAPPED } else { 0 };
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                GENERIC_READ, // STRICTLY READ-ONLY
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null_mut(),
                OPEN_EXISTING,
                flags,
                ptr::null_mut(),
            )
        };
        if h.is_null() || h as isize == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            if err == ERROR_ACCESS_DENIED {
                return Err(format!("access denied opening {path} (requires FindItService / Admin)"));
            }
            return Err(format!("CreateFileW({path}) failed with Win32 error {err}"));
        }
        Ok(OwnedHandle(h))
    }

    /// Query the current NTFS USN Change Journal state on `drive_letter`.
    pub fn query_usn_journal(drive_letter: char) -> Result<UsnJournalState, String> {
        let h = open_volume_readonly(drive_letter, false)?;
        let mut data = UsnJournalDataV0::default();
        let mut returned = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                h.0,
                FSCTL_QUERY_USN_JOURNAL,
                ptr::null(),
                0,
                (&mut data as *mut UsnJournalDataV0).cast(),
                size_of::<UsnJournalDataV0>() as u32,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "FSCTL_QUERY_USN_JOURNAL on {drive_letter}: failed (Win32 error {err})"
            ));
        }
        Ok(UsnJournalState {
            journal_id: data.usn_journal_id,
            first_usn: data.first_usn,
            next_usn: data.next_usn,
        })
    }

    /// Scan an entire NTFS volume directly from its MFT (`FSCTL_ENUM_USN_DATA`, strictly read-only)
    /// and insert all files and folders into `index`.
    pub fn scan_ntfs_volume(
        desc: &NtfsVolumeDesc,
        index: &mut FileIndex,
    ) -> Result<NtfsScanSummary, String> {
        let h = open_volume_readonly(desc.drive_letter, false)?;

        // Query USN journal before enumeration so live watcher replays from `next_usn` without gaps.
        let mut jdata = UsnJournalDataV0::default();
        let mut returned = 0u32;
        let has_journal = unsafe {
            DeviceIoControl(
                h.0,
                FSCTL_QUERY_USN_JOURNAL,
                ptr::null(),
                0,
                (&mut jdata as *mut UsnJournalDataV0).cast(),
                size_of::<UsnJournalDataV0>() as u32,
                &mut returned,
                ptr::null_mut(),
            )
        } != 0;

        let journal = if has_journal {
            UsnJournalState {
                journal_id: jdata.usn_journal_id,
                first_usn: jdata.first_usn,
                next_usn: jdata.next_usn,
            }
        } else {
            UsnJournalState::default()
        };

        let mut med = MftEnumDataV0 {
            start_file_reference_number: 0,
            low_usn: 0,
            high_usn: if has_journal { jdata.next_usn } else { i64::MAX },
        };

        let mut buf = vec![0u8; 256 * 1024];
        let mut all_records = Vec::with_capacity(65_536);

        loop {
            let mut bytes_ret = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    h.0,
                    FSCTL_ENUM_USN_DATA,
                    (&med as *const MftEnumDataV0).cast(),
                    size_of::<MftEnumDataV0>() as u32,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut bytes_ret,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_HANDLE_EOF {
                    break;
                }
                return Err(format!(
                    "FSCTL_ENUM_USN_DATA on {}: failed (Win32 error {err})",
                    desc.drive_letter
                ));
            }
            if (bytes_ret as usize) <= 8 {
                break;
            }
            let (next_frn, mut chunk) = parse_usn_output_buffer(&buf[..bytes_ret as usize])?;
            all_records.append(&mut chunk);
            med.start_file_reference_number = next_frn as u64;
        }

        let volume_id = index.add_volume(
            VolumeKind::Ntfs,
            &desc.root_path,
            desc.label.clone(),
            desc.serial as u64,
        );
        let entries_indexed = ingest_ntfs_records(index, volume_id, &all_records);
        Ok(NtfsScanSummary {
            volume_id,
            entries_indexed,
            journal,
        })
    }

    /// Replay USN journal deltas from `start_usn` up to current `next_usn` without waiting.
    /// Useful for fast startup from a saved index cache.
    pub fn replay_usn_deltas(
        drive_letter: char,
        volume_id: u16,
        journal_id: u64,
        mut start_usn: i64,
        index: &mut FileIndex,
    ) -> Result<(i64, usize), String> {
        let h = open_volume_readonly(drive_letter, false)?;
        let mut buf = vec![0u8; 128 * 1024];
        let mut total_applied = 0usize;

        let reason_mask = USN_REASON_FILE_CREATE
            | USN_REASON_FILE_DELETE
            | USN_REASON_RENAME_NEW_NAME
            | USN_REASON_DATA_EXTEND
            | USN_REASON_DATA_TRUNCATION
            | USN_REASON_DATA_OVERWRITE
            | USN_REASON_BASIC_INFO_CHANGE
            | USN_REASON_CLOSE;

        loop {
            let req = ReadUsnJournalDataV0 {
                start_usn,
                reason_mask,
                return_only_on_close: 0,
                timeout: 0,
                bytes_to_wait_for: 0, // Non-blocking catch-up
                usn_journal_id: journal_id,
            };
            let mut bytes_ret = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    h.0,
                    FSCTL_READ_USN_JOURNAL,
                    (&req as *const ReadUsnJournalDataV0).cast(),
                    size_of::<ReadUsnJournalDataV0>() as u32,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut bytes_ret,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(format!(
                    "FSCTL_READ_USN_JOURNAL replay on {drive_letter}: failed (Win32 error {err})"
                ));
            }
            if (bytes_ret as usize) <= 8 {
                break;
            }
            let (next_usn, events) = parse_usn_output_buffer(&buf[..bytes_ret as usize])?;
            if events.is_empty() && next_usn == start_usn {
                break;
            }
            total_applied += apply_usn_events(index, volume_id, &events);
            start_usn = next_usn;
            if (bytes_ret as usize) < 64 {
                break;
            }
        }
        Ok((start_usn, total_applied))
    }

    /// Event-driven live USN Change Journal watcher loop (0.0% idle CPU, 0% idle disk).
    /// Blocks in kernel `WaitForMultipleObjects` until NTFS logs a change or `stop` is signaled.
    pub fn watch_usn_journal_loop(
        drive_letter: char,
        volume_id: u16,
        journal_id: u64,
        mut next_usn: i64,
        index: Arc<RwLock<FileIndex>>,
        stop: Arc<AtomicBool>,
        journal_cursor_out: Option<Arc<std::sync::atomic::AtomicI64>>,
    ) -> Result<(), String> {
        let h = open_volume_readonly(drive_letter, true)?;
        let io_ev = OwnedHandle(unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) });
        let stop_ev = OwnedHandle(unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) });
        if io_ev.0.is_null() || stop_ev.0.is_null() {
            return Err("CreateEventW failed".to_string());
        }

        // Helper waiter thread that sets `stop_ev` if `stop` flips while we are blocked in kernel wait.
        let stop_flag = stop.clone();
        let stop_ev_raw = stop_ev.0 as usize;
        let stop_thread_done = Arc::new(AtomicBool::new(false));
        let stop_thread_done_c = stop_thread_done.clone();
        let watcher_stopper = std::thread::spawn(move || {
            while !stop_thread_done_c.load(Ordering::Relaxed) {
                if stop_flag.load(Ordering::Relaxed) {
                    unsafe {
                        SetEvent(stop_ev_raw as *mut c_void);
                    }
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        });

        let mut buf = vec![0u8; 64 * 1024];
        let reason_mask = USN_REASON_FILE_CREATE
            | USN_REASON_FILE_DELETE
            | USN_REASON_RENAME_NEW_NAME
            | USN_REASON_DATA_EXTEND
            | USN_REASON_DATA_TRUNCATION
            | USN_REASON_DATA_OVERWRITE
            | USN_REASON_BASIC_INFO_CHANGE
            | USN_REASON_CLOSE;

        let mut result = Ok(());
        while !stop.load(Ordering::Relaxed) {
            let req = ReadUsnJournalDataV0 {
                start_usn: next_usn,
                reason_mask,
                return_only_on_close: 0,
                timeout: 0,
                bytes_to_wait_for: 1, // Kernel blocks with 0% CPU until >=1 byte of USN changes
                usn_journal_id: journal_id,
            };
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: io_ev.0,
            };
            let mut bytes_ret = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    h.0,
                    FSCTL_READ_USN_JOURNAL,
                    (&req as *const ReadUsnJournalDataV0).cast(),
                    size_of::<ReadUsnJournalDataV0>() as u32,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut bytes_ret,
                    (&mut ov as *mut Overlapped).cast(),
                )
            };

            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_IO_PENDING {
                    result = Err(format!(
                        "FSCTL_READ_USN_JOURNAL watch on {drive_letter}: failed (Win32 error {err})"
                    ));
                    break;
                }
                let handles = [io_ev.0, stop_ev.0];
                let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                if wait == WAIT_OBJECT_0 + 1 || stop.load(Ordering::Relaxed) {
                    unsafe {
                        CancelIoEx(h.0, &mut ov);
                    }
                    break;
                }
                if wait != WAIT_OBJECT_0 {
                    break;
                }
                let got = unsafe { GetOverlappedResult(h.0, &mut ov, &mut bytes_ret, 1) };
                if got == 0 {
                    break;
                }
            }

            if (bytes_ret as usize) > 8 {
                if let Ok((new_usn, events)) = parse_usn_output_buffer(&buf[..bytes_ret as usize]) {
                    next_usn = new_usn;
                    if let Some(ref cur) = journal_cursor_out {
                        cur.store(next_usn, Ordering::Relaxed);
                    }
                    if !events.is_empty() {
                        // Hydrate file sizes for newly created/modified files outside the index write lock.
                        let mut hydrated_sizes: HashMap<u64, (u64, u64)> = HashMap::new();
                        if let Ok(mut idx) = index.write() {
                            apply_usn_events(&mut idx, volume_id, &events);
                            for ev in &events {
                                if !ev.is_dir() && (ev.reason & USN_REASON_FILE_DELETE) == 0 {
                                    if let Some(id) = idx.lookup_native(volume_id, ev.frn) {
                                        let p = idx.full_path(id);
                                        if let Some((sz, mt)) = stat_file_readonly(&p) {
                                            hydrated_sizes.insert(ev.frn, (sz, mt));
                                        }
                                    }
                                }
                            }
                            for (frn, (sz, mt)) in hydrated_sizes {
                                if let Some(id) = idx.lookup_native(volume_id, frn) {
                                    idx.update_meta(id, sz, mt);
                                }
                            }
                        }
                    }
                }
            }
        }

        stop_thread_done.store(true, Ordering::Relaxed);
        let _ = watcher_stopper.join();
        result
    }

    /// Read-only `GetFileAttributesExW` helper to lazily fill file size & mtime for visible rows.
    pub fn stat_file_readonly(path: &str) -> Option<(u64, u64)> {
        let w = wide_z(path);
        let mut data = Win32FileAttributeData::default();
        let ok = unsafe { GetFileAttributesExW(w.as_ptr(), 0, &mut data) };
        if ok == 0 {
            return None;
        }
        let size = ((data.file_size_hi as u64) << 32) | (data.file_size_lo as u64);
        let ft = ((data.last_write_time_hi as u64) << 32) | (data.last_write_time_lo as u64);
        Some((size, filetime_to_unix_ns(ft)))
    }
}

#[cfg(windows)]
pub use win::{
    list_ntfs_drives, query_usn_journal, replay_usn_deltas, scan_ntfs_volume, stat_file_readonly,
    watch_usn_journal_loop,
};
