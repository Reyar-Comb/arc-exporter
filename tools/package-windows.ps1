# Produce a self-contained dist\ folder on Windows with arc-exporter.exe and its FFmpeg 8 DLLs.
param(
    [switch]$Archive
)

$ErrorActionPreference = "Stop"

Set-Location (Split-Path -Parent $PSScriptRoot)
cargo build --release --locked

$dist = Join-Path (Get-Location) "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Copy-Item -Force "target\release\arc-exporter.exe" (Join-Path $dist "arc-exporter.exe")

if ($env:FFMPEG_DIR) {
    $binDir = Join-Path $env:FFMPEG_DIR.Trim() "bin"
    if (Test-Path $binDir) {
        Get-ChildItem -Path $binDir -Filter "*.dll" | ForEach-Object {
            Copy-Item -Force $_.FullName (Join-Path $dist $_.Name)
        }
    }
}

Write-Output "Packaged $(Join-Path $dist 'arc-exporter.exe')"

if ($Archive) {
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "aarch64" } else { "x86_64" }
    $zipName = "arc-exporter-windows-$arch.zip"
    $zipPath = Join-Path $dist $zipName
    if (Test-Path $zipPath) {
        Remove-Item -Force $zipPath
    }
    $items = Get-ChildItem -Path $dist -File | Where-Object {
        $_.Name -eq "arc-exporter.exe" -or $_.Extension -eq ".dll"
    }
    Compress-Archive -Path $items.FullName -DestinationPath $zipPath -Force
    $hash = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -Path "$zipPath.sha256" -Value "$hash  $zipName" -NoNewline
}
