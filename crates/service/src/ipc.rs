//! Local Named Pipe IPC server (`\\.\pipe\FindItService`).
//!
//! Blocks inside kernel `ConnectNamedPipe` -> 0.0% idle CPU, 0 bytes idle disk.
//! Uses SDDL `D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)` so unprivileged `FindIt.exe`
//! queries `LocalSystem` `FindItService` with zero UAC popups.

use crate::engine::IndexEngine;
use findit_volumes::ipc_proto::{
    encode_drives_response, encode_query_response, encode_status_response, sort_field_from_str,
    sort_order_from_str, unescape_field,
};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
const PIPE_WAIT: u32 = 0x0000_0000;
const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
const PIPE_UNLIMITED_INSTANCES: u32 = 255;
const INVALID_HANDLE_VALUE: isize = -1;
const ERROR_PIPE_CONNECTED: u32 = 535;
const SDDL_REVISION_1: u32 = 1;

#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: i32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(
        lpName: *const u16,
        dwOpenMode: u32,
        dwPipeMode: u32,
        nMaxInstances: u32,
        nOutBufferSize: u32,
        nInBufferSize: u32,
        nDefaultTimeOut: u32,
        lpSecurityAttributes: *mut SecurityAttributes,
    ) -> *mut c_void;
    fn ConnectNamedPipe(hNamedPipe: *mut c_void, lpOverlapped: *mut c_void) -> i32;
    fn DisconnectNamedPipe(hNamedPipe: *mut c_void) -> i32;
    fn ReadFile(
        hFile: *mut c_void,
        lpBuffer: *mut c_void,
        nNumberOfBytesToRead: u32,
        lpNumberOfBytesRead: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
    fn WriteFile(
        hFile: *mut c_void,
        lpBuffer: *const c_void,
        nNumberOfBytesToWrite: u32,
        lpNumberOfBytesWritten: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
    fn FlushFileBuffers(hFile: *mut c_void) -> i32;
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn LocalFree(hMem: *mut c_void) -> *mut c_void;
    fn GetLastError() -> u32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        StringSecurityDescriptor: *const u16,
        StringSDRevision: u32,
        SecurityDescriptor: *mut *mut c_void,
        SecurityDescriptorSize: *mut u32,
    ) -> i32;
}

pub fn run_ipc_server(pipe_name: &str, engine: Arc<IndexEngine>, stop: Arc<AtomicBool>) {
    let pipe_w: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
    // Allow LocalSystem, Admins, Owner (for non-admin --console testing), and Authenticated Users (GRGW).
    let sddl_w: Vec<u16> = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;GRGW;;;AU)"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let mut sd: *mut c_void = ptr::null_mut();
    let sd_ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_w.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            ptr::null_mut(),
        )
    } != 0;

    while !stop.load(Ordering::SeqCst) {
        let mut sa = SecurityAttributes {
            n_length: size_of::<SecurityAttributes>() as u32,
            lp_security_descriptor: if sd_ok { sd } else { ptr::null_mut() },
            b_inherit_handle: 0,
        };
        let mut pipe = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                256 * 1024,
                16 * 1024,
                0,
                if sd_ok { &mut sa } else { ptr::null_mut() },
            )
        };
        if pipe.is_null() || pipe as isize == INVALID_HANDLE_VALUE {
            // Fallback to default security descriptor in non-elevated console mode.
            pipe = unsafe {
                CreateNamedPipeW(
                    pipe_w.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    256 * 1024,
                    16 * 1024,
                    0,
                    ptr::null_mut(),
                )
            };
        }
        if pipe.is_null() || pipe as isize == INVALID_HANDLE_VALUE {
            std::thread::sleep(std::time::Duration::from_millis(200));
            continue;
        }

        let connected = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if connected && !stop.load(Ordering::SeqCst) {
            let eng_c = engine.clone();
            let pipe_raw = pipe as usize;
            std::thread::spawn(move || {
                handle_client(pipe_raw as *mut c_void, eng_c);
            });
        } else {
            unsafe {
                CloseHandle(pipe);
            }
        }
    }

    if sd_ok && !sd.is_null() {
        unsafe {
            LocalFree(sd);
        }
    }
}

pub fn wake_ipc_server(pipe_name: &str) {
    let _ = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe_name);
}

fn handle_client(pipe: *mut c_void, engine: Arc<IndexEngine>) {
    let mut buf = [0u8; 8192];
    let mut read_n: u32 = 0;
    let ok = unsafe {
        ReadFile(
            pipe,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut read_n,
            ptr::null_mut(),
        )
    };
    if ok != 0 && read_n > 0 {
        let req = String::from_utf8_lossy(&buf[..read_n as usize])
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        let resp = dispatch(&req, &engine);
        let bytes = resp.as_bytes();
        let mut offset = 0usize;
        while offset < bytes.len() {
            let mut written: u32 = 0;
            let chunk = (bytes.len() - offset).min(64 * 1024);
            let w_ok = unsafe {
                WriteFile(
                    pipe,
                    bytes[offset..offset + chunk].as_ptr().cast(),
                    chunk as u32,
                    &mut written,
                    ptr::null_mut(),
                )
            };
            if w_ok == 0 || written == 0 {
                break;
            }
            offset += written as usize;
        }
        unsafe {
            FlushFileBuffers(pipe);
        }
    }
    unsafe {
        DisconnectNamedPipe(pipe);
        CloseHandle(pipe);
    }
}

fn dispatch(line: &str, engine: &Arc<IndexEngine>) -> String {
    if line == "PING" {
        return "PONG\n".to_string();
    }
    if line == "STATUS" || line.is_empty() {
        return encode_status_response(&engine.status());
    }
    if line == "DRIVES" {
        return encode_drives_response(&engine.drives());
    }
    if line == "RESCAN" {
        engine.trigger_rescan(false);
        return encode_status_response(&engine.status());
    }
    if line == "REBUILD" {
        engine.trigger_rescan(true);
        return encode_status_response(&engine.status());
    }
    if line == "RELOAD_CONFIG" {
        engine.reload_settings_and_sync();
        return encode_status_response(&engine.status());
    }
    if let Some(rest) = line.strip_prefix("QUERY2\t") {
        let parts: Vec<&str> = rest.splitn(6, '\t').collect();
        if parts.len() == 6 {
            let field = sort_field_from_str(parts[0]);
            let order = sort_order_from_str(parts[1]);
            let offset = parts[2].parse::<usize>().unwrap_or(0);
            let count = parts[3].parse::<usize>().unwrap_or(500);
            let flags = parts[4].parse::<u32>().unwrap_or(0);
            let query = unescape_field(parts[5]);
            let resp = engine.query(field, order, offset, count, flags, &query);
            return encode_query_response(&resp);
        }
    }
    if let Some(rest) = line.strip_prefix("QUERY\t") {
        let parts: Vec<&str> = rest.splitn(5, '\t').collect();
        if parts.len() == 5 {
            let field = sort_field_from_str(parts[0]);
            let order = sort_order_from_str(parts[1]);
            let offset = parts[2].parse::<usize>().unwrap_or(0);
            let count = parts[3].parse::<usize>().unwrap_or(500);
            let query = unescape_field(parts[4]);
            let resp = engine.query(field, order, offset, count, 0, &query);
            return encode_query_response(&resp);
        }
    }
    "ERR\tunknown command\n".to_string()
}
