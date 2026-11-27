use findit_index::{FileIndex, SearchOptions, VolumeKind};
use findit_volumes::cache::{VolumeCheckpoint, load_cache, save_cache};
use findit_volumes::exfat::scan_directory_tree;
use findit_volumes::pnp::drive_mask_to_letters;
use std::collections::HashMap;
use std::path::PathBuf;

fn tmp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("tmp")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test temp dir");
    dir
}

#[test]
fn exfat_directory_scan_and_cache_roundtrip() {
    let root = tmp_dir("part4_usb_sim");
    std::fs::create_dir_all(root.join("Photos").join("2026")).unwrap();
    std::fs::create_dir_all(root.join("Music")).unwrap();
    std::fs::write(root.join("Photos").join("2026").join("sunset.jpg"), vec![0u8; 4096]).unwrap();
    std::fs::write(root.join("Music").join("track_01.flac"), vec![1u8; 8192]).unwrap();
    std::fs::write(root.join("notes.txt"), b"hello usb").unwrap();

    let mut idx = FileIndex::new();
    let summary = scan_directory_tree(
        &root,
        VolumeKind::ExFat,
        "USB_TEST",
        0xCAFE_BABE,
        &mut idx,
        None,
    )
    .expect("scan temp dir");
    assert!(!summary.cancelled);
    // Photos, 2026, Music, sunset.jpg, track_01.flac, notes.txt = 6 entries
    assert_eq!(summary.entries_indexed, 6);

    let r = idx.search("sunset *.jpg", SearchOptions::default(), None);
    assert_eq!(r.ids.len(), 1);
    assert_eq!(idx.meta_entry(r.ids[0]).unwrap().size, 4096);
    assert!(idx.full_path(r.ids[0]).ends_with(r"Photos\2026\sunset.jpg"));

    // Save to binary cache and reload.
    let cache_file = tmp_dir("part4_cache").join("findit.db");
    let mut cps = HashMap::new();
    cps.insert(
        summary.volume_id,
        VolumeCheckpoint {
            usn_journal_id: 777,
            next_usn: 123_456,
            apfs_xid: 42,
        },
    );
    save_cache(&cache_file, &idx, &cps).expect("save cache");

    let loaded = load_cache(&cache_file).expect("load cache");
    assert_eq!(loaded.index.len(), 6);
    assert_eq!(loaded.checkpoints.get(&0).unwrap().next_usn, 123_456);
    let r2 = loaded.index.search("track_01 *.flac", SearchOptions::default(), None);
    assert_eq!(r2.ids.len(), 1);
    assert_eq!(loaded.index.meta_entry(r2.ids[0]).unwrap().size, 8192);
    assert!(loaded.index.full_path(r2.ids[0]).ends_with(r"Music\track_01.flac"));

    // Corrupt one byte and verify checksum catches it cleanly.
    let mut bytes = std::fs::read(&cache_file).unwrap();
    bytes[20] ^= 0xFF;
    std::fs::write(&cache_file, &bytes).unwrap();
    assert!(load_cache(&cache_file).is_err());

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(cache_file.parent().unwrap());
}

#[test]
fn pnp_drive_mask_decoding() {
    // Bit 2 = C, Bit 4 = E, Bit 25 = Z
    let mask = (1u32 << 2) | (1u32 << 4) | (1u32 << 25);
    assert_eq!(drive_mask_to_letters(mask), vec!['C', 'E', 'Z']);
    assert!(drive_mask_to_letters(0).is_empty());
}
