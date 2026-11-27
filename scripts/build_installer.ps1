$ErrorActionPreference = "Stop"

Write-Host "==> Building release binaries (static CRT)..."
cargo build --workspace --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> Building single-file installer (FindIt-Setup.exe)..."
cargo build --manifest-path installer\Cargo.toml --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$distDir = "target\dist"
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

function Copy-Safe($src, $dst) {
    try {
        Copy-Item $src $dst -Force -ErrorAction Stop
    } catch {
        $alt = [System.IO.Path]::Combine(
            [System.IO.Path]::GetDirectoryName($dst),
            ([System.IO.Path]::GetFileNameWithoutExtension($dst) + "-new" + [System.IO.Path]::GetExtension($dst))
        )
        Write-Warning "$dst is currently locked; wrote updated build to $alt instead."
        Copy-Item $src $alt -Force
    }
}

Copy-Safe "target\release\FindIt.exe" "$distDir\FindIt.exe"
Copy-Safe "target\release\findit_service.exe" "$distDir\findit_service.exe"
Copy-Safe "installer\target\release\FindIt-Setup.exe" "$distDir\FindIt-Setup.exe"

Write-Host "==> Built artifacts in $distDir :"
Get-ChildItem $distDir | Format-Table Name, @{Label="Size (KB)"; Expression={[math]::Round($_.Length / 1KB, 1)}}
