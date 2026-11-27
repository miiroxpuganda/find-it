$ErrorActionPreference = "Stop"

Write-Host "=== 1. 1,000,000-Entry Index Build, Search Latency & RAM Benchmark ==="
cargo run --release --bin bench_index
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host ""
Write-Host "=== 2. Live Service Idle CPU / Disk / RAM Measurement (3-second idle window) ==="
$seedDir = "target\tmp\bench_idle_seed"
New-Item -ItemType Directory -Force -Path $seedDir | Out-Null
1..50 | ForEach-Object { Set-Content "$seedDir\sample_$_.txt" "hello" }

$pipeName = "\\.\pipe\FindItBenchIdle_$PID"
$proc = Start-Process -FilePath "target\release\findit_service.exe" `
    -ArgumentList @("--console", "--no-disk-scan", "--pipe", $pipeName, "--seed-dir", $seedDir) `
    -PassThru -WindowStyle Hidden

try {
    Start-Sleep -Milliseconds 700
    $p0 = Get-Process -Id $proc.Id
    $cpu0 = $p0.TotalProcessorTime.TotalMilliseconds
    $io0 = (Get-CimInstance Win32_Process -Filter "ProcessId=$($proc.Id)")
    $r0 = [int64]$io0.ReadOperationCount
    $w0 = [int64]$io0.WriteOperationCount

    Start-Sleep -Seconds 3

    $p1 = Get-Process -Id $proc.Id
    $cpu1 = $p1.TotalProcessorTime.TotalMilliseconds
    $io1 = (Get-CimInstance Win32_Process -Filter "ProcessId=$($proc.Id)")
    $r1 = [int64]$io1.ReadOperationCount
    $w1 = [int64]$io1.WriteOperationCount

    $deltaCpu = [math]::Round($cpu1 - $cpu0, 2)
    $deltaDiskOps = ($r1 - $r0) + ($w1 - $w0)
    $wsMb = [math]::Round($p1.WorkingSet64 / 1MB, 2)

    Write-Host "findit_service.exe idle (3s): RAM WS = $wsMb MB | CPU delta = $deltaCpu ms | Disk I/O ops = $deltaDiskOps"
} finally {
    if (!$proc.HasExited) { Stop-Process -Id $proc.Id -Force }
    Remove-Item -Recurse -Force $seedDir -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "=== 3. Static CRT Verification & Release Binary Sizes ==="
foreach ($bin in @("target\dist\FindIt.exe", "target\dist\findit_service.exe", "target\dist\FindIt-Setup.exe")) {
    if (Test-Path $bin) {
        $bytes = [System.IO.File]::ReadAllBytes($bin)
        $text = [System.Text.Encoding]::ASCII.GetString($bytes)
        $hasVcRuntime = $text.IndexOf("VCRUNTIME140", [System.StringComparison]::OrdinalIgnoreCase) -ge 0
        $kb = [math]::Round($bytes.Length / 1KB, 1)
        Write-Host ("{0,-32} {1,8} KB | VCRUNTIME140.dll dependency: {2}" -f $bin, $kb, $hasVcRuntime)
    }
}
