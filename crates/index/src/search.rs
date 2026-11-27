//! Instant parallel in-memory search and sorting over [`FileIndex`].

use crate::query::{CompiledQuery, KindFilter};
use crate::store::{EntryFlags, FileIndex, HotEntry};
use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Instant;

/// Column to sort search results by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    Path,
    Size,
    DateModified,
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

/// Options controlling query execution and result ordering.
#[derive(Debug, Clone, Copy)]
pub struct SearchOptions {
    pub sort_field: SortField,
    pub sort_order: SortOrder,
    /// Optional cap on returned sorted IDs (`None` returns all matches).
    pub limit: Option<usize>,
    /// Enable multi-threaded scan for large indexes (>= 32,768 slots).
    pub parallel: bool,
    /// Hide entries flagged hidden or system.
    pub hide_hidden: bool,
    /// Match plain query terms against the full path instead of filename only.
    pub match_path: bool,
    /// Enforce exact case matching for plain substring terms.
    pub case_sensitive: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            sort_field: SortField::Name,
            sort_order: SortOrder::Asc,
            limit: None,
            parallel: true,
            hide_hidden: false,
            match_path: false,
            case_sensitive: false,
        }
    }
}

/// Result of a search query.
#[derive(Debug, Clone)]
pub struct SearchResult {
    /// Entry IDs sorted according to [`SearchOptions`].
    pub ids: Vec<u32>,
    /// Total number of matching entries (may exceed `ids.len()` if `limit` was set).
    pub total_matches: usize,
    /// Wall-clock query time in microseconds.
    pub elapsed_us: u64,
    /// True if aborted early via the cancellation token.
    pub cancelled: bool,
}

const PARALLEL_THRESHOLD: usize = 32_768;
const CANCEL_CHECK_STRIDE: usize = 4096;

impl FileIndex {
    /// Execute a search string with the given options and optional cancellation flag.
    pub fn search(
        &self,
        query_str: &str,
        options: SearchOptions,
        cancel: Option<&AtomicBool>,
    ) -> SearchResult {
        let start = Instant::now();
        let compiled = CompiledQuery::parse(query_str, self);
        let mut res = self.search_compiled(&compiled, options, cancel);
        res.elapsed_us = start.elapsed().as_micros() as u64;
        res
    }

    /// Execute a pre-compiled query over the in-memory index (0 disk reads).
    pub fn search_compiled(
        &self,
        query: &CompiledQuery,
        options: SearchOptions,
        cancel: Option<&AtomicBool>,
    ) -> SearchResult {
        let start = Instant::now();
        if query.impossible || self.alive_count == 0 {
            return SearchResult {
                ids: Vec::new(),
                total_matches: 0,
                elapsed_us: start.elapsed().as_micros() as u64,
                cancelled: false,
            };
        }

        let total_slots = self.hot.len();
        let threads = if options.parallel && total_slots >= PARALLEL_THRESHOLD {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .clamp(1, 16)
        } else {
            1
        };

        let mut matches = if threads <= 1 {
            self.scan_range(0, total_slots, query, options, cancel)
        } else {
            let chunk_size = total_slots.div_ceil(threads);
            let chunks: Vec<Vec<u32>> = std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(threads);
                for t in 0..threads {
                    let lo = t * chunk_size;
                    if lo >= total_slots {
                        break;
                    }
                    let hi = (lo + chunk_size).min(total_slots);
                    handles.push(s.spawn(move || self.scan_range(lo, hi, query, options, cancel)));
                }
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_default())
                    .collect()
            });
            let total_found: usize = chunks.iter().map(Vec::len).sum();
            let mut merged = Vec::with_capacity(total_found);
            for chunk in chunks {
                merged.extend_from_slice(&chunk);
            }
            merged
        };

        if is_cancelled(cancel) {
            return SearchResult {
                ids: Vec::new(),
                total_matches: 0,
                elapsed_us: start.elapsed().as_micros() as u64,
                cancelled: true,
            };
        }

        let total_matches = matches.len();
        self.sort_matches(&mut matches, options);

        SearchResult {
            ids: matches,
            total_matches,
            elapsed_us: start.elapsed().as_micros() as u64,
            cancelled: false,
        }
    }

    fn scan_range(
        &self,
        start: usize,
        end: usize,
        query: &CompiledQuery,
        options: SearchOptions,
        cancel: Option<&AtomicBool>,
    ) -> Vec<u32> {
        let mut out = Vec::with_capacity(256);
        let masks = &self.char_masks;
        let hot = &self.hot;
        let lower_arena = &self.lower_arena;

        // When match_path is enabled, plain filename terms may match inside parent folder names,
        // so disable filename-only char_mask & min_name_len rejection.
        let req_mask = if options.match_path { 0 } else { query.required_mask };
        let min_name_len = if options.match_path { 0 } else { query.min_name_len };
        let has_path_terms = !query.path_terms.is_empty();
        let has_name_terms = !query.name_terms.is_empty();
        let allowed_vols = query.allowed_volumes.as_deref();
        let excluded_vols = query.excluded_volumes.as_slice();
        let allowed_exts = query.allowed_exts.as_deref();
        let excluded_exts = query.excluded_exts.as_slice();
        let kind = query.kind;
        let hide_hidden = options.hide_hidden;
        let case_sensitive = options.case_sensitive;
        let raw_tokens: Vec<&str> = if case_sensitive {
            query
                .raw
                .split_whitespace()
                .filter(|t| {
                    let l = t.to_ascii_lowercase();
                    !l.starts_with('!')
                        && !l.starts_with("ext:")
                        && !l.starts_with("path:")
                        && l != "folder:"
                        && l != "dir:"
                        && l != "file:"
                        && !l.contains('*')
                        && !l.contains('?')
                        && !(l.len() <= 3 && l.as_bytes().get(1) == Some(&b':'))
                })
                .collect()
        } else {
            Vec::new()
        };

        let mut path_buf = String::new();
        let mut chain_buf = Vec::new();

        for i in start..end {
            if (i & (CANCEL_CHECK_STRIDE - 1)) == 0 && is_cancelled(cancel) {
                return Vec::new();
            }

            // Ultra-fast L3-cache bitmask pre-filter (rejects ~95-99% of entries in 1 instruction).
            if req_mask != 0 && (masks[i] & req_mask) != req_mask {
                continue;
            }

            let slot: HotEntry = hot[i];
            if (slot.flags & EntryFlags::ALIVE) == 0 {
                continue;
            }
            if hide_hidden && (slot.flags & (EntryFlags::IS_HIDDEN | EntryFlags::IS_SYSTEM)) != 0 {
                continue;
            }

            if (slot.name_len as usize) < min_name_len
                && (slot.flags & EntryFlags::LOWER_OVERFLOW) == 0
            {
                continue;
            }

            // Folder / file filter.
            match kind {
                KindFilter::Any => {}
                KindFilter::FoldersOnly => {
                    if (slot.flags & EntryFlags::IS_DIR) == 0 {
                        continue;
                    }
                }
                KindFilter::FilesOnly => {
                    if (slot.flags & EntryFlags::IS_DIR) != 0 {
                        continue;
                    }
                }
            }

            // Volume online + drive filter.
            if !self.volumes[slot.volume_id as usize].online {
                continue;
            }
            if let Some(allowed) = allowed_vols {
                if !allowed.contains(&slot.volume_id) {
                    continue;
                }
            }
            if !excluded_vols.is_empty() && excluded_vols.contains(&slot.volume_id) {
                continue;
            }

            // Interned extension filter (O(1) u16 compare).
            if let Some(allowed) = allowed_exts {
                if !allowed.contains(&slot.ext_id) {
                    continue;
                }
            }
            if !excluded_exts.is_empty() && excluded_exts.contains(&slot.ext_id) {
                continue;
            }

            // Filename terms (or full path when `options.match_path` is enabled).
            if has_name_terms {
                let mut matched = true;
                if options.match_path {
                    self.full_path_lower_into(i as u32, &mut path_buf, &mut chain_buf);
                    let target = path_buf.as_bytes();
                    for term in &query.name_terms {
                        let hit = term.matcher.matches(target);
                        if hit == term.negated {
                            matched = false;
                            break;
                        }
                    }
                } else {
                    let lower_bytes: &[u8] = if (slot.flags & EntryFlags::LOWER_OVERFLOW) == 0 {
                        let off = slot.name_off as usize;
                        let len = slot.name_len as usize;
                        &lower_arena[off..off + len]
                    } else {
                        self.lower_overflow
                            .get(&(i as u32))
                            .map(|s| s.as_bytes())
                            .unwrap_or(b"")
                    };

                    for term in &query.name_terms {
                        let hit = term.matcher.matches(lower_bytes);
                        if hit == term.negated {
                            matched = false;
                            break;
                        }
                    }
                }
                if !matched {
                    continue;
                }
                if case_sensitive && !raw_tokens.is_empty() {
                    let exact = if options.match_path {
                        self.full_path_into(i as u32, &mut path_buf, &mut chain_buf);
                        path_buf.as_str()
                    } else {
                        self.name(i as u32)
                    };
                    if !raw_tokens.iter().all(|tok| exact.contains(tok)) {
                        continue;
                    }
                }
            }

            // Path terms (only reconstruct path if query actually asks for path matching).
            if has_path_terms {
                self.full_path_lower_into(i as u32, &mut path_buf, &mut chain_buf);
                let path_bytes = path_buf.as_bytes();
                let mut matched = true;
                for term in &query.path_terms {
                    let hit = term.matcher.matches(path_bytes);
                    if hit == term.negated {
                        matched = false;
                        break;
                    }
                }
                if !matched {
                    continue;
                }
            }

            out.push(i as u32);
        }

        out
    }

    fn sort_matches(&self, ids: &mut Vec<u32>, options: SearchOptions) {
        if ids.len() <= 1 {
            if let Some(limit) = options.limit {
                ids.truncate(limit);
            }
            return;
        }

        let desc = options.sort_order == SortOrder::Desc;

        // Special case for Path sort: pre-materialize lowercased full paths if set is moderate,
        // or compare cleanly without O(N log N) repeated allocations.
        if options.sort_field == SortField::Path {
            let mut keyed: Vec<(u32, String)> = Vec::with_capacity(ids.len());
            let mut chain = Vec::with_capacity(16);
            for &id in ids.iter() {
                let mut p = String::with_capacity(64);
                self.full_path_lower_into(id, &mut p, &mut chain);
                keyed.push((id, p));
            }
            let cmp = |a: &(u32, String), b: &(u32, String)| {
                let ord = a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0));
                if desc { ord.reverse() } else { ord }
            };
            if let Some(limit) = options.limit {
                if limit < keyed.len() {
                    if limit > 0 {
                        keyed.select_nth_unstable_by(limit, cmp);
                    }
                    keyed.truncate(limit);
                }
            }
            keyed.sort_unstable_by(cmp);
            ids.clear();
            ids.extend(keyed.into_iter().map(|(id, _)| id));
            return;
        }

        let cmp = |&a: &u32, &b: &u32| -> Ordering {
            let ord = match options.sort_field {
                SortField::Name => {
                    // Folders first in ascending name sort (classic Everything feel) or pure name?
                    // Pure case-insensitive name with folder-first tie-breaker is crisp and predictable.
                    let ha = self.hot[a as usize];
                    let hb = self.hot[b as usize];
                    let da = (ha.flags & EntryFlags::IS_DIR) != 0;
                    let db = (hb.flags & EntryFlags::IS_DIR) != 0;
                    db.cmp(&da)
                        .then_with(|| self.lower_name(a).cmp(self.lower_name(b)))
                        .then_with(|| a.cmp(&b))
                }
                SortField::Size => self.meta[a as usize]
                    .size
                    .cmp(&self.meta[b as usize].size)
                    .then_with(|| self.lower_name(a).cmp(self.lower_name(b))),
                SortField::DateModified => self.meta[a as usize]
                    .mtime_ns
                    .cmp(&self.meta[b as usize].mtime_ns)
                    .then_with(|| self.lower_name(a).cmp(self.lower_name(b))),
                SortField::Path => Ordering::Equal,
            };
            if desc { ord.reverse() } else { ord }
        };

        if let Some(limit) = options.limit {
            if limit == 0 {
                ids.clear();
                return;
            }
            if limit < ids.len() {
                ids.select_nth_unstable_by(limit, cmp);
                ids.truncate(limit);
            }
        }
        ids.sort_unstable_by(cmp);
    }
}

#[inline]
fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(AtomicOrdering::Relaxed))
}
