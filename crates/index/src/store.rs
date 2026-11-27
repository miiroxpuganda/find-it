//! Compact in-memory storage for millions of files and folders.

use std::collections::HashMap;
use std::mem::size_of;

/// Sentinel parent index for top-level entries directly under a volume root.
pub const NO_PARENT: u32 = u32::MAX;

/// Maximum directory depth when walking `parent_idx` chains (guards against cycles).
const MAX_PATH_DEPTH: usize = 256;

/// Entry flag bits stored in `HotEntry::flags`.
pub struct EntryFlags;
impl EntryFlags {
    pub const ALIVE: u8 = 1 << 0;
    pub const IS_DIR: u8 = 1 << 1;
    pub const LOWER_OVERFLOW: u8 = 1 << 2;
    pub const IS_HIDDEN: u8 = 1 << 3;
    pub const IS_SYSTEM: u8 = 1 << 4;
}

/// Filesystem type of an indexed volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum VolumeKind {
    Ntfs = 1,
    Apfs = 2,
    HfsPlus = 3,
    ExFat = 4,
    Fat32 = 5,
    Other = 255,
}

impl VolumeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            VolumeKind::Ntfs => "NTFS",
            VolumeKind::Apfs => "APFS",
            VolumeKind::HfsPlus => "HFS+",
            VolumeKind::ExFat => "exFAT",
            VolumeKind::Fat32 => "FAT32",
            VolumeKind::Other => "Other",
        }
    }
}

/// Metadata for a single indexed volume (e.g. `C:\`, `D:\`, `E:\` from APFS Reader).
#[derive(Debug, Clone)]
pub struct VolumeInfo {
    pub id: u16,
    pub kind: VolumeKind,
    /// Root prefix including trailing backslash, e.g. `"C:\\"` or `"[Macintosh HD]\\"`.
    pub root_path: String,
    /// Pre-lowercased root prefix for fast path matching.
    pub root_path_lower: String,
    /// Optional ASCII drive letter (lowercased, e.g. `Some(b'c')` for `C:\`).
    pub drive_letter: Option<u8>,
    pub label: String,
    pub serial: u64,
    pub online: bool,
}

impl VolumeInfo {
    pub fn normalize_root(raw: &str) -> String {
        let mut s = raw.replace('/', "\\");
        if s.len() == 2 && s.as_bytes()[1] == b':' {
            s.push('\\');
        } else if !s.is_empty() && !s.ends_with('\\') {
            s.push('\\');
        }
        s
    }

    fn extract_drive_letter(root: &str) -> Option<u8> {
        let b = root.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            Some(b[0].to_ascii_lowercase())
        } else {
            None
        }
    }
}

/// Hot per-entry record scanned during search (16 bytes: 4 entries per 64-byte cache line).
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct HotEntry {
    pub name_off: u32,
    pub parent_idx: u32,
    pub name_len: u16,
    pub volume_id: u16,
    pub ext_id: u16,
    pub flags: u8,
    pub _pad: u8,
}

const _: () = assert!(size_of::<HotEntry>() == 16);

/// Cold per-entry metadata touched only for Size/Date sorting, display, or live updates (24 bytes).
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct EntryMeta {
    pub size: u64,
    /// Modification time in nanoseconds since Unix epoch (1970-01-01 UTC).
    pub mtime_ns: u64,
    /// Native filesystem identifier (NTFS FRN, APFS OID, HFS+ CNID, or 0 if unused).
    pub native_id: u64,
}

const _: () = assert!(size_of::<EntryMeta>() == 24);

/// Input record for inserting a file or directory into [`FileIndex`].
#[derive(Debug, Clone, Copy)]
pub struct EntryInput<'a> {
    pub volume_id: u16,
    pub parent_idx: u32,
    pub name: &'a str,
    pub is_dir: bool,
    pub is_hidden: bool,
    pub is_system: bool,
    pub size: u64,
    pub mtime_ns: u64,
    pub native_id: u64,
}

/// Read-only snapshot view of one entry (for UI display or inspection).
#[derive(Debug, Clone)]
pub struct EntryView {
    pub id: u32,
    pub volume_id: u16,
    pub parent_idx: u32,
    pub name: String,
    pub full_path: String,
    pub parent_path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ns: u64,
    pub native_id: u64,
}

/// Memory and count statistics for [`FileIndex`].
#[derive(Debug, Clone, Copy, Default)]
pub struct IndexStats {
    pub alive_entries: usize,
    pub total_slots: usize,
    pub free_slots: usize,
    pub volumes: usize,
    pub online_volumes: usize,
    pub unique_extensions: usize,
    pub name_arena_bytes: usize,
    pub dead_arena_bytes: usize,
    pub estimated_ram_bytes: usize,
}

/// Compute a 32-bit character presence bitmask from lowercased UTF-8 bytes.
///
/// Mapping:
/// - `'a'..='z'` -> bits `0..=25`
/// - `'0'..='9'` -> bits `26..=30` (2 digits per bit)
/// - `'.'`       -> bit `31`
///
/// Guaranteed zero false negatives: if pattern `P` is a substring of text `T`,
/// then `(char_mask_bytes(T) & char_mask_bytes(P)) == char_mask_bytes(P)`.
#[inline]
pub fn char_mask_bytes(lower_bytes: &[u8]) -> u32 {
    let mut mask = 0u32;
    for &b in lower_bytes {
        mask |= char_mask_bit(b);
    }
    mask
}

#[inline]
pub fn char_mask_bit(b: u8) -> u32 {
    if b.is_ascii_lowercase() {
        1u32 << (b - b'a')
    } else if b.is_ascii_digit() {
        1u32 << (26 + ((b - b'0') >> 1))
    } else if b == b'.' {
        1u32 << 31
    } else {
        0
    }
}

/// Interns lowercase file extensions (without leading dot) to `u16` IDs.
/// ID `0` represents "no extension" (or a directory).
#[derive(Debug, Default)]
pub(crate) struct ExtInterner {
    map: HashMap<Box<str>, u16>,
    names: Vec<Box<str>>,
}

impl ExtInterner {
    pub fn new() -> Self {
        let mut s = Self::default();
        s.names.push(Box::from(""));
        s
    }

    pub fn intern_from_lower_name(&mut self, lower_name: &str, is_dir: bool) -> u16 {
        if is_dir {
            return 0;
        }
        let Some(ext) = extract_extension(lower_name) else {
            return 0;
        };
        if let Some(&id) = self.map.get(ext) {
            return id;
        }
        if self.names.len() >= u16::MAX as usize {
            return 0;
        }
        let id = self.names.len() as u16;
        let boxed: Box<str> = Box::from(ext);
        self.names.push(boxed.clone());
        self.map.insert(boxed, id);
        id
    }

    pub fn lookup(&self, ext_lower: &str) -> Option<u16> {
        let trimmed = ext_lower.trim_start_matches('.');
        if trimmed.is_empty() {
            return Some(0);
        }
        self.map.get(trimmed).copied()
    }

    pub fn len(&self) -> usize {
        self.names.len().saturating_sub(1)
    }

    pub fn estimated_bytes(&self) -> usize {
        self.names.iter().map(|s| s.len() + 16).sum::<usize>()
            + self.map.capacity() * (size_of::<Box<str>>() + size_of::<u16>() + 16)
    }
}

#[inline]
fn extract_extension(lower_name: &str) -> Option<&str> {
    let dot = lower_name.rfind('.')?;
    // Treat hidden dotfiles like ".gitignore" as having no extension.
    if dot == 0 || dot + 1 >= lower_name.len() {
        return None;
    }
    let ext = &lower_name[dot + 1..];
    if ext.len() > 32 {
        return None;
    }
    Some(ext)
}

/// Pure in-memory file index supporting instant search and live incremental updates.
pub struct FileIndex {
    pub(crate) volumes: Vec<VolumeInfo>,
    pub(crate) char_masks: Vec<u32>,
    pub(crate) hot: Vec<HotEntry>,
    pub(crate) meta: Vec<EntryMeta>,
    pub(crate) name_arena: Vec<u8>,
    pub(crate) lower_arena: Vec<u8>,
    pub(crate) lower_overflow: HashMap<u32, Box<str>>,
    pub(crate) exts: ExtInterner,
    /// Per-volume lookup map from `native_id` (e.g. NTFS FRN / APFS OID) to entry index.
    pub(crate) native_maps: Vec<HashMap<u64, u32>>,
    pub(crate) free_list: Vec<u32>,
    pub(crate) alive_count: usize,
    pub(crate) dead_arena_bytes: usize,
}

impl Default for FileIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl FileIndex {
    pub fn new() -> Self {
        Self {
            volumes: Vec::new(),
            char_masks: Vec::new(),
            hot: Vec::new(),
            meta: Vec::new(),
            name_arena: Vec::new(),
            lower_arena: Vec::new(),
            lower_overflow: HashMap::new(),
            exts: ExtInterner::new(),
            native_maps: Vec::new(),
            free_list: Vec::new(),
            alive_count: 0,
            dead_arena_bytes: 0,
        }
    }

    /// Pre-allocate buffers for bulk indexing (reduces reallocations during MFT / APFS scan).
    pub fn with_capacity(entry_cap: usize, avg_name_bytes: usize) -> Self {
        let arena_cap = entry_cap.saturating_mul(avg_name_bytes);
        Self {
            volumes: Vec::with_capacity(8),
            char_masks: Vec::with_capacity(entry_cap),
            hot: Vec::with_capacity(entry_cap),
            meta: Vec::with_capacity(entry_cap),
            name_arena: Vec::with_capacity(arena_cap),
            lower_arena: Vec::with_capacity(arena_cap),
            lower_overflow: HashMap::new(),
            exts: ExtInterner::new(),
            native_maps: Vec::with_capacity(8),
            free_list: Vec::new(),
            alive_count: 0,
            dead_arena_bytes: 0,
        }
    }

    /// Register a new volume and return its `volume_id`.
    pub fn add_volume(
        &mut self,
        kind: VolumeKind,
        root_path: impl AsRef<str>,
        label: impl Into<String>,
        serial: u64,
    ) -> u16 {
        assert!(self.volumes.len() < u16::MAX as usize, "too many volumes");
        let id = self.volumes.len() as u16;
        let normalized = VolumeInfo::normalize_root(root_path.as_ref());
        let drive_letter = VolumeInfo::extract_drive_letter(&normalized);
        let root_path_lower = normalized.to_lowercase();
        self.volumes.push(VolumeInfo {
            id,
            kind,
            root_path: normalized,
            root_path_lower,
            drive_letter,
            label: label.into(),
            serial,
            online: true,
        });
        self.native_maps.push(HashMap::new());
        id
    }

    pub fn volumes(&self) -> &[VolumeInfo] {
        &self.volumes
    }

    pub fn volume(&self, volume_id: u16) -> Option<&VolumeInfo> {
        self.volumes.get(volume_id as usize)
    }

    /// Update a volume's root path in O(1) (e.g. when APFS Reader mounts a Mac volume to `E:\`).
    pub fn set_volume_root(&mut self, volume_id: u16, new_root: impl AsRef<str>) -> bool {
        let Some(vol) = self.volumes.get_mut(volume_id as usize) else {
            return false;
        };
        let normalized = VolumeInfo::normalize_root(new_root.as_ref());
        vol.drive_letter = VolumeInfo::extract_drive_letter(&normalized);
        vol.root_path_lower = normalized.to_lowercase();
        vol.root_path = normalized;
        true
    }

    pub fn set_volume_online(&mut self, volume_id: u16, online: bool) -> bool {
        let Some(vol) = self.volumes.get_mut(volume_id as usize) else {
            return false;
        };
        vol.online = online;
        true
    }

    /// Reserve space for incoming entries on a volume.
    pub fn reserve_for_volume(&mut self, volume_id: u16, additional: usize, avg_name_bytes: usize) {
        self.char_masks.reserve(additional);
        self.hot.reserve(additional);
        self.meta.reserve(additional);
        let bytes = additional.saturating_mul(avg_name_bytes);
        self.name_arena.reserve(bytes);
        self.lower_arena.reserve(bytes);
        if let Some(map) = self.native_maps.get_mut(volume_id as usize) {
            map.reserve(additional);
        }
    }

    /// Insert one file or folder entry and return its stable `entry_id`.
    pub fn insert(&mut self, input: EntryInput<'_>) -> u32 {
        let entry_id = if let Some(reused) = self.free_list.pop() {
            reused
        } else {
            let id = self.hot.len() as u32;
            self.char_masks.push(0);
            self.hot.push(HotEntry {
                name_off: 0,
                parent_idx: NO_PARENT,
                name_len: 0,
                volume_id: 0,
                ext_id: 0,
                flags: 0,
                _pad: 0,
            });
            self.meta.push(EntryMeta::default());
            id
        };

        let (name_off, name_len, ext_id, mask, overflow_flag) =
            self.push_name(entry_id, input.name, input.is_dir);

        let mut flags = EntryFlags::ALIVE | overflow_flag;
        if input.is_dir {
            flags |= EntryFlags::IS_DIR;
        }
        if input.is_hidden {
            flags |= EntryFlags::IS_HIDDEN;
        }
        if input.is_system {
            flags |= EntryFlags::IS_SYSTEM;
        }

        let idx = entry_id as usize;
        self.char_masks[idx] = mask;
        self.hot[idx] = HotEntry {
            name_off,
            parent_idx: input.parent_idx,
            name_len,
            volume_id: input.volume_id,
            ext_id,
            flags,
            _pad: 0,
        };
        self.meta[idx] = EntryMeta {
            size: input.size,
            mtime_ns: input.mtime_ns,
            native_id: input.native_id,
        };
        self.alive_count += 1;

        if input.native_id != 0 {
            if let Some(map) = self.native_maps.get_mut(input.volume_id as usize) {
                map.insert(input.native_id, entry_id);
            }
        }

        entry_id
    }

    /// Look up an alive entry by its native filesystem ID (NTFS FRN, APFS OID, HFS+ CNID).
    #[inline]
    pub fn lookup_native(&self, volume_id: u16, native_id: u64) -> Option<u32> {
        let id = *self.native_maps.get(volume_id as usize)?.get(&native_id)?;
        if self.is_alive(id) {
            Some(id)
        } else {
            None
        }
    }

    /// Update an existing entry's parent index (used during two-pass MFT / B-tree builds).
    #[inline]
    pub fn set_parent(&mut self, entry_id: u32, parent_idx: u32) -> bool {
        let Some(slot) = self.hot.get_mut(entry_id as usize) else {
            return false;
        };
        if slot.flags & EntryFlags::ALIVE == 0 {
            return false;
        }
        slot.parent_idx = parent_idx;
        true
    }

    /// Update an existing entry's size and modification timestamp.
    #[inline]
    pub fn update_meta(&mut self, entry_id: u32, size: u64, mtime_ns: u64) -> bool {
        let idx = entry_id as usize;
        if idx >= self.hot.len() || (self.hot[idx].flags & EntryFlags::ALIVE == 0) {
            return false;
        }
        self.meta[idx].size = size;
        self.meta[idx].mtime_ns = mtime_ns;
        true
    }

    /// Rename and/or move an existing entry (used by live USN Change Journal updates).
    pub fn rename_or_move(&mut self, entry_id: u32, new_parent_idx: u32, new_name: &str) -> bool {
        let idx = entry_id as usize;
        if idx >= self.hot.len() || (self.hot[idx].flags & EntryFlags::ALIVE == 0) {
            return false;
        }

        let old = self.hot[idx];
        let is_dir = (old.flags & EntryFlags::IS_DIR) != 0;
        self.dead_arena_bytes += old.name_len as usize;
        if (old.flags & EntryFlags::LOWER_OVERFLOW) != 0 {
            self.lower_overflow.remove(&entry_id);
        }

        let (name_off, name_len, ext_id, mask, overflow_flag) =
            self.push_name(entry_id, new_name, is_dir);

        let keep_flags = old.flags & !EntryFlags::LOWER_OVERFLOW;
        self.char_masks[idx] = mask;
        self.hot[idx].name_off = name_off;
        self.hot[idx].name_len = name_len;
        self.hot[idx].parent_idx = new_parent_idx;
        self.hot[idx].ext_id = ext_id;
        self.hot[idx].flags = keep_flags | overflow_flag;
        true
    }

    /// Delete a single entry by ID.
    pub fn delete(&mut self, entry_id: u32) -> bool {
        let idx = entry_id as usize;
        if idx >= self.hot.len() || (self.hot[idx].flags & EntryFlags::ALIVE == 0) {
            return false;
        }
        let slot = self.hot[idx];
        let meta = self.meta[idx];

        self.hot[idx].flags = 0;
        self.char_masks[idx] = 0;
        self.dead_arena_bytes += slot.name_len as usize;
        if (slot.flags & EntryFlags::LOWER_OVERFLOW) != 0 {
            self.lower_overflow.remove(&entry_id);
        }
        if meta.native_id != 0 {
            if let Some(map) = self.native_maps.get_mut(slot.volume_id as usize) {
                if map.get(&meta.native_id).copied() == Some(entry_id) {
                    map.remove(&meta.native_id);
                }
            }
        }
        self.alive_count = self.alive_count.saturating_sub(1);
        self.free_list.push(entry_id);
        true
    }

    /// Remove all entries belonging to a volume (e.g. when a USB or APFS drive is unplugged).
    /// Returns the number of removed entries.
    pub fn remove_volume(&mut self, volume_id: u16) -> usize {
        if (volume_id as usize) >= self.volumes.len() {
            return 0;
        }
        self.volumes[volume_id as usize].online = false;
        if let Some(map) = self.native_maps.get_mut(volume_id as usize) {
            map.clear();
            map.shrink_to_fit();
        }

        let mut removed = 0usize;
        for idx in 0..self.hot.len() {
            let slot = self.hot[idx];
            if (slot.flags & EntryFlags::ALIVE) != 0 && slot.volume_id == volume_id {
                self.hot[idx].flags = 0;
                self.char_masks[idx] = 0;
                self.dead_arena_bytes += slot.name_len as usize;
                if (slot.flags & EntryFlags::LOWER_OVERFLOW) != 0 {
                    self.lower_overflow.remove(&(idx as u32));
                }
                self.free_list.push(idx as u32);
                removed += 1;
            }
        }
        self.alive_count = self.alive_count.saturating_sub(removed);

        // Automatically compact if dead space is large (>30% dead slots or >4 MiB dead arena).
        let dead_slots = self.free_list.len();
        if self.hot.len() > 1024
            && (dead_slots * 10 > self.hot.len() * 3
                || self.dead_arena_bytes > 4 * 1024 * 1024)
        {
            self.compact();
        }
        removed
    }

    /// Compact dead slots and arena bytes, remapping `parent_idx` and `native_maps`.
    pub fn compact(&mut self) {
        let total = self.hot.len();
        let mut remap = vec![NO_PARENT; total];
        let mut new_hot = Vec::with_capacity(self.alive_count);
        let mut new_masks = Vec::with_capacity(self.alive_count);
        let mut new_meta = Vec::with_capacity(self.alive_count);
        let live_arena_est = self.name_arena.len().saturating_sub(self.dead_arena_bytes);
        let mut new_name_arena = Vec::with_capacity(live_arena_est);
        let mut new_lower_arena = Vec::with_capacity(live_arena_est);
        let mut new_overflow = HashMap::new();

        for map in &mut self.native_maps {
            map.clear();
        }

        for old_idx in 0..total {
            let slot = self.hot[old_idx];
            if (slot.flags & EntryFlags::ALIVE) == 0 {
                continue;
            }
            let new_idx = new_hot.len() as u32;
            remap[old_idx] = new_idx;

            let off = slot.name_off as usize;
            let len = slot.name_len as usize;
            let new_off = new_name_arena.len() as u32;
            new_name_arena.extend_from_slice(&self.name_arena[off..off + len]);
            new_lower_arena.extend_from_slice(&self.lower_arena[off..off + len]);

            if (slot.flags & EntryFlags::LOWER_OVERFLOW) != 0 {
                if let Some(ov) = self.lower_overflow.remove(&(old_idx as u32)) {
                    new_overflow.insert(new_idx, ov);
                }
            }

            let mut updated = slot;
            updated.name_off = new_off;
            new_hot.push(updated);
            new_masks.push(self.char_masks[old_idx]);

            let meta = self.meta[old_idx];
            new_meta.push(meta);
            if meta.native_id != 0 {
                if let Some(map) = self.native_maps.get_mut(slot.volume_id as usize) {
                    map.insert(meta.native_id, new_idx);
                }
            }
        }

        // Remap parent pointers.
        for slot in &mut new_hot {
            if slot.parent_idx != NO_PARENT {
                let p = slot.parent_idx as usize;
                slot.parent_idx = remap.get(p).copied().unwrap_or(NO_PARENT);
            }
        }

        self.hot = new_hot;
        self.char_masks = new_masks;
        self.meta = new_meta;
        self.name_arena = new_name_arena;
        self.lower_arena = new_lower_arena;
        self.lower_overflow = new_overflow;
        self.free_list.clear();
        self.dead_arena_bytes = 0;
        self.alive_count = self.hot.len();
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.alive_count
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.alive_count == 0
    }

    #[inline]
    pub fn is_alive(&self, entry_id: u32) -> bool {
        self.hot
            .get(entry_id as usize)
            .is_some_and(|s| (s.flags & EntryFlags::ALIVE) != 0)
    }

    #[inline]
    pub fn name(&self, entry_id: u32) -> &str {
        let slot = &self.hot[entry_id as usize];
        let off = slot.name_off as usize;
        let len = slot.name_len as usize;
        // SAFETY: only valid UTF-8 slices from `&str` are ever pushed to `name_arena`.
        unsafe { std::str::from_utf8_unchecked(&self.name_arena[off..off + len]) }
    }

    #[inline]
    pub fn lower_name(&self, entry_id: u32) -> &str {
        let slot = &self.hot[entry_id as usize];
        if (slot.flags & EntryFlags::LOWER_OVERFLOW) == 0 {
            let off = slot.name_off as usize;
            let len = slot.name_len as usize;
            // SAFETY: only valid UTF-8 lowercased bytes are stored when LOWER_OVERFLOW is 0.
            unsafe { std::str::from_utf8_unchecked(&self.lower_arena[off..off + len]) }
        } else {
            self.lower_overflow
                .get(&entry_id)
                .map(|s| s.as_ref())
                .unwrap_or("")
        }
    }

    #[inline]
    pub fn hot_entry(&self, entry_id: u32) -> Option<HotEntry> {
        let slot = *self.hot.get(entry_id as usize)?;
        if (slot.flags & EntryFlags::ALIVE) != 0 {
            Some(slot)
        } else {
            None
        }
    }

    #[inline]
    pub fn meta_entry(&self, entry_id: u32) -> Option<EntryMeta> {
        if self.is_alive(entry_id) {
            self.meta.get(entry_id as usize).copied()
        } else {
            None
        }
    }

    /// Reconstruct the parent directory path (e.g. `C:\Users\Alice\Docs`) into `out`.
    pub fn parent_path_into(&self, entry_id: u32, out: &mut String, chain: &mut Vec<u32>) {
        out.clear();
        chain.clear();
        let Some(slot) = self.hot.get(entry_id as usize) else {
            return;
        };
        if let Some(vol) = self.volumes.get(slot.volume_id as usize) {
            out.push_str(&vol.root_path);
        }

        let mut cur = slot.parent_idx;
        let mut depth = 0usize;
        while cur != NO_PARENT && depth < MAX_PATH_DEPTH {
            let Some(p) = self.hot.get(cur as usize) else {
                break;
            };
            if (p.flags & EntryFlags::ALIVE) == 0 {
                break;
            }
            chain.push(cur);
            cur = p.parent_idx;
            depth += 1;
        }

        for (i, &dir_id) in chain.iter().rev().enumerate() {
            if i > 0 {
                out.push('\\');
            }
            out.push_str(self.name(dir_id));
        }
    }

    /// Reconstruct the full path (e.g. `C:\Users\Alice\Docs\report.pdf`) into `out`.
    pub fn full_path_into(&self, entry_id: u32, out: &mut String, chain: &mut Vec<u32>) {
        self.parent_path_into(entry_id, out, chain);
        if !out.is_empty() && !out.ends_with('\\') {
            out.push('\\');
        }
        out.push_str(self.name(entry_id));
    }

    /// Reconstruct the lowercased full path into `out` (zero extra heap allocations when reusing buffers).
    pub(crate) fn full_path_lower_into(
        &self,
        entry_id: u32,
        out: &mut String,
        chain: &mut Vec<u32>,
    ) {
        out.clear();
        chain.clear();
        let Some(slot) = self.hot.get(entry_id as usize) else {
            return;
        };
        if let Some(vol) = self.volumes.get(slot.volume_id as usize) {
            out.push_str(&vol.root_path_lower);
        }

        let mut cur = slot.parent_idx;
        let mut depth = 0usize;
        while cur != NO_PARENT && depth < MAX_PATH_DEPTH {
            let Some(p) = self.hot.get(cur as usize) else {
                break;
            };
            if (p.flags & EntryFlags::ALIVE) == 0 {
                break;
            }
            chain.push(cur);
            cur = p.parent_idx;
            depth += 1;
        }

        for &dir_id in chain.iter().rev() {
            if !out.is_empty() && !out.ends_with('\\') {
                out.push('\\');
            }
            out.push_str(self.lower_name(dir_id));
        }
        if !out.is_empty() && !out.ends_with('\\') {
            out.push('\\');
        }
        out.push_str(self.lower_name(entry_id));
    }

    pub fn parent_path(&self, entry_id: u32) -> String {
        let mut out = String::with_capacity(64);
        let mut chain = Vec::with_capacity(16);
        self.parent_path_into(entry_id, &mut out, &mut chain);
        out
    }

    pub fn full_path(&self, entry_id: u32) -> String {
        let mut out = String::with_capacity(96);
        let mut chain = Vec::with_capacity(16);
        self.full_path_into(entry_id, &mut out, &mut chain);
        out
    }

    pub fn entry_view(&self, entry_id: u32) -> Option<EntryView> {
        let slot = self.hot_entry(entry_id)?;
        let meta = self.meta[entry_id as usize];
        let mut parent_path = String::with_capacity(64);
        let mut chain = Vec::with_capacity(16);
        self.parent_path_into(entry_id, &mut parent_path, &mut chain);
        let name = self.name(entry_id).to_string();
        let mut full_path = String::with_capacity(parent_path.len() + name.len() + 1);
        full_path.push_str(&parent_path);
        if !full_path.is_empty() && !full_path.ends_with('\\') {
            full_path.push('\\');
        }
        full_path.push_str(&name);
        Some(EntryView {
            id: entry_id,
            volume_id: slot.volume_id,
            parent_idx: slot.parent_idx,
            name,
            full_path,
            parent_path,
            is_dir: (slot.flags & EntryFlags::IS_DIR) != 0,
            size: meta.size,
            mtime_ns: meta.mtime_ns,
            native_id: meta.native_id,
        })
    }

    /// Return current counts and honest estimated RAM bytes of all index allocations.
    pub fn stats(&self) -> IndexStats {
        let native_map_bytes: usize = self
            .native_maps
            .iter()
            .map(|m| m.capacity() * (size_of::<u64>() + size_of::<u32>() + 4))
            .sum();
        let overflow_bytes: usize = self
            .lower_overflow
            .values()
            .map(|s| s.len() + 24)
            .sum::<usize>()
            + self.lower_overflow.capacity() * 24;
        let estimated_ram_bytes = self.char_masks.capacity() * size_of::<u32>()
            + self.hot.capacity() * size_of::<HotEntry>()
            + self.meta.capacity() * size_of::<EntryMeta>()
            + self.name_arena.capacity()
            + self.lower_arena.capacity()
            + self.free_list.capacity() * size_of::<u32>()
            + native_map_bytes
            + overflow_bytes
            + self.exts.estimated_bytes();

        IndexStats {
            alive_entries: self.alive_count,
            total_slots: self.hot.len(),
            free_slots: self.free_list.len(),
            volumes: self.volumes.len(),
            online_volumes: self.volumes.iter().filter(|v| v.online).count(),
            unique_extensions: self.exts.len(),
            name_arena_bytes: self.name_arena.len(),
            dead_arena_bytes: self.dead_arena_bytes,
            estimated_ram_bytes,
        }
    }

    fn push_name(&mut self, entry_id: u32, raw_name: &str, is_dir: bool) -> (u32, u16, u16, u32, u8) {
        // Clamp extreme filenames (>65535 bytes) safely on a UTF-8 char boundary.
        let name = if raw_name.len() > u16::MAX as usize {
            let mut end = u16::MAX as usize;
            while !raw_name.is_char_boundary(end) {
                end -= 1;
            }
            &raw_name[..end]
        } else {
            raw_name
        };

        let name_off = u32::try_from(self.name_arena.len()).expect("name_arena exceeded 4 GiB");
        let name_len = name.len() as u16;
        self.name_arena.extend_from_slice(name.as_bytes());

        if name.is_ascii() {
            let start = self.lower_arena.len();
            self.lower_arena.reserve(name.len());
            let mut mask = 0u32;
            for &b in name.as_bytes() {
                let lb = b.to_ascii_lowercase();
                mask |= char_mask_bit(lb);
                self.lower_arena.push(lb);
            }
            // SAFETY: ASCII bytes are valid UTF-8.
            let lower_str = unsafe { std::str::from_utf8_unchecked(&self.lower_arena[start..]) };
            // Extract ext before borrowing self.exts mutably by using a tiny stack buffer if <= 32.
            let ext_id = if is_dir {
                0
            } else if let Some(ext) = extract_extension(lower_str) {
                let mut stack_buf = [0u8; 32];
                let len = ext.len();
                stack_buf[..len].copy_from_slice(ext.as_bytes());
                let ext_copy = unsafe { std::str::from_utf8_unchecked(&stack_buf[..len]) };
                self.exts.intern_from_lower_name_ext(ext_copy)
            } else {
                0
            };
            (name_off, name_len, ext_id, mask, 0)
        } else {
            let lower = name.to_lowercase();
            let ext_id = self.exts.intern_from_lower_name(&lower, is_dir);
            if lower.len() == name.len() {
                let mask = char_mask_bytes(lower.as_bytes());
                self.lower_arena.extend_from_slice(lower.as_bytes());
                (name_off, name_len, ext_id, mask, 0)
            } else {
                // Rare Unicode byte-length change (e.g. Turkish dotted capital İ).
                // Pad lower_arena to preserve lockstep offsets; set mask to u32::MAX for 0 false negatives.
                self.lower_arena
                    .resize(self.lower_arena.len() + name.len(), 0);
                self.lower_overflow.insert(entry_id, lower.into_boxed_str());
                (
                    name_off,
                    name_len,
                    ext_id,
                    u32::MAX,
                    EntryFlags::LOWER_OVERFLOW,
                )
            }
        }
    }
}

impl ExtInterner {
    fn intern_from_lower_name_ext(&mut self, ext: &str) -> u16 {
        if let Some(&id) = self.map.get(ext) {
            return id;
        }
        if self.names.len() >= u16::MAX as usize {
            return 0;
        }
        let id = self.names.len() as u16;
        let boxed: Box<str> = Box::from(ext);
        self.names.push(boxed.clone());
        self.map.insert(boxed, id);
        id
    }
}
