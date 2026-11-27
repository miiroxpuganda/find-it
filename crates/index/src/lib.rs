//! `findit_index` — Ultra-fast, low-RAM in-memory filename index and query engine.
//!
//! Design goals:
//! - Zero external crates (pure Rust `std`), zero disk I/O during search.
//! - Structure-of-Arrays (SoA) hot/cold split:
//!   - `char_masks: Vec<u32>` (4 bytes/entry, L3-cache resident pre-filter)
//!   - `hot: Vec<HotEntry>` (16 bytes/entry, 4 entries per 64-byte cache line)
//!   - `meta: Vec<EntryMeta>` (24 bytes/entry, touched only for size/date/USN updates)
//!   - Contiguous `name_arena` + lockstep `lower_arena` UTF-8 buffers.
//! - Full paths are reconstructed on demand from `parent_idx` chains instead of
//!   storing repeated directory prefixes in RAM.

pub mod query;
pub mod search;
pub mod store;

pub use query::{CompiledQuery, PathMatcher, QueryTerm, TermMatcher};
pub use search::{SearchOptions, SearchResult, SortField, SortOrder};
pub use store::{
    EntryFlags, EntryInput, EntryMeta, EntryView, FileIndex, HotEntry, IndexStats, NO_PARENT,
    VolumeInfo, VolumeKind, char_mask_bytes,
};
