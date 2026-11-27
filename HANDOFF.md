# Find It — Handoff

## Product Goal
Fast, lightweight, source-available (Personal / Non-Commercial Use Only — `PolyForm-Noncommercial-1.0.0`) "Everything"-style instant file search app for Windows in pure Rust (zero Electron, zero WebView2, zero external crates, static CRT `+crt-static`).
Automatically indexes NTFS (MFT + live USN Change Journal), mounted Mac APFS/HFS+ drives (via `APFS Reader` / `ApfsReaderService`), and exFAT/FAT32 USB drives with zero user tweaks and 0% idle CPU/disk.

## Architecture (4 Workspace Crates + Single-File Installer)
- `crates/index` (`findit_index`) — Compact SoA in-memory index (`char_masks: Vec<u32>` + `HotEntry` 16 B + `EntryMeta` 24 B + lockstep UTF-8 arenas) + parallel Everything-style query engine.
- `crates/volumes` (`findit_volumes`) — Strictly read-only (`GENERIC_READ` only):
  - `ntfs.rs`: NTFS MFT bulk enumerator (`FSCTL_ENUM_USN_DATA`), USN delta catch-up replay, and live kernel-blocking overlapped `FSCTL_READ_USN_JOURNAL` watcher.
  - `macfs.rs` & `apfs_reader.rs`: Automatic `\\.\pipe\ApfsReaderService` drive-letter discovery, O(1) root rebinding, and read-only indexing of mounted APFS/HFS+ volumes (keeps the private APFS Reader raw B-tree engine outside this public repo).
  - `exfat.rs`: Fast `FindFirstFileExW(FindExInfoBasic | FIND_FIRST_EX_LARGE_FETCH)` scanner for exFAT/FAT32/USB drives.
  - `pnp.rs`: Event-driven Windows Plug-and-Play (`WM_DEVICECHANGE` + `GUID_DEVINTERFACE_DISK`, 0% idle CPU/disk).
  - `cache.rs`: Compact binary index cache (`findit.db`) with FNV-1a 64-bit checksum & atomic temp-file swap.
  - `ipc_proto.rs`: Tab-delimited Named Pipe protocol (`\\.\pipe\FindItService`).
- `crates/app` (`FindIt.exe`) — Native Windows 11 Win32 GUI (`SysListView32` `LVS_OWNERDATA` virtual list), Dark/Light mode, Per-Monitor v2 HiDPI, System Tray icon, global hotkey (`Alt+Space`, fallback `Ctrl+Alt+F`), sortable columns, double-click open, Explorer right-click menu, plus standalone local fallback mode.
- `crates/service` (`findit_service.exe`) — Native `LocalSystem` Windows Service (`FindItService`) with Named Pipe IPC (`D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;GRGW;;;AU)` -> zero UAC popups), auto-start on boot, and `--console --no-disk-scan` test mode.
- `installer/` (`FindIt-Setup.exe`) — Single-file UAC-elevated installer & `--uninstall` uninstaller embedding `FindIt.exe`, `findit_service.exe`, and `LICENSE`.
- `.github/workflows/release.yml` — Self-contained Windows CI & release build pipeline with static CRT and SHA-256 checksums.

## Safety Rules
1. Strictly read-only (`GENERIC_READ` only) on all disks/volumes.
2. Never open real `\\.\PhysicalDrive` during automated tests/agent runs; test on synthetic data and `target/tmp/` only.
3. Ask the user before installing anything, running as Administrator, modifying files outside this repo, or deleting files.
4. Report only measured benchmark numbers.

## Exact Commands
- Run all unit & integration tests: `cargo test --workspace`
- Build release binaries & single-file installer (`target\dist\FindIt-Setup.exe`):
  `powershell -ExecutionPolicy Bypass -File scripts\build_installer.ps1`
- Run full benchmark & static-CRT verification suite:
  `powershell -ExecutionPolicy Bypass -File scripts\measure_benchmarks.ps1`
