//! Integration with `APFS Reader` (`ApfsReaderService`, WinFsp) for automatic
//! mounted drive-letter matching.
//!
//! Queries `\\.\pipe\ApfsReaderService` with `STATUS\n` to discover which drive
//! letter (e.g. `E:\`) corresponds to each physical Mac disk / partition / volume,
//! so double-clicking a search result opens the file immediately in Windows.

use findit_index::FileIndex;

pub const APFS_READER_PIPE: &str = r"\\.\pipe\ApfsReaderService";

/// One live WinFsp mount reported by `ApfsReaderService`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApfsReaderMount {
    /// Mounted drive letter such as `"E:"` or `"F:"`.
    pub drive: String,
    /// Volume label such as `"Macintosh HD"`.
    pub label: String,
    /// `"disk"` or `"image"`.
    pub kind: String,
    /// Disk model or image path.
    pub detail: String,
    /// Windows physical disk number (`-1` for image mounts).
    pub disk: i64,
    /// 1-based GPT partition index (`0` if raw/unknown).
    pub partition: i64,
    /// 0-based APFS volume index within container.
    pub volume: i64,
}

impl ApfsReaderMount {
    /// Normalized Windows root path such as `"E:\\"`.
    pub fn root_path(&self) -> String {
        let mut s = self.drive.trim().trim_end_matches('\\').to_string();
        if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() {
            s.push(':');
        }
        if !s.ends_with('\\') {
            s.push('\\');
        }
        s
    }
}

/// Identifies a Mac volume so we can match it cleanly to an [`ApfsReaderMount`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MacVolumeKey {
    /// Physical disk index (if from `\\.\PhysicalDriveN`).
    pub disk: Option<u32>,
    /// 1-based GPT partition index (if GPT).
    pub partition: Option<usize>,
    /// 0-based volume index inside an APFS container (`0` for HFS+).
    pub volume_index: usize,
    /// Volume label (fallback match if disk/partition unavailable).
    pub label: String,
}

/// Find the best matching drive letter root (`"E:\\"`) for a Mac volume.
pub fn match_mount_root(key: &MacVolumeKey, mounts: &[ApfsReaderMount]) -> Option<String> {
    // 1. Exact match by (disk, partition, volume_index).
    if let (Some(disk), Some(part)) = (key.disk, key.partition) {
        if let Some(m) = mounts.iter().find(|m| {
            m.kind == "disk"
                && m.disk == disk as i64
                && m.partition == part as i64
                && m.volume == key.volume_index as i64
                && !m.drive.is_empty()
        }) {
            return Some(m.root_path());
        }
    }

    // 2. Fallback match by volume label (case-insensitive) when unique.
    if !key.label.is_empty() {
        let mut hits = mounts
            .iter()
            .filter(|m| m.label.eq_ignore_ascii_case(&key.label) && !m.drive.is_empty());
        if let Some(first) = hits.next() {
            if hits.next().is_none() {
                return Some(first.root_path());
            }
        }
    }

    None
}

/// Apply live `ApfsReaderMount` drive letters to already-indexed Mac volumes in `index` (O(1) each).
/// Returns the number of volumes whose root path changed.
pub fn sync_mac_mount_roots(
    index: &mut FileIndex,
    bindings: &[(u16, MacVolumeKey)],
    mounts: &[ApfsReaderMount],
) -> usize {
    let mut updated = 0usize;
    for (vol_id, key) in bindings {
        let desired = match_mount_root(key, mounts).unwrap_or_else(|| {
            if key.label.is_empty() {
                format!("[Mac Volume {}]\\", vol_id)
            } else {
                format!("[{}]\\", key.label)
            }
        });
        let changed = index
            .volume(*vol_id)
            .is_some_and(|v| !v.root_path.eq_ignore_ascii_case(&desired));
        if changed && index.set_volume_root(*vol_id, &desired) {
            updated += 1;
        }
    }
    updated
}

/// Parse the `mounts` array from `ApfsReaderService`'s `STATUS` JSON response.
/// Pure Rust, zero external crates.
pub fn parse_apfs_reader_status_json(json: &str) -> Vec<ApfsReaderMount> {
    let Some(mounts_key) = json.find("\"mounts\"") else {
        return Vec::new();
    };
    let rest = &json[mounts_key..];
    let Some(arr_start) = rest.find('[') else {
        return Vec::new();
    };
    let array_slice = &rest[arr_start + 1..];
    let mut out = Vec::new();

    // Walk top-level `{ ... }` objects inside `"mounts":[ ... ]`.
    let bytes = array_slice.as_bytes();
    let mut i = 0usize;
    let mut in_str = false;
    let mut escape = false;
    let mut depth = 0i32;
    let mut obj_start: Option<usize> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                if depth == 0 {
                    obj_start = Some(i);
                }
                depth += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    if let Some(s) = obj_start.take() {
                        if let Some(m) = parse_mount_object(&array_slice[s..=i]) {
                            out.push(m);
                        }
                    }
                }
            }
            b']' if depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    out
}

fn parse_mount_object(obj: &str) -> Option<ApfsReaderMount> {
    let drive = extract_json_string(obj, "drive")?;
    let label = extract_json_string(obj, "label").unwrap_or_default();
    let kind = extract_json_string(obj, "kind").unwrap_or_default();
    let detail = extract_json_string(obj, "detail").unwrap_or_default();
    let disk = extract_json_i64(obj, "disk").unwrap_or(-1);
    let partition = extract_json_i64(obj, "partition").unwrap_or(0);
    let volume = extract_json_i64(obj, "volume").unwrap_or(0);
    Some(ApfsReaderMount {
        drive,
        label,
        kind,
        detail,
        disk,
        partition,
        volume,
    })
}

fn find_json_value<'a>(obj: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\"");
    let mut search_from = 0usize;
    while let Some(rel) = obj[search_from..].find(&pat) {
        let after_key = search_from + rel + pat.len();
        let trimmed = obj[after_key..].trim_start();
        if let Some(after_colon) = trimmed.strip_prefix(':') {
            return Some(after_colon.trim_start());
        }
        search_from = after_key;
    }
    None
}

fn extract_json_string(obj: &str, key: &str) -> Option<String> {
    let after = find_json_value(obj, key)?;
    if !after.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = after[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        if let Some(h) = chars.next() {
                            hex.push(h);
                        }
                    }
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn extract_json_i64(obj: &str, key: &str) -> Option<i64> {
    let after = find_json_value(obj, key)?;
    let end = after
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(after.len());
    after[..end].parse::<i64>().ok()
}

/// Query the live `ApfsReaderService` Named Pipe (`\\.\pipe\ApfsReaderService`) for mounted drives.
/// Returns an empty `Vec` immediately if `APFS Reader` is not installed or not running.
#[cfg(windows)]
pub fn query_apfs_reader_mounts() -> Vec<ApfsReaderMount> {
    match crate::ipc_proto::send_pipe_request(APFS_READER_PIPE, "STATUS\n") {
        Some(resp) => parse_apfs_reader_status_json(&resp),
        None => Vec::new(),
    }
}

#[cfg(not(windows))]
pub fn query_apfs_reader_mounts() -> Vec<ApfsReaderMount> {
    Vec::new()
}
