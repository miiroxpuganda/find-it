//! Real measured benchmark for `findit_index` on 1,000,000 synthetic files.
//!
//! Run in release mode for honest numbers:
//!   cargo run --release --bin bench_index

use findit_index::{
    EntryInput, FileIndex, NO_PARENT, SearchOptions, SortField, SortOrder, VolumeKind,
};
use std::time::Instant;

#[cfg(windows)]
fn process_working_set_mb() -> Option<f64> {
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            ppsmem_counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    let mut pmc = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ..Default::default()
    };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) };
    if ok != 0 {
        Some(pmc.working_set_size as f64 / (1024.0 * 1024.0))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn process_working_set_mb() -> Option<f64> {
    None
}

fn main() {
    let total_files: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1_000_000);

    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    println!("=== Find It Index Benchmark ({total_files} entries, {threads} CPU threads) ===");

    let build_start = Instant::now();
    let mut index = FileIndex::with_capacity(total_files + 2_000, 24);
    let vol_c = index.add_volume(VolumeKind::Ntfs, "C:\\", "Windows", 0xAAAA);
    let vol_d = index.add_volume(VolumeKind::ExFat, "D:\\", "MediaUSB", 0xBBBB);
    let vol_e = index.add_volume(VolumeKind::Apfs, "E:\\", "MacSSD", 0xCCCC);

    let top_dirs = [
        (vol_c, "Users"),
        (vol_c, "Projects"),
        (vol_c, "Program Files"),
        (vol_d, "Videos"),
        (vol_d, "Photos"),
        (vol_e, "Work"),
        (vol_e, "Archive"),
    ];

    let mut folder_ids = Vec::with_capacity(1_000);
    for (vol, top) in top_dirs {
        let top_id = index.insert(EntryInput {
            volume_id: vol,
            parent_idx: NO_PARENT,
            name: top,
            is_dir: true,
            is_hidden: false,
            is_system: false,
            size: 0,
            mtime_ns: 1_700_000_000_000_000_000,
            native_id: 0,
        });
        folder_ids.push((vol, top_id));
        for sub in 0..100u32 {
            let sub_name = match sub % 5 {
                0 => format!("vacation_{sub:03}"),
                1 => format!("project_alpha_{sub:03}"),
                2 => format!("invoices_202{}", sub % 7),
                3 => format!("rust_crate_{sub:03}"),
                _ => format!("folder_{sub:03}"),
            };
            let sid = index.insert(EntryInput {
                volume_id: vol,
                parent_idx: top_id,
                name: &sub_name,
                is_dir: true,
                is_hidden: false,
                is_system: false,
                size: 0,
                mtime_ns: 1_700_000_000_000_000_000 + sub as u64,
                native_id: 0,
            });
            folder_ids.push((vol, sid));
        }
    }

    let prefixes = [
        "report", "invoice", "IMG", "DSC", "video_clip", "main", "lib", "config", "notes",
        "budget", "backup", "design", "presentation", "meeting", "archive", "render",
    ];
    let exts = [
        "rs", "toml", "pdf", "docx", "xlsx", "mp4", "mkv", "jpg", "png", "txt", "json", "zip",
        "dll", "exe", "md", "log",
    ];

    let mut name_buf = String::with_capacity(64);
    for i in 0..total_files {
        let (vol, parent_idx) = folder_ids[i % folder_ids.len()];
        let pref = prefixes[i % prefixes.len()];
        let ext = exts[(i / 7) % exts.len()];
        name_buf.clear();
        use std::fmt::Write;
        if i % 10_000 == 42 {
            let _ = write!(&mut name_buf, "quarterly_budget_2026_final_{i}.{ext}");
        } else {
            let _ = write!(&mut name_buf, "{pref}_{:04}_{:06}.{ext}", i % 2027, i);
        }
        index.insert(EntryInput {
            volume_id: vol,
            parent_idx,
            name: &name_buf,
            is_dir: false,
            is_hidden: false,
            is_system: false,
            size: ((i as u64 * 13_337) % 500_000_000) + 128,
            mtime_ns: 1_700_000_000_000_000_000 + (i as u64) * 1_000_000,
            native_id: 0,
        });
    }
    let build_ms = build_start.elapsed().as_secs_f64() * 1000.0;

    let stats = index.stats();
    println!(
        "Build time:      {build_ms:.2} ms ({:.0} entries/sec)",
        stats.alive_entries as f64 / (build_ms / 1000.0)
    );
    println!("Alive entries:   {}", stats.alive_entries);
    println!(
        "Index RAM (est): {:.2} MB ({:.1} bytes/entry)",
        stats.estimated_ram_bytes as f64 / (1024.0 * 1024.0),
        stats.estimated_ram_bytes as f64 / stats.alive_entries as f64
    );
    if let Some(ws) = process_working_set_mb() {
        println!("Process RAM WS:  {ws:.2} MB");
    }
    println!();
    println!(
        "{:<34} {:>10} {:>10} {:>10}",
        "Query", "Matches", "Median ms", "Min ms"
    );
    println!("{}", "-".repeat(68));

    let queries: &[(&str, SearchOptions)] = &[
        ("quarterly budget 2026 final", SearchOptions::default()),
        ("invoice_2026", SearchOptions::default()),
        ("*.mp4", SearchOptions { limit: Some(1_000), ..Default::default() }),
        ("ext:mp4;mkv", SearchOptions { limit: Some(1_000), ..Default::default() }),
        ("ext:rs;toml main", SearchOptions::default()),
        ("IMG_202?_00*.jpg", SearchOptions::default()),
        ("\\videos\\vacation *.mp4", SearchOptions::default()),
        ("E: folder:", SearchOptions::default()),
        ("zzzz_definitely_missing_999", SearchOptions::default()),
        (
            "invoice",
            SearchOptions {
                sort_field: SortField::Size,
                sort_order: SortOrder::Desc,
                limit: Some(500),
                parallel: true,
                ..Default::default()
            },
        ),
    ];

    for (q, opts) in queries {
        // Warmup 1 run
        let _ = index.search(q, *opts, None);

        let mut samples_us = Vec::with_capacity(9);
        let mut last_matches = 0usize;
        for _ in 0..9 {
            let res = index.search(q, *opts, None);
            last_matches = res.total_matches;
            samples_us.push(res.elapsed_us);
        }
        samples_us.sort_unstable();
        let median_ms = samples_us[samples_us.len() / 2] as f64 / 1000.0;
        let min_ms = samples_us[0] as f64 / 1000.0;
        println!("{q:<34} {last_matches:>10} {median_ms:>10.3} {min_ms:>10.3}");
    }
}
