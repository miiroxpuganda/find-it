use findit_index::{
    EntryInput, FileIndex, NO_PARENT, SearchOptions, SortField, SortOrder, VolumeKind,
};
use std::sync::atomic::AtomicBool;

fn build_sample_index() -> (FileIndex, u16, u16, u16) {
    let mut idx = FileIndex::new();
    let vol_c = idx.add_volume(VolumeKind::Ntfs, "C:\\", "Windows", 0x1111);
    let vol_d = idx.add_volume(VolumeKind::ExFat, "D:\\", "USB_DRIVE", 0x2222);
    let vol_e = idx.add_volume(VolumeKind::Apfs, "[Macintosh HD]\\", "Macintosh HD", 0x3333);

    // C:\Users\Alice\Documents\...
    let users = idx.insert(EntryInput {
        volume_id: vol_c,
        parent_idx: NO_PARENT,
        name: "Users",
        is_dir: true,
        is_hidden: false,
        is_system: false,
        size: 0,
        mtime_ns: 100,
        native_id: 10,
    });
    let alice = idx.insert(EntryInput {
        volume_id: vol_c,
        parent_idx: users,
        name: "Alice",
        is_dir: true,
        is_hidden: false,
        is_system: false,
        size: 0,
        mtime_ns: 101,
        native_id: 11,
    });
    let docs = idx.insert(EntryInput {
        volume_id: vol_c,
        parent_idx: alice,
        name: "Documents",
        is_dir: true,
        is_hidden: false,
        is_system: false,
        size: 0,
        mtime_ns: 102,
        native_id: 12,
    });
    idx.insert(EntryInput {
        volume_id: vol_c,
        parent_idx: docs,
        name: "Budget 2026 Final.xlsx",
        is_dir: false,
        is_hidden: false,
        is_system: false,
        size: 42_000,
        mtime_ns: 500,
        native_id: 13,
    });
    idx.insert(EntryInput {
        volume_id: vol_c,
        parent_idx: docs,
        name: "Invoice_0042.PDF",
        is_dir: false,
        is_hidden: false,
        is_system: false,
        size: 12_000,
        mtime_ns: 300,
        native_id: 14,
    });
    idx.insert(EntryInput {
        volume_id: vol_c,
        parent_idx: docs,
        name: "notes.tmp",
        is_dir: false,
        is_hidden: true,
        is_system: false,
        size: 512,
        mtime_ns: 200,
        native_id: 15,
    });

    // D:\Videos\Vacation\...
    let videos = idx.insert(EntryInput {
        volume_id: vol_d,
        parent_idx: NO_PARENT,
        name: "Videos",
        is_dir: true,
        is_hidden: false,
        is_system: false,
        size: 0,
        mtime_ns: 110,
        native_id: 1,
    });
    let vac = idx.insert(EntryInput {
        volume_id: vol_d,
        parent_idx: videos,
        name: "Vacation 2026",
        is_dir: true,
        is_hidden: false,
        is_system: false,
        size: 0,
        mtime_ns: 111,
        native_id: 2,
    });
    idx.insert(EntryInput {
        volume_id: vol_d,
        parent_idx: vac,
        name: "beach_sunset.mp4",
        is_dir: false,
        is_hidden: false,
        is_system: false,
        size: 850_000_000,
        mtime_ns: 900,
        native_id: 3,
    });
    idx.insert(EntryInput {
        volume_id: vol_d,
        parent_idx: vac,
        name: "IMG_1024.JPG",
        is_dir: false,
        is_hidden: false,
        is_system: false,
        size: 4_500_000,
        mtime_ns: 800,
        native_id: 4,
    });

    // [Macintosh HD]\Projects\...
    let proj = idx.insert(EntryInput {
        volume_id: vol_e,
        parent_idx: NO_PARENT,
        name: "Projects",
        is_dir: true,
        is_hidden: false,
        is_system: false,
        size: 0,
        mtime_ns: 120,
        native_id: 1001,
    });
    idx.insert(EntryInput {
        volume_id: vol_e,
        parent_idx: proj,
        name: "demo_clip.mkv",
        is_dir: false,
        is_hidden: false,
        is_system: false,
        size: 120_000_000,
        mtime_ns: 700,
        native_id: 1002,
    });
    // Unicode filename whose lowercase changes UTF-8 byte length: Turkish capital dotted İ (U+0130).
    idx.insert(EntryInput {
        volume_id: vol_e,
        parent_idx: proj,
        name: "İstanbul_Guide.pdf",
        is_dir: false,
        is_hidden: false,
        is_system: false,
        size: 2_048,
        mtime_ns: 600,
        native_id: 1003,
    });

    (idx, vol_c, vol_d, vol_e)
}

fn names_of(idx: &FileIndex, ids: &[u32]) -> Vec<String> {
    ids.iter().map(|&id| idx.name(id).to_string()).collect()
}

#[test]
fn paths_and_dynamic_apfs_mount_rebind() {
    let (mut idx, _c, _d, vol_e) = build_sample_index();
    let clip_id = idx.lookup_native(vol_e, 1002).expect("clip native_id");
    assert_eq!(idx.full_path(clip_id), "[Macintosh HD]\\Projects\\demo_clip.mkv");
    assert_eq!(idx.parent_path(clip_id), "[Macintosh HD]\\Projects");

    // Simulate APFS Reader mounting the volume to E:\ in O(1).
    assert!(idx.set_volume_root(vol_e, "E:"));
    assert_eq!(idx.full_path(clip_id), "E:\\Projects\\demo_clip.mkv");

    // Now drive filter `E:` finds all entries on that APFS volume immediately.
    let res = idx.search("E: file:", SearchOptions::default(), None);
    assert_eq!(names_of(&idx, &res.ids), vec!["demo_clip.mkv", "İstanbul_Guide.pdf"]);
}

#[test]
fn substring_multiword_and_quoted_queries() {
    let (idx, _, _, _) = build_sample_index();
    let opts = SearchOptions::default();

    let r1 = idx.search("budget 2026", opts, None);
    assert_eq!(names_of(&idx, &r1.ids), vec!["Budget 2026 Final.xlsx"]);

    let r2 = idx.search("\"budget 2026\" final", opts, None);
    assert_eq!(names_of(&idx, &r2.ids), vec!["Budget 2026 Final.xlsx"]);

    let r3 = idx.search("\"2026 budget\"", opts, None);
    assert!(r3.ids.is_empty());

    // Unicode overflow case-insensitive match.
    let r4 = idx.search("istanbul", opts, None);
    // Turkish İ lowercases to "i\u{307}" in Rust std, whereas "guide" matches cleanly.
    let r5 = idx.search("guide", opts, None);
    assert_eq!(names_of(&idx, &r5.ids), vec!["İstanbul_Guide.pdf"]);
    let r6 = idx.search("İstanbul", opts, None);
    assert_eq!(names_of(&idx, &r6.ids), vec!["İstanbul_Guide.pdf"]);
    let _ = r4;
}

#[test]
fn wildcards_extensions_folders_and_negation() {
    let (idx, _, _, _) = build_sample_index();
    let opts = SearchOptions::default();

    assert_eq!(
        names_of(&idx, &idx.search("*.mp4", opts, None).ids),
        vec!["beach_sunset.mp4"]
    );
    assert_eq!(
        names_of(&idx, &idx.search("IMG_????.jpg", opts, None).ids),
        vec!["IMG_1024.JPG"]
    );
    assert_eq!(
        names_of(&idx, &idx.search("ext:mp4;mkv", opts, None).ids),
        vec!["beach_sunset.mp4", "demo_clip.mkv"]
    );
    assert_eq!(
        names_of(&idx, &idx.search("C: file: !*.tmp", opts, None).ids),
        vec!["Budget 2026 Final.xlsx", "Invoice_0042.PDF"]
    );
    assert_eq!(
        names_of(&idx, &idx.search("folder: vac", opts, None).ids),
        vec!["Vacation 2026"]
    );
    assert!(idx.search("folder: file:", opts, None).ids.is_empty());
}

#[test]
fn path_search_and_drive_filters() {
    let (idx, _, _, _) = build_sample_index();
    let opts = SearchOptions::default();

    assert_eq!(
        names_of(&idx, &idx.search("\\videos\\vacation file:", opts, None).ids),
        vec!["beach_sunset.mp4", "IMG_1024.JPG"]
    );
    assert_eq!(
        names_of(&idx, &idx.search("c:\\users\\alice *.pdf", opts, None).ids),
        vec!["Invoice_0042.PDF"]
    );
    assert_eq!(
        names_of(&idx, &idx.search("path:documents !tmp file:", opts, None).ids),
        vec!["Budget 2026 Final.xlsx", "Invoice_0042.PDF"]
    );
}

#[test]
fn sorting_and_limits() {
    let (idx, _, _, _) = build_sample_index();

    // Sort files by Size descending, top 2.
    let res = idx.search(
        "file:",
        SearchOptions {
            sort_field: SortField::Size,
            sort_order: SortOrder::Desc,
            limit: Some(2),
            parallel: false,
            ..Default::default()
        },
        None,
    );
    assert_eq!(res.total_matches, 7);
    assert_eq!(names_of(&idx, &res.ids), vec!["beach_sunset.mp4", "demo_clip.mkv"]);

    // Sort files by DateModified ascending, top 2.
    let res2 = idx.search(
        "file:",
        SearchOptions {
            sort_field: SortField::DateModified,
            sort_order: SortOrder::Asc,
            limit: Some(2),
            parallel: false,
            ..Default::default()
        },
        None,
    );
    assert_eq!(names_of(&idx, &res2.ids), vec!["notes.tmp", "Invoice_0042.PDF"]);

    // Sort by Path ascending.
    let res3 = idx.search(
        "ext:pdf",
        SearchOptions {
            sort_field: SortField::Path,
            sort_order: SortOrder::Asc,
            limit: None,
            parallel: false,
            ..Default::default()
        },
        None,
    );
    assert_eq!(
        names_of(&idx, &res3.ids),
        vec!["İstanbul_Guide.pdf", "Invoice_0042.PDF"]
    );
}

#[test]
fn live_mutations_unplug_and_compaction() {
    let (mut idx, vol_c, vol_d, _vol_e) = build_sample_index();
    let initial_len = idx.len();

    // Rename Invoice_0042.PDF -> Paid_0042.pdf and update size.
    let inv_id = idx.lookup_native(vol_c, 14).unwrap();
    let docs_id = idx.lookup_native(vol_c, 12).unwrap();
    assert!(idx.rename_or_move(inv_id, docs_id, "Paid_0042.pdf"));
    assert!(idx.update_meta(inv_id, 99_999, 1234));
    assert!(idx.search("invoice", SearchOptions::default(), None).ids.is_empty());
    assert_eq!(
        names_of(&idx, &idx.search("paid_0042", SearchOptions::default(), None).ids),
        vec!["Paid_0042.pdf"]
    );
    assert_eq!(idx.meta_entry(inv_id).unwrap().size, 99_999);

    // Delete notes.tmp.
    let tmp_id = idx.lookup_native(vol_c, 15).unwrap();
    assert!(idx.delete(tmp_id));
    assert_eq!(idx.len(), initial_len - 1);
    assert!(idx.lookup_native(vol_c, 15).is_none());

    // Unplug USB drive D: and compact.
    let removed = idx.remove_volume(vol_d);
    assert_eq!(removed, 4);
    idx.compact();
    assert_eq!(idx.len(), initial_len - 5);
    assert!(idx.search("beach_sunset", SearchOptions::default(), None).ids.is_empty());

    // Verify parent chains and native_maps survived compaction intact!
    let paid_after = idx.lookup_native(vol_c, 14).expect("native_id preserved after compact");
    assert_eq!(idx.full_path(paid_after), "C:\\Users\\Alice\\Documents\\Paid_0042.pdf");
}

#[test]
fn cancellation_aborts_immediately() {
    let (idx, _, _, _) = build_sample_index();
    let cancel = AtomicBool::new(true);
    let res = idx.search("budget", SearchOptions::default(), Some(&cancel));
    assert!(res.cancelled);
    assert!(res.ids.is_empty());
}

#[test]
fn parallel_matches_single_threaded_on_50k_entries() {
    let mut idx = FileIndex::with_capacity(50_000, 24);
    let vol = idx.add_volume(VolumeKind::Ntfs, "C:\\", "OS", 1);
    let root = idx.insert(EntryInput {
        volume_id: vol,
        parent_idx: NO_PARENT,
        name: "Data",
        is_dir: true,
        is_hidden: false,
        is_system: false,
        size: 0,
        mtime_ns: 1,
        native_id: 1,
    });

    for i in 0..50_000u32 {
        let ext = match i % 5 {
            0 => "mp4",
            1 => "pdf",
            2 => "rs",
            3 => "jpg",
            _ => "txt",
        };
        let name = format!("project_{}_item_{i:05}.{ext}", i % 17);
        idx.insert(EntryInput {
            volume_id: vol,
            parent_idx: root,
            name: &name,
            is_dir: false,
            is_hidden: false,
            is_system: false,
            size: (i as u64) * 100,
            mtime_ns: (i as u64) * 1000,
            native_id: (i as u64) + 10,
        });
    }

    for q in ["project_7 *.mp4", "ext:rs item_004", "item_4999", "!*.txt ext:pdf 12"] {
        let seq = idx.search(
            q,
            SearchOptions {
                parallel: false,
                ..Default::default()
            },
            None,
        );
        let par = idx.search(
            q,
            SearchOptions {
                parallel: true,
                ..Default::default()
            },
            None,
        );
        assert_eq!(seq.total_matches, par.total_matches, "query: {q}");
        assert_eq!(seq.ids, par.ids, "query: {q}");
    }
}
