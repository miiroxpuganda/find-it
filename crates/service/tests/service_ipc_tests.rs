use findit_index::{SortField, SortOrder};
use findit_volumes::ipc_proto::{pipe_query, pipe_status};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn service_console_named_pipe_end_to_end() {
    let tmp = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("tmp")
        .join("svc_e2e_seed");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("Alpha")).unwrap();
    std::fs::write(tmp.join("Alpha").join("demo_report_2026.pdf"), vec![0u8; 4096]).unwrap();
    std::fs::write(tmp.join("clip.mp4"), vec![1u8; 16384]).unwrap();

    let pipe_name = format!(r"\\.\pipe\FindItTest_{}", std::process::id());
    let exe = env!("CARGO_BIN_EXE_findit_service");

    let mut child = Command::new(exe)
        .args([
            "--console",
            "--no-disk-scan",
            "--pipe",
            &pipe_name,
            "--seed-dir",
            tmp.to_str().unwrap(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn findit_service");

    // Wait up to 3s for Named Pipe to become ready.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut status = None;
    while Instant::now() < deadline {
        if let Some(st) = pipe_status(&pipe_name) {
            status = Some(st);
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }

    let st = status.expect("service pipe STATUS response");
    assert_eq!(st.alive_entries, 3); // Alpha, demo_report_2026.pdf, clip.mp4
    assert!(!st.indexing);

    let qr = pipe_query(
        &pipe_name,
        SortField::Name,
        SortOrder::Asc,
        0,
        50,
        "demo_report *.pdf",
    )
    .expect("service pipe QUERY response");
    assert_eq!(qr.total_matches, 1);
    assert_eq!(qr.rows.len(), 1);
    assert_eq!(qr.rows[0].name, "demo_report_2026.pdf");
    assert_eq!(qr.rows[0].size, 4096);

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&tmp);
}
