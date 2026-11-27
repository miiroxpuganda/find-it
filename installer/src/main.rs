//! `FindIt-Setup.exe` — Single-file self-contained installer & uninstaller for Find It.
//!
//! Embeds static-CRT `FindIt.exe`, `findit_service.exe`, and `LICENSE`.
//! - Install: copies to `C:\Program Files\Find It\`, registers & starts `FindItService`
//!   (`LocalSystem`, auto-start on boot), adds login tray startup (`FindIt.exe --minimized`),
//!   and registers Add/Remove Programs uninstall entry.
//! - Uninstall (`--uninstall`): stops & removes service, removes startup/uninstall keys,
//!   and removes installed files cleanly.

#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;

const EMBED_APP: &[u8] = include_bytes!("../../target/release/FindIt.exe");
const EMBED_SERVICE: &[u8] = include_bytes!("../../target/release/findit_service.exe");
const EMBED_LICENSE: &[u8] = include_bytes!("../../LICENSE");

const INSTALL_DIR: &str = r"C:\Program Files\Find It";
const SERVICE_NAME: &str = "FindItService";

const MB_OK: u32 = 0x0000_0000;
const MB_YESNO: u32 = 0x0000_0004;
const MB_ICONINFORMATION: u32 = 0x0000_0040;
const MB_ICONERROR: u32 = 0x0000_0010;
const MB_ICONQUESTION: u32 = 0x0000_0020;
const IDYES: i32 = 6;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(hwnd: *mut c_void, text: *const u16, caption: *const u16, utype: u32) -> i32;
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn msgbox(title: &str, body: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(ptr::null_mut(), wide_z(body).as_ptr(), wide_z(title).as_ptr(), flags) }
}

fn run_hidden(exe: &str, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

fn stop_existing() {
    let _ = run_hidden("sc.exe", &["stop", SERVICE_NAME]);
    let _ = run_hidden("taskkill.exe", &["/F", "/IM", "FindIt.exe"]);
    let _ = run_hidden("taskkill.exe", &["/F", "/IM", "findit_service.exe"]);
    std::thread::sleep(std::time::Duration::from_millis(500));
}

fn do_install() -> Result<(), String> {
    stop_existing();
    let dir = Path::new(INSTALL_DIR);
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;

    let app_path = dir.join("FindIt.exe");
    let svc_path = dir.join("findit_service.exe");
    let lic_path = dir.join("LICENSE.txt");
    let uninst_path = dir.join("FindIt-Uninstall.exe");

    std::fs::write(&app_path, EMBED_APP)
        .map_err(|e| format!("Failed to write {}: {e}", app_path.display()))?;
    std::fs::write(&svc_path, EMBED_SERVICE)
        .map_err(|e| format!("Failed to write {}: {e}", svc_path.display()))?;
    std::fs::write(&lic_path, EMBED_LICENSE)
        .map_err(|e| format!("Failed to write {}: {e}", lic_path.display()))?;

    if let Ok(self_exe) = std::env::current_exe() {
        let _ = std::fs::copy(&self_exe, &uninst_path);
    }

    // Register & start LocalSystem Windows Service (auto-start on boot, zero UAC popups).
    let _ = run_hidden("sc.exe", &["delete", SERVICE_NAME]);
    std::thread::sleep(std::time::Duration::from_millis(250));
    let binpath_arg = format!("binPath= \"{}\"", svc_path.display());
    if !run_hidden(
        "sc.exe",
        &[
            "create",
            SERVICE_NAME,
            &binpath_arg,
            "start=",
            "auto",
            "DisplayName=",
            "Find It Indexing Service",
        ],
    ) {
        return Err("Failed to register FindItService with Windows SCM.".to_string());
    }
    let _ = run_hidden(
        "sc.exe",
        &[
            "description",
            SERVICE_NAME,
            "Read-only instant file indexing service for NTFS, APFS, HFS+, and exFAT drives.",
        ],
    );
    let _ = run_hidden("sc.exe", &["start", SERVICE_NAME]);

    // Auto-start tray app on user login (`--minimized`).
    let run_val = format!("\"{}\" --minimized", app_path.display());
    let _ = run_hidden(
        "reg.exe",
        &[
            "add",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "FindIt",
            "/t",
            "REG_SZ",
            "/d",
            &run_val,
            "/f",
        ],
    );

    // Add/Remove Programs uninstall registration.
    let uninst_key = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\FindIt";
    let uninst_cmd = format!("\"{}\" --uninstall", uninst_path.display());
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "DisplayName", "/t", "REG_SZ", "/d", "Find It — Instant File Search", "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", "0.1.0", "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "Publisher", "/t", "REG_SZ", "/d", "miiroxpuganda (Personal Use Only)", "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "InstallLocation", "/t", "REG_SZ", "/d", INSTALL_DIR, "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "UninstallString", "/t", "REG_SZ", "/d", &uninst_cmd, "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "NoModify", "/t", "REG_DWORD", "/d", "1", "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "NoRepair", "/t", "REG_DWORD", "/d", "1", "/f"]);

    // Create Start Menu shortcut via PowerShell WScript.Shell COM.
    let ps_cmd = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Find It.lnk'); $s.TargetPath='{}'; $s.WorkingDirectory='{}'; $s.Save()",
        app_path.display(),
        INSTALL_DIR
    );
    let _ = run_hidden("powershell.exe", &["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd]);

    // Launch FindIt.exe immediately.
    let _ = Command::new(&app_path).spawn();
    Ok(())
}

fn do_uninstall() -> Result<(), String> {
    stop_existing();
    let _ = run_hidden("sc.exe", &["delete", SERVICE_NAME]);
    let _ = run_hidden(
        "reg.exe",
        &[
            "delete",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "FindIt",
            "/f",
        ],
    );
    let _ = run_hidden(
        "reg.exe",
        &[
            "delete",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\FindIt",
            "/f",
        ],
    );
    let _ = std::fs::remove_file(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Find It.lnk");

    let dir = PathBuf::from(INSTALL_DIR);
    for name in ["FindIt.exe", "findit_service.exe", "LICENSE.txt"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let _ = std::fs::remove_dir_all(r"C:\ProgramData\FindIt");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let quiet = args.iter().any(|a| a == "--silent" || a == "/S");
    let uninstall = args.iter().any(|a| a == "--uninstall");

    if uninstall {
        if !quiet
            && msgbox(
                "Uninstall Find It",
                "Remove Find It and stop FindItService?",
                MB_YESNO | MB_ICONQUESTION,
            ) != IDYES
        {
            return;
        }
        match do_uninstall() {
            Ok(()) => {
                if !quiet {
                    msgbox(
                        "Find It Uninstalled",
                        "Find It and FindItService have been removed cleanly.",
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
            }
            Err(e) => {
                if !quiet {
                    msgbox("Uninstall Error", &e, MB_OK | MB_ICONERROR);
                }
            }
        }
        return;
    }

    if !quiet
        && msgbox(
            "Install Find It",
            "Install Find It to C:\\Program Files\\Find It\\\n\n• Registers FindItService (read-only, auto-start on boot)\n• Starts Find It in the System Tray (hotkey: Alt+Space)\n• Free for personal & non-commercial use only\n\nProceed with installation?",
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES
    {
        return;
    }

    match do_install() {
        Ok(()) => {
            if !quiet {
                msgbox(
                    "Find It Installed",
                    "Find It is installed and running!\n\nPress Alt+Space anytime to search all NTFS, APFS, HFS+, and USB drives.",
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        }
        Err(e) => {
            if !quiet {
                msgbox("Install Error", &e, MB_OK | MB_ICONERROR);
            }
        }
    }
}
