//! Fast local Named Pipe IPC protocol between `findit_service.exe` (`LocalSystem`)
//! and `FindIt.exe` (unprivileged desktop/tray UI).
//!
//! Pure Rust, zero external crates. Uses compact tab-delimited lines so 500 visible
//! rows transfer over `\\.\pipe\FindItService` in under 1 millisecond.

use findit_index::{SortField, SortOrder};

pub const FINDIT_PIPE_NAME: &str = r"\\.\pipe\FindItService";

/// One result row returned by the search service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryRow {
    pub name: String,
    pub parent_path: String,
    pub size: u64,
    pub mtime_ns: u64,
    pub is_dir: bool,
}

impl QueryRow {
    pub fn full_path(&self) -> String {
        if self.parent_path.is_empty() {
            self.name.clone()
        } else if self.parent_path.ends_with('\\') {
            format!("{}{}", self.parent_path, self.name)
        } else {
            format!("{}\\{}", self.parent_path, self.name)
        }
    }
}

/// Paginated search response from `findit_service.exe`.
#[derive(Debug, Clone, Default)]
pub struct QueryResponse {
    pub total_matches: usize,
    pub elapsed_us: u64,
    pub rows: Vec<QueryRow>,
}

/// High-level service status for the GUI status bar.
#[derive(Debug, Clone, Default)]
pub struct StatusInfo {
    pub alive_entries: usize,
    pub volumes: usize,
    pub online_volumes: usize,
    pub indexing: bool,
    pub is_service: bool,
    pub ram_bytes: usize,
}

/// Summary of one indexed drive returned by `DRIVES` IPC command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveInfoRow {
    pub root_path: String,
    pub label: String,
    pub kind: String,
    pub online: bool,
}

/// Query option bitflags packed into `QUERY2` requests.
pub const QFLAG_HIDE_HIDDEN: u32 = 1 << 0;
pub const QFLAG_MATCH_PATH: u32 = 1 << 1;
pub const QFLAG_CASE_SENSITIVE: u32 = 1 << 2;

pub fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

pub fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn sort_field_to_str(f: SortField) -> &'static str {
    match f {
        SortField::Name => "name",
        SortField::Path => "path",
        SortField::Size => "size",
        SortField::DateModified => "mtime",
    }
}

pub fn sort_field_from_str(s: &str) -> SortField {
    match s {
        "path" => SortField::Path,
        "size" => SortField::Size,
        "mtime" => SortField::DateModified,
        _ => SortField::Name,
    }
}

pub fn sort_order_to_str(o: SortOrder) -> &'static str {
    match o {
        SortOrder::Asc => "asc",
        SortOrder::Desc => "desc",
    }
}

pub fn sort_order_from_str(s: &str) -> SortOrder {
    if s == "desc" {
        SortOrder::Desc
    } else {
        SortOrder::Asc
    }
}

pub fn encode_query_request(
    sort_field: SortField,
    sort_order: SortOrder,
    offset: usize,
    count: usize,
    query: &str,
) -> String {
    format!(
        "QUERY\t{}\t{}\t{}\t{}\t{}\n",
        sort_field_to_str(sort_field),
        sort_order_to_str(sort_order),
        offset,
        count,
        escape_field(query)
    )
}

pub fn encode_query_request_flags(
    sort_field: SortField,
    sort_order: SortOrder,
    offset: usize,
    count: usize,
    flags: u32,
    query: &str,
) -> String {
    format!(
        "QUERY2\t{}\t{}\t{}\t{}\t{}\t{}\n",
        sort_field_to_str(sort_field),
        sort_order_to_str(sort_order),
        offset,
        count,
        flags,
        escape_field(query)
    )
}

pub fn encode_drives_response(drives: &[DriveInfoRow]) -> String {
    let mut out = format!("DRIVES\t{}\n", drives.len());
    use std::fmt::Write;
    for d in drives {
        let _ = writeln!(
            &mut out,
            "{}\t{}\t{}\t{}",
            escape_field(&d.root_path),
            escape_field(&d.label),
            escape_field(&d.kind),
            if d.online { 1 } else { 0 }
        );
    }
    out
}

pub fn decode_drives_response(text: &str) -> Option<Vec<DriveInfoRow>> {
    let mut lines = text.lines();
    let hdr = lines.next()?;
    let parts: Vec<&str> = hdr.split('\t').collect();
    if parts.len() < 2 || parts[0] != "DRIVES" {
        return None;
    }
    let mut out = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 4 {
            continue;
        }
        out.push(DriveInfoRow {
            root_path: unescape_field(cols[0]),
            label: unescape_field(cols[1]),
            kind: unescape_field(cols[2]),
            online: cols[3] == "1",
        });
    }
    Some(out)
}

pub fn encode_query_response(resp: &QueryResponse) -> String {
    let mut out = String::with_capacity(64 + resp.rows.len() * 80);
    use std::fmt::Write;
    let _ = writeln!(
        &mut out,
        "OK\t{}\t{}\t{}",
        resp.total_matches,
        resp.elapsed_us,
        resp.rows.len()
    );
    for row in &resp.rows {
        let _ = writeln!(
            &mut out,
            "{}\t{}\t{}\t{}\t{}",
            escape_field(&row.name),
            escape_field(&row.parent_path),
            row.size,
            row.mtime_ns,
            if row.is_dir { 1 } else { 0 }
        );
    }
    out
}

pub fn decode_query_response(text: &str) -> Option<QueryResponse> {
    let mut lines = text.lines();
    let hdr = lines.next()?;
    let hparts: Vec<&str> = hdr.split('\t').collect();
    if hparts.len() < 4 || hparts[0] != "OK" {
        return None;
    }
    let total_matches = hparts[1].parse::<usize>().ok()?;
    let elapsed_us = hparts[2].parse::<u64>().ok()?;
    let expected = hparts[3].parse::<usize>().ok()?;
    let mut rows = Vec::with_capacity(expected.min(100_000));
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 5 {
            continue;
        }
        rows.push(QueryRow {
            name: unescape_field(cols[0]),
            parent_path: unescape_field(cols[1]),
            size: cols[2].parse().unwrap_or(0),
            mtime_ns: cols[3].parse().unwrap_or(0),
            is_dir: cols[4] == "1",
        });
    }
    Some(QueryResponse {
        total_matches,
        elapsed_us,
        rows,
    })
}

pub fn encode_status_response(st: &StatusInfo) -> String {
    format!(
        "STATUS\t{}\t{}\t{}\t{}\t{}\t{}\n",
        st.alive_entries,
        st.volumes,
        st.online_volumes,
        if st.indexing { 1 } else { 0 },
        if st.is_service { 1 } else { 0 },
        st.ram_bytes
    )
}

pub fn decode_status_response(text: &str) -> Option<StatusInfo> {
    let line = text.lines().next()?;
    let p: Vec<&str> = line.split('\t').collect();
    if p.len() < 7 || p[0] != "STATUS" {
        return None;
    }
    Some(StatusInfo {
        alive_entries: p[1].parse().ok()?,
        volumes: p[2].parse().ok()?,
        online_volumes: p[3].parse().ok()?,
        indexing: p[4] == "1",
        is_service: p[5] == "1",
        ram_bytes: p[6].parse().ok()?,
    })
}

/// Send one request to `pipe_name` and read the full response.
#[cfg(windows)]
pub fn send_pipe_request(pipe_name: &str, request: &str) -> Option<String> {
    use std::ffi::c_void;
    use std::ptr;

    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lpFileName: *const u16,
            dwDesiredAccess: u32,
            dwShareMode: u32,
            lpSecurityAttributes: *mut c_void,
            dwCreationDisposition: u32,
            dwFlagsAndAttributes: u32,
            hTemplateFile: *mut c_void,
        ) -> *mut c_void;
        fn WriteFile(
            hFile: *mut c_void,
            lpBuffer: *const c_void,
            nNumberOfBytesToWrite: u32,
            lpNumberOfBytesWritten: *mut u32,
            lpOverlapped: *mut c_void,
        ) -> i32;
        fn ReadFile(
            hFile: *mut c_void,
            lpBuffer: *mut c_void,
            nNumberOfBytesToRead: u32,
            lpNumberOfBytesRead: *mut u32,
            lpOverlapped: *mut c_void,
        ) -> i32;
        fn FlushFileBuffers(hFile: *mut c_void) -> i32;
        fn CloseHandle(hObject: *mut c_void) -> i32;
    }

    let w: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            ptr::null_mut(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    if h.is_null() || h as isize == INVALID_HANDLE_VALUE {
        return None;
    }

    let req_bytes = request.as_bytes();
    let mut written: u32 = 0;
    let w_ok = unsafe {
        WriteFile(
            h,
            req_bytes.as_ptr().cast(),
            req_bytes.len() as u32,
            &mut written,
            ptr::null_mut(),
        )
    };
    if w_ok == 0 || written as usize != req_bytes.len() {
        unsafe {
            CloseHandle(h);
        }
        return None;
    }
    unsafe {
        FlushFileBuffers(h);
    }

    let mut out = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];
    loop {
        let mut read_n: u32 = 0;
        let r_ok = unsafe {
            ReadFile(
                h,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read_n,
                ptr::null_mut(),
            )
        };
        if read_n > 0 {
            out.extend_from_slice(&chunk[..read_n as usize]);
        }
        if r_ok == 0 || read_n == 0 {
            break;
        }
    }
    unsafe {
        CloseHandle(h);
    }
    if out.is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(&out).into_owned())
    }
}

#[cfg(not(windows))]
pub fn send_pipe_request(_pipe_name: &str, _request: &str) -> Option<String> {
    None
}

pub fn pipe_status(pipe_name: &str) -> Option<StatusInfo> {
    let resp = send_pipe_request(pipe_name, "STATUS\n")?;
    decode_status_response(&resp)
}

pub fn pipe_query(
    pipe_name: &str,
    sort_field: SortField,
    sort_order: SortOrder,
    offset: usize,
    count: usize,
    query: &str,
) -> Option<QueryResponse> {
    let req = encode_query_request(sort_field, sort_order, offset, count, query);
    let resp = send_pipe_request(pipe_name, &req)?;
    decode_query_response(&resp)
}

pub fn pipe_query_with_flags(
    pipe_name: &str,
    sort_field: SortField,
    sort_order: SortOrder,
    offset: usize,
    count: usize,
    flags: u32,
    query: &str,
) -> Option<QueryResponse> {
    let req = encode_query_request_flags(sort_field, sort_order, offset, count, flags, query);
    let resp = send_pipe_request(pipe_name, &req)?;
    decode_query_response(&resp)
}

pub fn pipe_drives(pipe_name: &str) -> Option<Vec<DriveInfoRow>> {
    let resp = send_pipe_request(pipe_name, "DRIVES\n")?;
    decode_drives_response(&resp)
}

pub fn pipe_rescan(pipe_name: &str) -> bool {
    send_pipe_request(pipe_name, "RESCAN\n").is_some()
}

pub fn pipe_reload_config(pipe_name: &str) -> bool {
    send_pipe_request(pipe_name, "RELOAD_CONFIG\n").is_some()
}

pub fn pipe_rebuild(pipe_name: &str) -> bool {
    send_pipe_request(pipe_name, "REBUILD\n").is_some()
}
