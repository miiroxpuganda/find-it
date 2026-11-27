//! Event-driven Windows Plug-and-Play drive arrival & removal watcher.
//!
//! Sleeps inside kernel `GetMessageW` on a hidden message-only window (`HWND_MESSAGE`),
//! receiving `WM_DEVICECHANGE` for both logical volume letters (exFAT/FAT32/NTFS/WinFsp)
//! and `GUID_DEVINTERFACE_DISK` (raw Mac APFS/HFS+ drives).
//! Idle cost: 0.0% CPU, 0 bytes disk I/O.

/// High-level Plug-and-Play event delivered to the index manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PnpEvent {
    /// One or more Windows logical drive letters arrived (e.g. USB exFAT or WinFsp mount).
    VolumesArrived(Vec<char>),
    /// One or more Windows logical drive letters were removed.
    VolumesRemoved(Vec<char>),
    /// A physical disk arrived or was removed (triggers APFS / HFS+ rescan).
    PhysicalDiskChanged,
}

/// Convert a Win32 `DEV_BROADCAST_VOLUME.dbcv_unitmask` bitmask into uppercase drive letters.
pub fn drive_mask_to_letters(mask: u32) -> Vec<char> {
    let mut out = Vec::new();
    for bit in 0..26u32 {
        if (mask & (1u32 << bit)) != 0 {
            out.push((b'A' + bit as u8) as char);
        }
    }
    out
}

#[cfg(windows)]
mod win_pnp {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::Arc;

    const WM_DEVICECHANGE: u32 = 0x0219;
    const WM_QUIT: u32 = 0x0012;
    const DBT_DEVICEARRIVAL: usize = 0x8000;
    const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
    const DBT_DEVNODES_CHANGED: usize = 0x0007;

    const DBT_DEVTYP_VOLUME: u32 = 0x0000_0002;
    const DBT_DEVTYP_DEVICEINTERFACE: u32 = 0x0000_0005;
    const DEVICE_NOTIFY_WINDOW_HANDLE: u32 = 0x0000_0000;
    const HWND_MESSAGE: isize = -3;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // GUID_DEVINTERFACE_DISK = {53F56307-B6BF-11D0-94F2-00A0C91EFB8B}
    const GUID_DEVINTERFACE_DISK: Guid = Guid {
        data1: 0x53F5_6307,
        data2: 0xB6BF,
        data3: 0x11D0,
        data4: [0x94, 0xF2, 0x00, 0xA0, 0xC9, 0x1E, 0xFB, 0x8B],
    };

    #[repr(C)]
    struct DevBroadcastDeviceInterfaceW {
        dbcc_size: u32,
        dbcc_devicetype: u32,
        dbcc_reserved: u32,
        dbcc_classguid: Guid,
        dbcc_name: [u16; 1],
    }

    #[repr(C)]
    struct DevBroadcastHdr {
        dbch_size: u32,
        dbch_devicetype: u32,
        dbch_reserved: u32,
    }

    #[repr(C)]
    struct DevBroadcastVolume {
        dbcv_size: u32,
        dbcv_devicetype: u32,
        dbcv_reserved: u32,
        dbcv_unitmask: u32,
        dbcv_flags: u16,
    }

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut c_void,
    }

    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(lpModuleName: *const u16) -> *mut c_void;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            dwExStyle: u32,
            lpClassName: *const u16,
            lpWindowName: *const u16,
            dwStyle: u32,
            x: i32,
            y: i32,
            nWidth: i32,
            nHeight: i32,
            hWndParent: *mut c_void,
            hMenu: *mut c_void,
            hInstance: *mut c_void,
            lpParam: *mut c_void,
        ) -> *mut c_void;
        fn DefWindowProcW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
        fn GetMessageW(lpMsg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
        fn TranslateMessage(lpMsg: *const Msg) -> i32;
        fn DispatchMessageW(lpMsg: *const Msg) -> isize;
        fn PostMessageW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> i32;
        fn DestroyWindow(hwnd: *mut c_void) -> i32;
        fn RegisterDeviceNotificationW(
            hRecipient: *mut c_void,
            notificationFilter: *const c_void,
            flags: u32,
        ) -> *mut c_void;
        fn UnregisterDeviceNotification(handle: *mut c_void) -> i32;
        fn SetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32, dwNewLong: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32) -> isize;
    }

    const GWLP_USERDATA: i32 = -21;

    type EventCallback = Box<dyn Fn(PnpEvent) + Send + Sync>;

    unsafe extern "system" fn pnp_wnd_proc(
        hwnd: *mut c_void,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        if msg == WM_DEVICECHANGE {
            let cb_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const EventCallback;
            if !cb_ptr.is_null() {
                let cb = unsafe { &*cb_ptr };
                match w_param {
                    DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE if l_param != 0 => {
                        let hdr = unsafe { &*(l_param as *const DevBroadcastHdr) };
                        if hdr.dbch_devicetype == DBT_DEVTYP_VOLUME {
                            let vol = unsafe { &*(l_param as *const DevBroadcastVolume) };
                            let letters = drive_mask_to_letters(vol.dbcv_unitmask);
                            if !letters.is_empty() {
                                if w_param == DBT_DEVICEARRIVAL {
                                    cb(PnpEvent::VolumesArrived(letters));
                                } else {
                                    cb(PnpEvent::VolumesRemoved(letters));
                                }
                            }
                        } else if hdr.dbch_devicetype == DBT_DEVTYP_DEVICEINTERFACE {
                            cb(PnpEvent::PhysicalDiskChanged);
                        }
                    }
                    DBT_DEVNODES_CHANGED => {
                        cb(PnpEvent::PhysicalDiskChanged);
                    }
                    _ => {}
                }
            }
            return 1;
        }
        unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
    }

    /// Handle to a running background Plug-and-Play watcher thread.
    pub struct PnpWatcher {
        hwnd: Arc<AtomicIsize>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl PnpWatcher {
        /// Spawn the event-driven Plug-and-Play watcher thread.
        pub fn start<F>(on_event: F) -> Self
        where
            F: Fn(PnpEvent) + Send + Sync + 'static,
        {
            let hwnd_cell = Arc::new(AtomicIsize::new(0));
            let hwnd_c = hwnd_cell.clone();

            let thread = std::thread::spawn(move || {
                let class_name: Vec<u16> = "FindItPnpWatcherWnd\0".encode_utf16().collect();
                let hinst = unsafe { GetModuleHandleW(ptr::null()) };
                let wc = WndClassExW {
                    cb_size: size_of::<WndClassExW>() as u32,
                    style: 0,
                    lpfn_wnd_proc: pnp_wnd_proc,
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance: hinst,
                    h_icon: ptr::null_mut(),
                    h_cursor: ptr::null_mut(),
                    hbr_background: ptr::null_mut(),
                    lpsz_menu_name: ptr::null(),
                    lpsz_class_name: class_name.as_ptr(),
                    h_icon_sm: ptr::null_mut(),
                };
                unsafe {
                    RegisterClassExW(&wc);
                }

                let hwnd = unsafe {
                    CreateWindowExW(
                        0,
                        class_name.as_ptr(),
                        class_name.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE as *mut c_void,
                        ptr::null_mut(),
                        hinst,
                        ptr::null_mut(),
                    )
                };
                if hwnd.is_null() {
                    return;
                }

                let boxed: Box<EventCallback> = Box::new(Box::new(on_event));
                let raw_cb = Box::into_raw(boxed);
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_cb as isize);
                }
                hwnd_c.store(hwnd as isize, Ordering::SeqCst);

                let filter = DevBroadcastDeviceInterfaceW {
                    dbcc_size: size_of::<DevBroadcastDeviceInterfaceW>() as u32,
                    dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE,
                    dbcc_reserved: 0,
                    dbcc_classguid: GUID_DEVINTERFACE_DISK,
                    dbcc_name: [0],
                };
                let dev_notify = unsafe {
                    RegisterDeviceNotificationW(
                        hwnd,
                        (&filter as *const DevBroadcastDeviceInterfaceW).cast(),
                        DEVICE_NOTIFY_WINDOW_HANDLE,
                    )
                };

                let mut msg: Msg = unsafe { std::mem::zeroed() };
                while unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) } > 0 {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                if !dev_notify.is_null() {
                    unsafe {
                        UnregisterDeviceNotification(dev_notify);
                    }
                }
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    DestroyWindow(hwnd);
                    drop(Box::from_raw(raw_cb));
                }
                hwnd_c.store(0, Ordering::SeqCst);
            });

            Self {
                hwnd: hwnd_cell,
                thread: Some(thread),
            }
        }

        pub fn stop(mut self) {
            let h = self.hwnd.load(Ordering::SeqCst);
            if h != 0 {
                unsafe {
                    PostMessageW(h as *mut c_void, WM_QUIT, 0, 0);
                }
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    impl Drop for PnpWatcher {
        fn drop(&mut self) {
            let h = self.hwnd.load(Ordering::SeqCst);
            if h != 0 {
                unsafe {
                    PostMessageW(h as *mut c_void, WM_QUIT, 0, 0);
                }
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(windows)]
pub use win_pnp::PnpWatcher;
