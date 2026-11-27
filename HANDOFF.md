# Find It — Handoff

## Product Goal
Fast, lightweight, source-available (Personal / Non-Commercial Use Only — `PolyForm-Noncommercial-1.0.0`) "Everything"-style instant file search app for Windows in pure Rust (zero Electron, zero WebView2, zero external crates, static CRT `+crt-static`).
Automatically indexes NTFS (MFT + live USN Change Journal), mounted Mac APFS/HFS+ drives (via `APFS Reader` / `ApfsReaderService`), and exFAT/FAT32 USB drives with zero user tweaks and 0% idle CPU/disk.

## Architecture (4 Workspace Crates + Single-File Installer)
- `crates/index` (`findit_index`) — Compact SoA in-memory index (`char_masks: Vec<u32>` + `HotEntry` 16 B + `EntryMeta` 24 B + lockstep UTF-8 arenas) + parallel Everything-style query engine.
- `crates/volumes` (`findit_volumes`) — Strictly read-only (`GENERIC_READ` only):
  - `drives.rs`: Unified discovery of ALL mounted fixed & removable Windows drives (`NTFS`, `exFAT`, `FAT32`, `APFS`, `HFS+`, `HFSX`, `ReFS`, etc.).
  - `ntfs.rs`: NTFS MFT bulk enumerator (`FSCTL_ENUM_USN_DATA`), USN delta catch-up replay, and live kernel-blocking overlapped `FSCTL_READ_USN_JOURNAL` watcher (with automatic `FindFirstFileExW` fallback).
  - `exfat.rs`: Lock-free parallel `FindFirstFileExW(FindExInfoBasic | FIND_FIRST_EX_LARGE_FETCH)` scanner with excluded-folder filtering for exFAT, FAT32, mounted APFS/HFS+, and NTFS fallback drives.
  - `settings.rs`: Persisted `settings.ini` (theme, font size, hotkey, double-click, search flags, per-drive toggles, excluded folders).
  - `pnp.rs`: Event-driven Windows Plug-and-Play (`WM_DEVICECHANGE` + `GUID_DEVINTERFACE_DISK`, 0% idle CPU/disk).
  - `cache.rs`: Compact binary index cache (`findit.db`) with FNV-1a 64-bit checksum & atomic temp-file swap.
  - `ipc_proto.rs`: Tab-delimited Named Pipe protocol (`\\.\pipe\FindItService`) supporting `STATUS`, `DRIVES`, `QUERY2`, `RESCAN`, `REBUILD`, and `RELOAD_CONFIG`.
- `crates/app` (`FindIt.exe`) — 2026 Native Windows 11 double-buffered custom-painted Fluent UI (rounded search pill, custom multi-res Binoculars icon embedded in PE resources, quick-filter chips, live drive chips, bold query-match highlights, slim draggable scrollbar, Obsidian Dark / Daylight Light themes, full Settings window, System Tray, global hotkey, and all-drive parallel local fallback).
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
