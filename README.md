# Find It — Instant File Search for Windows

Fast, lightweight, native Windows file search (like Voidtools *Everything*) written in **100% pure Rust** with zero external crates, zero Electron/WebView2, and zero runtime dependencies (`+crt-static`).

## Features
- **Instant search-as-you-type:** Pure in-RAM parallel query engine with L3-cache character bitmask pre-filtering (0 disk reads while typing).
- **All Mounted Drives Automatically:** Discovers and indexes EVERY mounted fixed & removable drive — Windows **NTFS** (direct MFT + live USN Change Journal), **APFS & HFS+/HFSX** (mounted via `APFS Reader`), **exFAT / FAT32 / USB / ReFS** — scanning drives concurrently in background threads without blocking search.
- **2026 Native Windows 11 UI:** Custom-painted double-buffered Fluent interface (zero 1998 gray ListView chrome, zero flicker), rounded search pill with custom **Binoculars** icon, clickable quick-filter chips (`All`, `Folders`, `Docs`, `Images`, `Videos`, `Audio`, `Code`, `Archives`), live per-drive filter chips (`C:`, `D:`, `E: (APFS)`, `F: (APFS)`), bold query-match highlighting, Dark (Obsidian) & Light (Daylight) themes, Per-Monitor v2 HiDPI, System Tray icon, and customizable global hotkey (`Alt+Space`).
- **Complete Settings Dialog (`⚙ Settings` / `Ctrl+,`):** Configure theme, text size, columns, global hotkey, double-click behavior, match-path / case-sensitive / hidden-files toggles, per-drive enable/disable checkboxes, excluded folder names, and one-click index rebuild.
- **Background `LocalSystem` Service:** Runs automatically on boot with zero UAC popups on launch and saves a checksummed binary index cache (`findit.db`).
- **Strictly read-only:** Every volume handle opens with `GENERIC_READ` only — zero disk write or repair code.

## Query Syntax
- Multi-word AND: `budget 2026 final`
- Quoted phrases: `"vacation video" mp4`
- Wildcards: `*.mp4`, `IMG_????.jpg`
- Extension filter: `ext:mp4;mkv;mov`
- Folders / files only: `folder:`, `file:`
- Drive & path filters: `C:`, `E:`, `\videos\vacation`, `path:projects`
- Exclusion: `!tmp`, `!*.bak`, `!folder:`

## Measured Performance (1,000,707 Entries, Release Static CRT)
Measured with `scripts\measure_benchmarks.ps1` on a 12-thread Windows PC:
- **Index build (1M entries):** `121.73 ms` (`8.22M entries/sec`)
- **Memory footprint (1M entries):** `88.03 MB` Working Set (`92.1 bytes/entry`)
- **Search latency (1M entries, median):**
  - Multi-word AND (`quarterly budget 2026 final`): **`0.714 ms`**
  - Substring (`invoice_2026`): **`1.494 ms`**
  - Path + wildcard (`\videos\vacation *.mp4`): **`3.329 ms`**
  - Wildcard (`*.mp4`, 62,503 hits, top 1,000): **`5.083 ms`**
- **Idle background service (3s window):** `6.46 MB` RAM, **`0 ms` CPU**, **`0` Disk I/O ops**
- **Binary sizes (static CRT, no `VCRUNTIME140.dll`):**
  - `FindIt.exe`: `402.5 KB`
  - `findit_service.exe`: `633.0 KB`
  - `FindIt-Setup.exe` (single-file installer): `1,352.5 KB`

## Build From Source (Windows)
Requires Rust (MSVC toolchain):
```powershell
# Run all unit & integration tests
cargo test --workspace

# Build release binaries + single-file installer (target\dist\FindIt-Setup.exe)
powershell -ExecutionPolicy Bypass -File scripts\build_installer.ps1

# Run benchmark & static-CRT verification
powershell -ExecutionPolicy Bypass -File scripts\measure_benchmarks.ps1
```

## License — Personal & Non-Commercial Use Only
Licensed under the **PolyForm Noncommercial License 1.0.0** (`PolyForm-Noncommercial-1.0.0`). See [LICENSE](LICENSE).

- **Allowed:** Free for personal, private, educational, and non-commercial use.
- **Not allowed:** Any commercial use, reselling, or bundling in a commercial product or service without a separate written commercial license from the author (`@miiroxpuganda`).
