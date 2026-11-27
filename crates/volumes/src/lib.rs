//! `findit_volumes` — Strictly read-only volume indexers for Find It.
//!
//! Every disk and volume handle is opened with `GENERIC_READ` only.
//! Zero write, repair, or formatting code exists anywhere in this crate.

pub mod apfs_reader;
pub mod cache;
pub mod drives;
pub mod exfat;
pub mod ipc_proto;
pub mod macfs;
pub mod ntfs;
pub mod pnp;
pub mod settings;
