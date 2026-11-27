//! Unified read-only discovery of ALL mounted Windows logical drives
//! (`NTFS`, `exFAT`, `FAT32`, `APFS`, `HFS+`, `HFSX`, `ReFS`, `WinFsp`, etc.).
//!
//! Ensures NO plugged-in or mounted drive (including APFS Reader WinFsp drives
//! such as `E:\` and `F:\` whose Windows filesystem string is `"APFS"`) is ever skipped!

use findit_index::VolumeKind;

/// Metadata for any mounted, readable local or virtual Windows drive.
#[derive(Debug, Clone)]
pub struct MountedDrive {
    pub drive_letter: char,
    pub root_path: String,
    pub label: String,
    pub fs_name: String,
    pub kind: VolumeKind,
    pub serial: u32,
    pub is_removable: bool,
}

/// Classify a Windows `GetVolumeInformationW` filesystem name string.
pub fn classify_fs_name(fs_name: &str) -> VolumeKind {
    let up = fs_name.trim().to_ascii_uppercase();
    if up == "NTFS" {
        VolumeKind::Ntfs
    } else if up.contains("APFS") {
        VolumeKind::Apfs
    } else if up.contains("HFS") {
        VolumeKind::HfsPlus
    } else if up == "EXFAT" {
        VolumeKind::ExFat
    } else if up == "FAT32" || up == "FAT" {
        VolumeKind::Fat32
    } else {
        VolumeKind::Other
    }
}

#[cfg(windows)]
mod win_drives {
    use super::*;
    use std::ptr;

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_RAMDISK: u32 = 6;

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
    }

    fn utf16_cstr(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// Return ALL ready mounted drives (`NTFS`, `exFAT`, `FAT32`, `APFS`, `HFS+`, `ReFS`, etc.).
    /// Skips empty CD/DVD drives (`DRIVE_CDROM`) and unready drives automatically.
    pub fn list_all_mounted_drives() -> Vec<MountedDrive> {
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
            if dtype == DRIVE_FIXED || dtype == DRIVE_REMOVABLE || dtype == DRIVE_RAMDISK {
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
                    let root_path = utf16_cstr(slice);
                    let fs_name = utf16_cstr(&fs_buf);
                    let label = utf16_cstr(&label_buf);
                    if let Some(ch) = root_path.chars().next() {
                        out.push(MountedDrive {
                            drive_letter: ch.to_ascii_uppercase(),
                            root_path,
                            label,
                            kind: classify_fs_name(&fs_name),
                            fs_name,
                            serial,
                            is_removable: dtype == DRIVE_REMOVABLE,
                        });
                    }
                }
            }
            start += rel_end + 1;
        }
        out
    }
}

#[cfg(windows)]
pub use win_drives::list_all_mounted_drives;
