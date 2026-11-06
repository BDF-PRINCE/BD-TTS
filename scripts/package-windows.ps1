#Requires -Version 5.1
<#
.SYNOPSIS
    Builds BD-TTS release and creates the NSIS Windows installer via cargo-packager.

.DESCRIPTION
    Runs `cargo build --release`, then invokes `cargo packager --release` to produce
    the NSIS installer in dist/installers. Fails loudly if a required tool is missing.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    Write-Host 'BD-TTS Windows installer packaging' -ForegroundColor Cyan

    # Check prerequisites
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw 'cargo is not in PATH'
    }

    if (-not (Get-Command makensis -ErrorAction SilentlyContinue)) {
        throw 'makensis (NSIS) is not in PATH. Install NSIS from https://nsis.sourceforge.io/'
    }

    if (-not (Get-Command cargo-packager -ErrorAction SilentlyContinue)) {
        Write-Host 'cargo-packager not found; installing...' -ForegroundColor Yellow
        cargo install cargo-packager --locked
        if ($LASTEXITCODE -ne 0) {
            throw 'cargo install cargo-packager failed'
        }
    }

    # Build release
    Write-Host 'Building release...' -ForegroundColor Cyan
    cargo build --release
    if ($LASTEXITCODE -ne 0) {
        throw 'cargo build --release failed'
    }

    # Package
    Write-Host 'Running cargo-packager...' -ForegroundColor Cyan
    cargo packager --release
    if ($LASTEXITCODE -ne 0) {
        throw 'cargo packager --release failed'
    }

    Write-Host ''
    Write-Host 'Installer packages:' -ForegroundColor Cyan
    Get-ChildItem -Path 'dist\installers' -File | ForEach-Object {
        '{0,-50} {1,12} KB' -f $_.Name, [math]::Round($_.Length / 1KB)
    }
    Write-Host ''
    Write-Host 'Done.' -ForegroundColor Green
}
finally {
    Pop-Location
}
