//! `FindIt-Setup.exe` — Single-file self-contained installer & uninstaller for Find It.
//!
//! Uses native Win32 Service Control Manager APIs (`CreateServiceW`, `StartServiceW`,
//! `ControlService`, `DeleteService`) so `FindItService` always registers and starts
//! reliably with zero `sc.exe` quoting bugs.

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
const SERVICE_DISPLAY: &str = "Find It Indexing Service";
const SERVICE_DESC: &str = "Read-only instant file indexing service for NTFS, APFS, HFS+, and exFAT drives.";

const MB_OK: u32 = 0x0000_0000;
const MB_YESNO: u32 = 0x0000_0004;
const MB_ICONINFORMATION: u32 = 0x0000_0040;
const MB_ICONERROR: u32 = 0x0000_0010;
const MB_ICONQUESTION: u32 = 0x0000_0020;
const IDYES: i32 = 6;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const SC_MANAGER_ALL_ACCESS: u32 = 0x000F_003F;
const SERVICE_ALL_ACCESS: u32 = 0x000F_01FF;
const SERVICE_WIN32_OWN_PROCESS: u32 = 0x0000_0010;
const SERVICE_AUTO_START: u32 = 0x0000_0002;
const SERVICE_ERROR_NORMAL: u32 = 0x0000_0001;
const SERVICE_CONTROL_STOP: u32 = 0x0000_0001;
const SERVICE_CONFIG_DESCRIPTION: u32 = 1;
const SERVICE_RUNNING: u32 = 4;

#[repr(C)]
#[derive(Default)]
struct ServiceStatus {
    dw_service_type: u32,
    dw_current_state: u32,
    dw_controls_accepted: u32,
    dw_win32_exit_code: u32,
    dw_service_specific_exit_code: u32,
    dw_check_point: u32,
    dw_wait_hint: u32,
}

#[repr(C)]
struct ServiceDescriptionW {
    lp_description: *mut u16,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(hwnd: *mut c_void, text: *const u16, caption: *const u16, utype: u32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenSCManagerW(lpMachineName: *const u16, lpDatabaseName: *const u16, dwDesiredAccess: u32) -> *mut c_void;
    fn OpenServiceW(hSCManager: *mut c_void, lpServiceName: *const u16, dwDesiredAccess: u32) -> *mut c_void;
    fn CreateServiceW(
        hSCManager: *mut c_void,
        lpServiceName: *const u16,
        lpDisplayName: *const u16,
        dwDesiredAccess: u32,
        dwServiceType: u32,
        dwStartType: u32,
        dwErrorControl: u32,
        lpBinaryPathName: *const u16,
        lpLoadOrderGroup: *const u16,
        lpdwTagId: *mut u32,
        lpDependencies: *const u16,
        lpServiceStartName: *const u16,
        lpPassword: *const u16,
    ) -> *mut c_void;
    fn ChangeServiceConfigW(
        hService: *mut c_void,
        dwServiceType: u32,
        dwStartType: u32,
        dwErrorControl: u32,
        lpBinaryPathName: *const u16,
        lpLoadOrderGroup: *const u16,
        lpdwTagId: *mut u32,
        lpDependencies: *const u16,
        lpServiceStartName: *const u16,
        lpPassword: *const u16,
        lpDisplayName: *const u16,
    ) -> i32;
    fn ChangeServiceConfig2W(hService: *mut c_void, dwInfoLevel: u32, lpInfo: *const c_void) -> i32;
    fn StartServiceW(hService: *mut c_void, dwNumServiceArgs: u32, lpServiceArgVectors: *const *const u16) -> i32;
    fn ControlService(hService: *mut c_void, dwControl: u32, lpServiceStatus: *mut ServiceStatus) -> i32;
    fn QueryServiceStatus(hService: *mut c_void, lpServiceStatus: *mut ServiceStatus) -> i32;
    fn DeleteService(hService: *mut c_void) -> i32;
    fn CloseServiceHandle(hSCObject: *mut c_void) -> i32;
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

fn stop_and_optionally_delete_service(delete: bool) {
    unsafe {
        let scm = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_ALL_ACCESS);
        if scm.is_null() {
            return;
        }
        let name = wide_z(SERVICE_NAME);
        let svc = OpenServiceW(scm, name.as_ptr(), SERVICE_ALL_ACCESS);
        if !svc.is_null() {
            let mut st = ServiceStatus::default();
            ControlService(svc, SERVICE_CONTROL_STOP, &mut st);
            for _ in 0..20 {
                if QueryServiceStatus(svc, &mut st) != 0 && st.dw_current_state == 1 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            if delete {
                DeleteService(svc);
            }
            CloseServiceHandle(svc);
        }
        CloseServiceHandle(scm);
    }
}

fn stop_existing() {
    stop_and_optionally_delete_service(false);
    let _ = run_hidden("taskkill.exe", &["/F", "/IM", "FindIt.exe"]);
    let _ = run_hidden("taskkill.exe", &["/F", "/IM", "findit_service.exe"]);
    std::thread::sleep(std::time::Duration::from_millis(400));
}

fn register_and_start_service(svc_path: &Path) -> Result<(), String> {
    let bin_path = format!("\"{}\"", svc_path.display());
    let name_w = wide_z(SERVICE_NAME);
    let disp_w = wide_z(SERVICE_DISPLAY);
    let bin_w = wide_z(&bin_path);
    let mut desc_w = wide_z(SERVICE_DESC);

    unsafe {
        let scm = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_ALL_ACCESS);
        if scm.is_null() {
            return Err(format!("OpenSCManagerW failed (Win32 error {})", GetLastError()));
        }

        // Reuse existing service handle if present (clean update), otherwise create fresh.
        let mut svc = OpenServiceW(scm, name_w.as_ptr(), SERVICE_ALL_ACCESS);
        if !svc.is_null() {
            let ok = ChangeServiceConfigW(
                svc,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                bin_w.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                disp_w.as_ptr(),
            );
            if ok == 0 {
                let err = GetLastError();
                CloseServiceHandle(svc);
                CloseServiceHandle(scm);
                return Err(format!("ChangeServiceConfigW failed (Win32 error {err})"));
            }
        } else {
            svc = CreateServiceW(
                scm,
                name_w.as_ptr(),
                disp_w.as_ptr(),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                bin_w.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                ptr::null(), // LocalSystem
                ptr::null(),
            );
            if svc.is_null() {
                let err = GetLastError();
                CloseServiceHandle(scm);
                return Err(format!("CreateServiceW failed (Win32 error {err})"));
            }
        }

        let sd = ServiceDescriptionW {
            lp_description: desc_w.as_mut_ptr(),
        };
        ChangeServiceConfig2W(svc, SERVICE_CONFIG_DESCRIPTION, (&sd as *const ServiceDescriptionW).cast());

        let start_ok = StartServiceW(svc, 0, ptr::null());
        if start_ok == 0 {
            let err = GetLastError();
            // 1056 = ERROR_SERVICE_ALREADY_RUNNING
            if err != 1056 {
                CloseServiceHandle(svc);
                CloseServiceHandle(scm);
                return Err(format!("StartServiceW failed (Win32 error {err})"));
            }
        }

        // Wait up to 4s for SERVICE_RUNNING confirmation.
        let mut running = false;
        let mut st = ServiceStatus::default();
        for _ in 0..25 {
            if QueryServiceStatus(svc, &mut st) != 0 && st.dw_current_state == SERVICE_RUNNING {
                running = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }

        CloseServiceHandle(svc);
        CloseServiceHandle(scm);

        if !running {
            return Err("FindItService did not reach RUNNING state within 4 seconds.".to_string());
        }
    }
    Ok(())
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

    register_and_start_service(&svc_path)?;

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

    let uninst_key = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\FindIt";
    let uninst_cmd = format!("\"{}\" --uninstall", uninst_path.display());
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "DisplayName", "/t", "REG_SZ", "/d", "Find It — Instant File Search", "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", "0.1.0", "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "Publisher", "/t", "REG_SZ", "/d", "miiroxpuganda (Personal Use Only)", "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "InstallLocation", "/t", "REG_SZ", "/d", INSTALL_DIR, "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "UninstallString", "/t", "REG_SZ", "/d", &uninst_cmd, "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "NoModify", "/t", "REG_DWORD", "/d", "1", "/f"]);
    let _ = run_hidden("reg.exe", &["add", uninst_key, "/v", "NoRepair", "/t", "REG_DWORD", "/d", "1", "/f"]);

    let ps_cmd = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Find It.lnk'); $s.TargetPath='{}'; $s.WorkingDirectory='{}'; $s.Save()",
        app_path.display(),
        INSTALL_DIR
    );
    let _ = run_hidden("powershell.exe", &["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd]);

    let _ = Command::new(&app_path).spawn();
    Ok(())
}

fn do_uninstall() -> Result<(), String> {
    stop_existing();
    stop_and_optionally_delete_service(true);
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
            "Install Find It to C:\\Program Files\\Find It\\\n\n• Registers & starts FindItService (read-only, auto-start on boot)\n• Starts Find It in the System Tray (hotkey: Alt+Space)\n• Free for personal & non-commercial use only\n\nProceed with installation?",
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
                    "Find It and FindItService are installed and running!\n\nPress Alt+Space anytime to search all NTFS, APFS, HFS+, and USB drives.",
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
