# Build LinuxDM for Windows (desktop app, native host, CLI, browser extension, portable ZIP, and optional NSIS installer).
# Usage: pwsh -ExecutionPolicy Bypass -File packaging/windows/build-windows.ps1 [-Version 1.0.0] [-SkipInstaller]
param(
    [string]$Version = "1.0.0",
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"
$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
Push-Location $RootDir

try {
    Write-Host "Building LinuxDM v$Version for Windows..." -ForegroundColor Cyan

    $useBun = [bool](Get-Command bun -ErrorAction SilentlyContinue)

    Write-Host "1/5 Building desktop UI..." -ForegroundColor Cyan
    Push-Location (Join-Path $RootDir "app")
    if ($useBun) { bun install; bun run build } else { npm ci; npm run build }
    Pop-Location

    Write-Host "2/5 Building browser extension (Manifest V3)..." -ForegroundColor Cyan
    Push-Location (Join-Path $RootDir "extension")
    if ($useBun) { bun install; bun run test; bun run build } else { npm ci; npm test; npm run build }
    Pop-Location

    Write-Host "3/5 Building Rust workspace (release)..." -ForegroundColor Cyan
    cargo build --release --workspace

    Write-Host "4/5 Creating portable Windows ZIP..." -ForegroundColor Cyan
    $StageDir = Join-Path $RootDir "target\windows-portable\linuxdm-$Version-windows-x64"
    if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
    New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

    Copy-Item (Join-Path $RootDir "target\release\linuxdm-app.exe") $StageDir
    Copy-Item (Join-Path $RootDir "target\release\linuxdm-host.exe") $StageDir
    Copy-Item (Join-Path $RootDir "target\release\linuxdm.exe") $StageDir
    Copy-Item -Recurse (Join-Path $RootDir "extension\dist") (Join-Path $StageDir "extension")

    $ZipPath = Join-Path $RootDir "target\linuxdm-$Version-windows-x64-portable.zip"
    if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
    Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipPath
    Write-Host "Created portable archive: $ZipPath" -ForegroundColor Green

    if (-not $SkipInstaller) {
        $hasTauriCli = [bool](Get-Command cargo-tauri -ErrorAction SilentlyContinue)
        if ($hasTauriCli) {
            Write-Host "5/5 Building Windows NSIS installer via Tauri CLI..." -ForegroundColor Cyan
            Push-Location (Join-Path $RootDir "app")
            cargo tauri build --bundles nsis --config (Join-Path $RootDir "packaging\windows\tauri.bundle.conf.json")
            Pop-Location
        } else {
            Write-Host "5/5 Skipping NSIS installer (install Tauri CLI with: cargo install tauri-cli --version ^2)" -ForegroundColor Yellow
        }
    }
} finally {
    Pop-Location
}
