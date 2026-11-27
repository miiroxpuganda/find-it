//! Native Win32 Service Control Manager (SCM) lifecycle for `FindItService`.

use crate::engine::{IndexEngine, default_cache_path};
use crate::ipc::{run_ipc_server, wake_ipc_server};
use findit_volumes::ipc_proto::FINDIT_PIPE_NAME;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

pub const SERVICE_NAME: &str = "FindItService";

const SERVICE_WIN32_OWN_PROCESS: u32 = 0x0000_0010;
const SERVICE_START_PENDING: u32 = 0x0000_0002;
const SERVICE_STOP_PENDING: u32 = 0x0000_0003;
const SERVICE_RUNNING: u32 = 0x0000_0004;
const SERVICE_STOPPED: u32 = 0x0000_0001;
const SERVICE_ACCEPT_STOP: u32 = 0x0000_0001;
const SERVICE_ACCEPT_SHUTDOWN: u32 = 0x0000_0004;

const SERVICE_CONTROL_STOP: u32 = 0x0000_0001;
const SERVICE_CONTROL_SHUTDOWN: u32 = 0x0000_0005;

#[repr(C)]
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
struct ServiceTableEntryW {
    lp_service_name: *mut u16,
    lp_service_proc: Option<unsafe extern "system" fn(u32, *mut *mut u16)>,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn StartServiceCtrlDispatcherW(lpServiceStartTable: *const ServiceTableEntryW) -> i32;
    fn RegisterServiceCtrlHandlerExW(
        lpServiceName: *const u16,
        lpHandlerProc: unsafe extern "system" fn(u32, u32, *mut c_void, *mut c_void) -> u32,
        lpContext: *mut c_void,
    ) -> *mut c_void;
    fn SetServiceStatus(hServiceStatus: *mut c_void, lpServiceStatus: *mut ServiceStatus) -> i32;
}

static SVC_STATUS_HANDLE: AtomicUsize = AtomicUsize::new(0);
static SVC_STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();

fn set_state(state: u32, wait_hint: u32) {
    let h = SVC_STATUS_HANDLE.load(Ordering::SeqCst) as *mut c_void;
    if h.is_null() {
        return;
    }
    let mut ss = ServiceStatus {
        dw_service_type: SERVICE_WIN32_OWN_PROCESS,
        dw_current_state: state,
        dw_controls_accepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dw_win32_exit_code: 0,
        dw_service_specific_exit_code: 0,
        dw_check_point: 0,
        dw_wait_hint: wait_hint,
    };
    unsafe {
        SetServiceStatus(h, &mut ss);
    }
}

unsafe extern "system" fn ctrl_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            set_state(SERVICE_STOP_PENDING, 5000);
            if let Some(flag) = SVC_STOP.get() {
                flag.store(true, Ordering::SeqCst);
            }
            wake_ipc_server(FINDIT_PIPE_NAME);
            0
        }
        _ => 0,
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let name_w: Vec<u16> = SERVICE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let h = unsafe { RegisterServiceCtrlHandlerExW(name_w.as_ptr(), ctrl_handler, ptr::null_mut()) };
    if h.is_null() {
        return;
    }
    SVC_STATUS_HANDLE.store(h as usize, Ordering::SeqCst);
    set_state(SERVICE_START_PENDING, 3000);

    let engine = IndexEngine::new(true, true, default_cache_path());
    engine.start_background();

    let stop = Arc::new(AtomicBool::new(false));
    let _ = SVC_STOP.set(stop.clone());

    set_state(SERVICE_RUNNING, 0);
    run_ipc_server(FINDIT_PIPE_NAME, engine.clone(), stop);
    engine.shutdown();
    set_state(SERVICE_STOPPED, 0);
}

pub fn run_as_windows_service() -> Result<(), String> {
    let mut name_w: Vec<u16> = SERVICE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let table = [
        ServiceTableEntryW {
            lp_service_name: name_w.as_mut_ptr(),
            lp_service_proc: Some(service_main),
        },
        ServiceTableEntryW {
            lp_service_name: ptr::null_mut(),
            lp_service_proc: None,
        },
    ];
    let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if ok == 0 {
        Err("StartServiceCtrlDispatcherW failed (run with --console for interactive mode)".to_string())
    } else {
        Ok(())
    }
}
