//! `findit_service.exe` — Background `LocalSystem` indexing service for Find It.
//!
//! Modes:
//! - Default (started by Windows SCM): runs `FindItService` with NTFS MFT + USN
//!   watcher, direct APFS/HFS+ B-tree indexer, exFAT scanner, PnP watcher, and
//!   Named Pipe IPC (`\\.\pipe\FindItService`).
//! - `--console [--no-disk-scan] [--pipe <name>] [--seed-dir <path>]`:
//!   interactive console mode for development and safe offline testing.

mod engine;
mod ipc;
mod winservice;

use engine::{IndexEngine, default_cache_path};
use findit_volumes::ipc_proto::FINDIT_PIPE_NAME;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

static CONSOLE_STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static CONSOLE_PIPE: OnceLock<String> = OnceLock::new();

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleCtrlHandler(
        handler: Option<unsafe extern "system" fn(u32) -> i32>,
        add: i32,
    ) -> i32;
}

unsafe extern "system" fn console_ctrl_handler(_ev: u32) -> i32 {
    if let Some(flag) = CONSOLE_STOP.get() {
        flag.store(true, Ordering::SeqCst);
    }
    if let Some(pipe) = CONSOLE_PIPE.get() {
        ipc::wake_ipc_server(pipe);
    }
    1
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Find It Background Service (Personal/Non-Commercial Use Only — PolyForm-Noncommercial-1.0.0)");
        println!("  (no args)                                 run as Windows Service ({})", winservice::SERVICE_NAME);
        println!("  --console [--no-disk-scan] [--pipe NAME]  run interactively");
        println!("            [--seed-dir DIR]");
        return std::process::ExitCode::SUCCESS;
    }

    if args.iter().any(|a| a == "--console") {
        let allow_disk_scan = !args.iter().any(|a| a == "--no-disk-scan");
        let pipe_name = arg_value(&args, "--pipe").unwrap_or_else(|| FINDIT_PIPE_NAME.to_string());
        let seed_dir = arg_value(&args, "--seed-dir").map(PathBuf::from);

        unsafe {
            SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
        }

        let engine = IndexEngine::new(allow_disk_scan, false, default_cache_path());
        if let Some(dir) = seed_dir {
            match engine.seed_directory(&dir) {
                Ok(n) => println!("Seeded {n} entries from {}", dir.display()),
                Err(e) => eprintln!("seed error: {e}"),
            }
        }
        engine.start_background();

        let stop = Arc::new(AtomicBool::new(false));
        let _ = CONSOLE_STOP.set(stop.clone());
        let _ = CONSOLE_PIPE.set(pipe_name.clone());

        println!("FindItService console listening on {pipe_name} (disk_scan={allow_disk_scan})");
        ipc::run_ipc_server(&pipe_name, engine.clone(), stop);
        engine.shutdown();
        println!("FindItService stopped cleanly.");
        return std::process::ExitCode::SUCCESS;
    }

    match winservice::run_as_windows_service() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::from(1)
        }
    }
}
