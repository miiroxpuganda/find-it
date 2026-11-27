use findit_index::{FileIndex, SearchOptions, VolumeKind};
use findit_volumes::ntfs::{
    FILE_ATTRIBUTE_DIRECTORY, NTFS_ROOT_FRN_LOW48, USN_REASON_FILE_CREATE, USN_REASON_FILE_DELETE,
    USN_REASON_RENAME_NEW_NAME, apply_usn_events, ingest_ntfs_records, parse_usn_output_buffer,
};

/// Build a synthetic Windows `USN_RECORD_V2` byte blob for safe offline unit testing.
fn make_usn_v2_record(
    frn: u64,
    parent_frn: u64,
    usn: i64,
    filetime: u64,
    reason: u32,
    attributes: u32,
    name: &str,
) -> Vec<u8> {
    let utf16: Vec<u16> = name.encode_utf16().collect();
    let name_bytes = utf16.len() * 2;
    let raw_len = 60 + name_bytes;
    let rec_len = (raw_len + 7) & !7; // 8-byte aligned like Windows NTFS
    let mut b = vec![0u8; rec_len];
    b[0..4].copy_from_slice(&(rec_len as u32).to_le_bytes());
    b[4..6].copy_from_slice(&2u16.to_le_bytes()); // MajorVersion = 2
    b[6..8].copy_from_slice(&0u16.to_le_bytes()); // MinorVersion = 0
    b[8..16].copy_from_slice(&frn.to_le_bytes());
    b[16..24].copy_from_slice(&parent_frn.to_le_bytes());
    b[24..32].copy_from_slice(&usn.to_le_bytes());
    b[32..40].copy_from_slice(&filetime.to_le_bytes());
    b[40..44].copy_from_slice(&reason.to_le_bytes());
    b[52..56].copy_from_slice(&attributes.to_le_bytes());
    b[56..58].copy_from_slice(&(name_bytes as u16).to_le_bytes());
    b[58..60].copy_from_slice(&60u16.to_le_bytes());
    for (i, u) in utf16.iter().enumerate() {
        b[60 + i * 2..60 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
    b
}

fn make_usn_buffer(next_cursor: i64, recs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&next_cursor.to_le_bytes());
    for r in recs {
        out.extend_from_slice(r);
    }
    out
}

#[test]
fn parse_and_ingest_out_of_order_ntfs_mft_records() {
    // 2026-01-01T00:00:00Z in Windows FILETIME (11,644,473,600s + 1,767,225,600s) * 10^7
    let ft: u64 = (11_644_473_600u64 + 1_767_225_600u64) * 10_000_000u64;
    assert_eq!(
        findit_volumes::ntfs::filetime_to_unix_ns(ft),
        1_767_225_600u64 * 1_000_000_000u64
    );
    // Notice child appears BEFORE parent in the MFT buffer (real MFT order!).
    let buf = make_usn_buffer(
        999,
        &[
            make_usn_v2_record(0x0001_0000_0000_0103, 0x0002_0000_0000_0102, 10, ft, 0, 0x20, "Report_2026.pdf"),
            make_usn_v2_record(0x0005_0000_0000_0000, NTFS_ROOT_FRN_LOW48, 11, ft, 0, 0x06, "$MFT"),
            make_usn_v2_record(0x0002_0000_0000_0102, 0x0001_0000_0000_0101, 12, ft, 0, FILE_ATTRIBUTE_DIRECTORY, "Docs"),
            make_usn_v2_record(0x0001_0000_0000_0101, 0x0005_0000_0000_0005, 13, ft, 0, FILE_ATTRIBUTE_DIRECTORY, "Users"),
        ],
    );

    let (cursor, recs) = parse_usn_output_buffer(&buf).expect("parse USN buffer");
    assert_eq!(cursor, 999);
    assert_eq!(recs.len(), 4);

    let mut idx = FileIndex::new();
    let vol = idx.add_volume(VolumeKind::Ntfs, "C:\\", "Windows", 0xABCD);
    let count = ingest_ntfs_records(&mut idx, vol, &recs);
    // `$MFT` under root is filtered out, leaving Users, Docs, Report_2026.pdf.
    assert_eq!(count, 3);

    let res = idx.search("report_2026 *.pdf", SearchOptions::default(), None);
    assert_eq!(res.ids.len(), 1);
    assert_eq!(idx.full_path(res.ids[0]), "C:\\Users\\Docs\\Report_2026.pdf");
}

#[test]
fn apply_live_usn_create_rename_move_and_delete() {
    let ft: u64 = (11_644_473_600u64 + 1_767_225_600u64) * 10_000_000u64;
    let init_buf = make_usn_buffer(
        100,
        &[
            make_usn_v2_record(10, NTFS_ROOT_FRN_LOW48, 1, ft, 0, FILE_ATTRIBUTE_DIRECTORY, "Inbox"),
            make_usn_v2_record(11, NTFS_ROOT_FRN_LOW48, 2, ft, 0, FILE_ATTRIBUTE_DIRECTORY, "Archive"),
            make_usn_v2_record(20, 10, 3, ft, 0, 0x20, "draft.docx"),
        ],
    );
    let (_, init_recs) = parse_usn_output_buffer(&init_buf).unwrap();

    let mut idx = FileIndex::new();
    let vol = idx.add_volume(VolumeKind::Ntfs, "C:\\", "OS", 1);
    ingest_ntfs_records(&mut idx, vol, &init_recs);

    // Live USN stream:
    // 1. Create `new_video.mp4` in Inbox (FRN 21)
    // 2. Rename + move `draft.docx` (FRN 20) from Inbox -> Archive/final.docx
    // 3. Delete `new_video.mp4` (FRN 21)
    let live_buf = make_usn_buffer(
        250,
        &[
            make_usn_v2_record(21, 10, 110, ft, USN_REASON_FILE_CREATE, 0x20, "new_video.mp4"),
            make_usn_v2_record(20, 11, 120, ft, USN_REASON_RENAME_NEW_NAME, 0x20, "final.docx"),
            make_usn_v2_record(21, 10, 130, ft, USN_REASON_FILE_DELETE, 0x20, "new_video.mp4"),
        ],
    );
    let (next_usn, events) = parse_usn_output_buffer(&live_buf).unwrap();
    assert_eq!(next_usn, 250);
    let applied = apply_usn_events(&mut idx, vol, &events);
    assert_eq!(applied, 3);

    assert!(idx.search("draft", SearchOptions::default(), None).ids.is_empty());
    assert!(idx.search("new_video", SearchOptions::default(), None).ids.is_empty());

    let res = idx.search("final.docx", SearchOptions::default(), None);
    assert_eq!(res.ids.len(), 1);
    assert_eq!(idx.full_path(res.ids[0]), "C:\\Archive\\final.docx");
}
