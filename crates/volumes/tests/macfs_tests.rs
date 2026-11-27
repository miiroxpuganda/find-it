use findit_index::{EntryInput, FileIndex, NO_PARENT, SearchOptions, VolumeKind};
use findit_volumes::apfs_reader::{
    ApfsReaderMount, MacVolumeKey, parse_apfs_reader_status_json, sync_mac_mount_roots,
};
use findit_volumes::exfat::scan_directory_tree;
use std::path::PathBuf;

fn tmp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("tmp")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create target/tmp dir");
    dir
}

#[test]
fn apfs_reader_status_json_and_drive_letter_rebind() {
    let status_json = r#"{"ok":true,"service":true,"auto_mount":true,"access_denied":false,"mounts":[{"drive":"M:","label":"MacBackup","kind":"disk","detail":"Samsung T7","disk":2,"partition":2,"volume":0,"size_bytes":1000,"files":3,"pid":4242,"read_only":true}],"disks":[]}"#;
    let mounts = parse_apfs_reader_status_json(status_json);
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0].drive, "M:");
    assert_eq!(mounts[0].label, "MacBackup");
    assert_eq!(mounts[0].disk, 2);
    assert_eq!(mounts[0].partition, 2);

    let mut index = FileIndex::new();
    let vol_id = index.add_volume(VolumeKind::HfsPlus, "[MacBackup]\\", "MacBackup", 0x1234);
    let dir_id = index.insert(EntryInput {
        volume_id: vol_id,
        parent_idx: NO_PARENT,
        name: "MacVideos",
        is_dir: true,
        is_hidden: false,
        is_system: false,
        size: 0,
        mtime_ns: 0,
        native_id: 10,
    });
    let file_id = index.insert(EntryInput {
        volume_id: vol_id,
        parent_idx: dir_id,
        name: "FinalCut_Edit.mov",
        is_dir: false,
        is_hidden: false,
        is_system: false,
        size: 987_654_321,
        mtime_ns: 0,
        native_id: 12,
    });

    let key = MacVolumeKey {
        disk: Some(2),
        partition: Some(2),
        volume_index: 0,
        label: "MacBackup".to_string(),
    };
    let changed = sync_mac_mount_roots(&mut index, &[(vol_id, key)], &mounts);
    assert_eq!(changed, 1);
    assert_eq!(index.full_path(file_id), "M:\\MacVideos\\FinalCut_Edit.mov");

    let r = index.search("M: finalcut *.mov", SearchOptions::default(), None);
    assert_eq!(r.ids.len(), 1);
    assert_eq!(index.meta_entry(r.ids[0]).unwrap().size, 987_654_321);
}

#[test]
fn mounted_mac_volume_scan_and_exact_disk_mount_matching() {
    let sim_mount = tmp_dir("macfs_mounted_sim");
    std::fs::create_dir_all(sim_mount.join("Projects")).unwrap();
    std::fs::write(sim_mount.join("Projects").join("hello_apfs.rs"), vec![0u8; 2048]).unwrap();

    let mut index = FileIndex::new();
    let summary = scan_directory_tree(
        &sim_mount,
        VolumeKind::Apfs,
        "Macintosh SSD",
        0,
        &mut index,
        None,
    )
    .expect("scan simulated mount");
    assert_eq!(summary.entries_indexed, 2);

    let mounts = vec![ApfsReaderMount {
        drive: "E:".to_string(),
        label: "Macintosh SSD".to_string(),
        kind: "disk".to_string(),
        detail: "Apple SSD".to_string(),
        disk: 1,
        partition: 2,
        volume: 0,
    }];

    let mut key = MacVolumeKey {
        disk: Some(1),
        partition: Some(2),
        volume_index: 0,
        label: "DifferentLabel".to_string(),
    };
    let changed = sync_mac_mount_roots(&mut index, &[(summary.volume_id, key.clone())], &mounts);
    assert_eq!(changed, 1);

    let r = index.search("E: hello_apfs *.rs", SearchOptions::default(), None);
    assert_eq!(r.ids.len(), 1);
    assert_eq!(index.full_path(r.ids[0]), "E:\\Projects\\hello_apfs.rs");
    assert_eq!(index.meta_entry(r.ids[0]).unwrap().size, 2048);

    // Changing partition disconnects the exact match cleanly.
    key.partition = Some(3);
    let changed2 = sync_mac_mount_roots(&mut index, &[(summary.volume_id, key)], &mounts);
    assert_eq!(changed2, 1);
    assert_eq!(index.full_path(r.ids[0]), "[DifferentLabel]\\Projects\\hello_apfs.rs");

    let _ = std::fs::remove_dir_all(&sim_mount);
}
