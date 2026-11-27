//! Compact binary snapshot cache (`findit.db`) for instant startup.
//!
//! Stores volume metadata, NTFS USN checkpoints / APFS XIDs, and all alive index
//! entries with an FNV-1a 64-bit integrity checksum and atomic temp-file swap.

use findit_index::{EntryFlags, EntryInput, FileIndex, NO_PARENT, VolumeKind};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

const CACHE_MAGIC: &[u8; 8] = b"FINDITDB";
const CACHE_VERSION: u32 = 1;

/// Per-volume sync checkpoint persisted alongside the index so restarts can
/// replay NTFS USN deltas or skip unchanged APFS volumes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VolumeCheckpoint {
    pub usn_journal_id: u64,
    pub next_usn: i64,
    pub apfs_xid: u64,
}

/// Loaded index + per-volume checkpoints from disk.
pub struct LoadedCache {
    pub index: FileIndex,
    pub checkpoints: HashMap<u16, VolumeCheckpoint>,
}

struct HashWriter<W: Write> {
    inner: W,
    hash: u64,
}

impl<W: Write> HashWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            hash: 0xcbf2_9ce4_8422_2325,
        }
    }
    fn write_all_hashed(&mut self, buf: &[u8]) -> std::io::Result<()> {
        for &b in buf {
            self.hash ^= b as u64;
            self.hash = self.hash.wrapping_mul(0x0100_0000_01b3);
        }
        self.inner.write_all(buf)
    }
    fn write_u8(&mut self, v: u8) -> std::io::Result<()> {
        self.write_all_hashed(&[v])
    }
    fn write_u16(&mut self, v: u16) -> std::io::Result<()> {
        self.write_all_hashed(&v.to_le_bytes())
    }
    fn write_u32(&mut self, v: u32) -> std::io::Result<()> {
        self.write_all_hashed(&v.to_le_bytes())
    }
    fn write_u64(&mut self, v: u64) -> std::io::Result<()> {
        self.write_all_hashed(&v.to_le_bytes())
    }
    fn write_i64(&mut self, v: i64) -> std::io::Result<()> {
        self.write_all_hashed(&v.to_le_bytes())
    }
    fn write_str(&mut self, s: &str) -> std::io::Result<()> {
        let b = s.as_bytes();
        self.write_u16(b.len().min(u16::MAX as usize) as u16)?;
        self.write_all_hashed(&b[..b.len().min(u16::MAX as usize)])
    }
}

struct HashReader<R: Read> {
    inner: R,
    hash: u64,
}

impl<R: Read> HashReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hash: 0xcbf2_9ce4_8422_2325,
        }
    }
    fn read_exact_hashed(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        self.inner.read_exact(buf)?;
        for &b in buf.iter() {
            self.hash ^= b as u64;
            self.hash = self.hash.wrapping_mul(0x0100_0000_01b3);
        }
        Ok(())
    }
    fn read_u8(&mut self) -> std::io::Result<u8> {
        let mut b = [0u8; 1];
        self.read_exact_hashed(&mut b)?;
        Ok(b[0])
    }
    fn read_u16(&mut self) -> std::io::Result<u16> {
        let mut b = [0u8; 2];
        self.read_exact_hashed(&mut b)?;
        Ok(u16::from_le_bytes(b))
    }
    fn read_u32(&mut self) -> std::io::Result<u32> {
        let mut b = [0u8; 4];
        self.read_exact_hashed(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }
    fn read_u64(&mut self) -> std::io::Result<u64> {
        let mut b = [0u8; 8];
        self.read_exact_hashed(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }
    fn read_i64(&mut self) -> std::io::Result<i64> {
        let mut b = [0u8; 8];
        self.read_exact_hashed(&mut b)?;
        Ok(i64::from_le_bytes(b))
    }
    fn read_str(&mut self, scratch: &mut Vec<u8>) -> std::io::Result<String> {
        let len = self.read_u16()? as usize;
        scratch.resize(len, 0);
        self.read_exact_hashed(scratch)?;
        Ok(String::from_utf8_lossy(scratch).into_owned())
    }
}

fn kind_from_u8(v: u8) -> VolumeKind {
    match v {
        1 => VolumeKind::Ntfs,
        2 => VolumeKind::Apfs,
        3 => VolumeKind::HfsPlus,
        4 => VolumeKind::ExFat,
        5 => VolumeKind::Fat32,
        _ => VolumeKind::Other,
    }
}

/// Save `index` and per-volume checkpoints atomically to `path` (via `.tmp` + rename).
pub fn save_cache(
    path: &Path,
    index: &FileIndex,
    checkpoints: &HashMap<u16, VolumeCheckpoint>,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create cache dir {}: {e}", parent.display()))?;
    }
    let tmp_path = path.with_extension("db.tmp");
    let f = File::create(&tmp_path)
        .map_err(|e| format!("create temp cache {}: {e}", tmp_path.display()))?;
    let mut w = HashWriter::new(BufWriter::with_capacity(256 * 1024, f));

    let write_res: std::io::Result<()> = (|| {
        w.write_all_hashed(CACHE_MAGIC)?;
        w.write_u32(CACHE_VERSION)?;

        // Volumes
        let vols = index.volumes();
        w.write_u32(vols.len() as u32)?;
        for vol in vols {
            w.write_u8(vol.kind as u8)?;
            w.write_u8(if vol.online { 1 } else { 0 })?;
            w.write_u64(vol.serial)?;
            w.write_str(&vol.root_path)?;
            w.write_str(&vol.label)?;
            let cp = checkpoints.get(&vol.id).copied().unwrap_or_default();
            w.write_u64(cp.usn_journal_id)?;
            w.write_i64(cp.next_usn)?;
            w.write_u64(cp.apfs_xid)?;
        }

        // Build dense remap for alive entries so parent indices remain exact even if fragmented.
        let stats = index.stats();
        let total_slots = stats.total_slots;
        let mut remap = vec![NO_PARENT; total_slots];
        let mut alive_ids = Vec::with_capacity(stats.alive_entries);
        for id in 0..total_slots as u32 {
            if index.is_alive(id) {
                remap[id as usize] = alive_ids.len() as u32;
                alive_ids.push(id);
            }
        }

        w.write_u32(alive_ids.len() as u32)?;
        for &old_id in &alive_ids {
            let hot = index.hot_entry(old_id).unwrap();
            let meta = index.meta_entry(old_id).unwrap();
            let mapped_parent = if hot.parent_idx == NO_PARENT {
                NO_PARENT
            } else {
                remap
                    .get(hot.parent_idx as usize)
                    .copied()
                    .unwrap_or(NO_PARENT)
            };
            w.write_u16(hot.volume_id)?;
            w.write_u32(mapped_parent)?;
            w.write_u8(hot.flags & (EntryFlags::IS_DIR | EntryFlags::IS_HIDDEN | EntryFlags::IS_SYSTEM))?;
            w.write_u64(meta.size)?;
            w.write_u64(meta.mtime_ns)?;
            w.write_u64(meta.native_id)?;
            w.write_str(index.name(old_id))?;
        }

        // Write trailing FNV-1a 64-bit checksum (not itself hashed).
        let checksum = w.hash;
        w.inner.write_all(&checksum.to_le_bytes())?;
        w.inner.flush()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("write cache failed: {e}"));
    }

    // Windows `rename` fails if destination exists, so remove old cache first if present.
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp_path, path)
        .map_err(|e| format!("commit cache {}: {e}", path.display()))?;
    Ok(())
}

/// Load a saved index cache from `path`, verifying magic, version, and 64-bit checksum.
pub fn load_cache(path: &Path) -> Result<LoadedCache, String> {
    let f = File::open(path).map_err(|e| format!("open cache {}: {e}", path.display()))?;
    let mut r = HashReader::new(BufReader::with_capacity(256 * 1024, f));
    let mut scratch = Vec::with_capacity(256);

    let mut magic = [0u8; 8];
    r.read_exact_hashed(&mut magic)
        .map_err(|e| format!("read cache header: {e}"))?;
    if &magic != CACHE_MAGIC {
        return Err("invalid cache magic".to_string());
    }
    let ver = r.read_u32().map_err(|e| format!("read version: {e}"))?;
    if ver != CACHE_VERSION {
        return Err(format!("unsupported cache version {ver}"));
    }

    let vol_count = r.read_u32().map_err(|e| format!("read vol_count: {e}"))? as usize;
    if vol_count > 1024 {
        return Err(format!("implausible volume count {vol_count}"));
    }

    let mut vols_tmp = Vec::with_capacity(vol_count);
    let mut checkpoints = HashMap::new();
    for vi in 0..vol_count {
        let kind = kind_from_u8(r.read_u8().map_err(|e| format!("read vol kind: {e}"))?);
        let online = r.read_u8().map_err(|e| format!("read vol online: {e}"))? != 0;
        let serial = r.read_u64().map_err(|e| format!("read vol serial: {e}"))?;
        let root_path = r
            .read_str(&mut scratch)
            .map_err(|e| format!("read vol root: {e}"))?;
        let label = r
            .read_str(&mut scratch)
            .map_err(|e| format!("read vol label: {e}"))?;
        let cp = VolumeCheckpoint {
            usn_journal_id: r.read_u64().map_err(|e| format!("read jid: {e}"))?,
            next_usn: r.read_i64().map_err(|e| format!("read usn: {e}"))?,
            apfs_xid: r.read_u64().map_err(|e| format!("read xid: {e}"))?,
        };
        vols_tmp.push((kind, online, serial, root_path, label));
        checkpoints.insert(vi as u16, cp);
    }

    let entry_count = r
        .read_u32()
        .map_err(|e| format!("read entry_count: {e}"))? as usize;
    let mut index = FileIndex::with_capacity(entry_count, 24);
    for (kind, online, serial, root_path, label) in vols_tmp {
        let vid = index.add_volume(kind, &root_path, label, serial);
        index.set_volume_online(vid, online);
    }

    let mut parents = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let volume_id = r.read_u16().map_err(|e| format!("read volume_id: {e}"))?;
        let parent_idx = r.read_u32().map_err(|e| format!("read parent_idx: {e}"))?;
        let flags = r.read_u8().map_err(|e| format!("read flags: {e}"))?;
        let size = r.read_u64().map_err(|e| format!("read size: {e}"))?;
        let mtime_ns = r.read_u64().map_err(|e| format!("read mtime: {e}"))?;
        let native_id = r.read_u64().map_err(|e| format!("read native_id: {e}"))?;
        let name = r
            .read_str(&mut scratch)
            .map_err(|e| format!("read name: {e}"))?;
        let id = index.insert(EntryInput {
            volume_id,
            parent_idx: NO_PARENT,
            name: &name,
            is_dir: (flags & EntryFlags::IS_DIR) != 0,
            is_hidden: (flags & EntryFlags::IS_HIDDEN) != 0,
            is_system: (flags & EntryFlags::IS_SYSTEM) != 0,
            size,
            mtime_ns,
            native_id,
        });
        parents.push((id, parent_idx));
    }
    for (id, parent_idx) in parents {
        if parent_idx != NO_PARENT {
            index.set_parent(id, parent_idx);
        }
    }

    let computed = r.hash;
    let mut stored_bytes = [0u8; 8];
    r.inner
        .read_exact(&mut stored_bytes)
        .map_err(|e| format!("read cache checksum: {e}"))?;
    let stored = u64::from_le_bytes(stored_bytes);
    if stored != computed {
        return Err(format!(
            "cache checksum mismatch (stored {stored:#x}, computed {computed:#x})"
        ));
    }

    Ok(LoadedCache { index, checkpoints })
}
