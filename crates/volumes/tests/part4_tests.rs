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

#[test]
fn settings_roundtrip_and_drive_classification() {
    use findit_volumes::drives::classify_fs_name;
    use findit_volumes::exfat::{commit_detached_scan, scan_directory_tree_detached};
    use findit_volumes::settings::{AppSettings, DoubleClickAction, HotkeyPreset, ThemeMode};

    assert_eq!(classify_fs_name("NTFS"), VolumeKind::Ntfs);
    assert_eq!(classify_fs_name("exFAT"), VolumeKind::ExFat);
    assert_eq!(classify_fs_name("APFS"), VolumeKind::Apfs);
    assert_eq!(classify_fs_name("HFS+"), VolumeKind::HfsPlus);
    assert_eq!(classify_fs_name("FAT32"), VolumeKind::Fat32);

    let cfg_path = tmp_dir("settings_test").join("settings.ini");
    let mut s = AppSettings::default();
    s.theme = ThemeMode::Dark;
    s.hotkey = HotkeyPreset::CtrlShiftF;
    s.font_size = 16;
    s.match_path = true;
    s.case_sensitive = true;
    s.show_hidden = true;
    s.double_click_action = DoubleClickAction::OpenFolder;
    s.set_drive_enabled('G', false);
    s.set_excluded_folders_from_str("node_modules; .git; target");
    s.save_to(&cfg_path).expect("save settings");

    let loaded = AppSettings::load_from(&cfg_path).expect("load settings");
    assert_eq!(loaded.theme, ThemeMode::Dark);
    assert_eq!(loaded.hotkey, HotkeyPreset::CtrlShiftF);
    assert_eq!(loaded.font_size, 16);
    assert!(loaded.match_path);
    assert!(loaded.case_sensitive);
    assert!(loaded.show_hidden);
    assert_eq!(loaded.double_click_action, DoubleClickAction::OpenFolder);
    assert!(!loaded.is_drive_enabled('G'));
    assert!(loaded.is_drive_enabled('E'));
    assert!(loaded.is_folder_excluded("node_modules"));

    // Verify detached parallel scan respects excluded_folders!
    let sim = tmp_dir("excl_scan_test");
    std::fs::create_dir_all(sim.join("node_modules")).unwrap();
    std::fs::write(sim.join("node_modules").join("secret.js"), b"skip").unwrap();
    std::fs::create_dir_all(sim.join("src")).unwrap();
    std::fs::write(sim.join("src").join("main.rs"), b"keep").unwrap();

    let detached = scan_directory_tree_detached(
        &sim,
        VolumeKind::Apfs,
        "Music Library",
        123,
        &loaded.excluded_folders,
        None,
    );
    let mut idx = FileIndex::new();
    let sum = commit_detached_scan(&mut idx, &detached);
    assert_eq!(sum.entries_indexed, 2); // src + main.rs (node_modules skipped!)
    assert!(idx.search("secret.js", SearchOptions::default(), None).ids.is_empty());
    assert_eq!(idx.search("main.rs", SearchOptions::default(), None).ids.len(), 1);

    let _ = std::fs::remove_dir_all(cfg_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&sim);
}
