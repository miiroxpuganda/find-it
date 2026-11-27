$ErrorActionPreference = "Stop"

Write-Host "==> Building release binaries (static CRT)..."
cargo build --workspace --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> Building single-file installer (FindIt-Setup.exe)..."
cargo build --manifest-path installer\Cargo.toml --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$distDir = "target\dist"
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

Copy-Item "target\release\FindIt.exe" "$distDir\FindIt.exe" -Force
Copy-Item "target\release\findit_service.exe" "$distDir\findit_service.exe" -Force
Copy-Item "installer\target\release\FindIt-Setup.exe" "$distDir\FindIt-Setup.exe" -Force

Write-Host "==> Built artifacts in $distDir :"
Get-ChildItem $distDir | Format-Table Name, @{Label="Size (KB)"; Expression={[math]::Round($_.Length / 1KB, 1)}}
