#Requires -Version 5.1
<#
.SYNOPSIS
    Builds BD-TTS and lays out a self-contained dist\BD-TTS folder.

.DESCRIPTION
    Runs `cargo build --release`, then copies the executable, onnxruntime.dll and
    the espeak-ng runtime into dist\BD-TTS. Fails loudly if a required asset is
    missing, and prints the size of every piece at the end.

.PARAMETER SkipBuild
    Reuse target\release\bd-tts.exe instead of rebuilding.

.PARAMETER Zip
    Also write dist\BD-TTS-<version>-win64.zip.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -Zip
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$Zip
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $cargoToml = Get-Content -LiteralPath 'Cargo.toml' -Raw
    if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
        throw "Could not read the version from Cargo.toml."
    }
    $version = $Matches[1]
    $exeName = 'bd-tts.exe'
    Write-Host "BD-TTS $version" -ForegroundColor Cyan

    if (-not $SkipBuild) {
        Write-Host 'Building the release binary...' -ForegroundColor Cyan
        & cargo build --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE."
        }
    }

    $exe = Join-Path $root "target\release\$exeName"
    $required = @(
        @{ Path = $exe; What = 'the release executable (run without -SkipBuild?)' },
        @{ Path = (Join-Path $root 'vendor\onnxruntime.dll'); What = 'vendor\onnxruntime.dll' },
        @{ Path = (Join-Path $root 'vendor\espeak\espeak-ng.dll'); What = 'vendor\espeak\espeak-ng.dll' },
        @{ Path = (Join-Path $root 'vendor\espeak\espeak-ng-data'); What = 'vendor\espeak\espeak-ng-data' },
        @{ Path = (Join-Path $root 'docs\README.md'); What = 'docs\README.md' },
        @{ Path = (Join-Path $root 'docs\LICENSES.md'); What = 'docs\LICENSES.md' },
        @{ Path = (Join-Path $root 'assets\fonts\OFL-Inter.txt'); What = 'assets\fonts\OFL-Inter.txt' },
        @{ Path = (Join-Path $root 'assets\fonts\OFL-PlayfairDisplay.txt'); What = 'assets\fonts\OFL-PlayfairDisplay.txt' }
    )
    foreach ($item in $required) {
        if (-not (Test-Path -LiteralPath $item.Path)) {
            throw "Missing $($item.What)."
        }
    }

    $dist = Join-Path $root 'dist\BD-TTS'
    if (Test-Path -LiteralPath $dist) {
        Remove-Item -LiteralPath $dist -Recurse -Force
    }
    $null = New-Item -ItemType Directory -Path $dist -Force

    # The icon is embedded into the executable by build.rs (resources\app.ico),
    # so the exe is copied as-is. Never copy the .ico over it.
    Copy-Item -LiteralPath $exe -Destination (Join-Path $dist 'BD-TTS.exe')
    Copy-Item -LiteralPath (Join-Path $root 'vendor\onnxruntime.dll') -Destination $dist

    # espeak-ng sits in its own folder: the app looks for <exe dir>\espeak.
    $espeakOut = Join-Path $dist 'espeak'
    $null = New-Item -ItemType Directory -Path $espeakOut -Force
    Copy-Item -LiteralPath (Join-Path $root 'vendor\espeak\espeak-ng.dll') -Destination $espeakOut
    Copy-Item -LiteralPath (Join-Path $root 'vendor\espeak\espeak-ng-data') -Destination $espeakOut -Recurse

    $docsOut = Join-Path $dist 'docs'
    $null = New-Item -ItemType Directory -Path $docsOut -Force
    Copy-Item -LiteralPath (Join-Path $root 'docs\README.md') -Destination $docsOut
    Copy-Item -LiteralPath (Join-Path $root 'docs\LICENSES.md') -Destination $docsOut
    Copy-Item -LiteralPath (Join-Path $root 'assets\fonts\OFL-Inter.txt') `
        -Destination (Join-Path $docsOut 'Inter-OFL.txt')
    Copy-Item -LiteralPath (Join-Path $root 'assets\fonts\OFL-PlayfairDisplay.txt') `
        -Destination (Join-Path $docsOut 'PlayfairDisplay-OFL.txt')

    Write-Host ''
    Write-Host 'Contents of dist\BD-TTS:' -ForegroundColor Cyan
    $total = 0
    Get-ChildItem -LiteralPath $dist | ForEach-Object {
        if ($_.PSIsContainer) {
            $bytes = (Get-ChildItem -LiteralPath $_.FullName -Recurse -File |
                Measure-Object -Property Length -Sum).Sum
            $label = "$($_.Name)\ "
        } else {
            $bytes = $_.Length
            $label = $_.Name
        }
        $total += $bytes
        '{0,-46} {1,9} KB' -f $label, [math]::Round($bytes / 1KB)
    }
    Write-Host ('-' * 57)
    '{0,-46} {1,9} KB' -f 'total', [math]::Round($total / 1KB)

    if ($Zip) {
        $zipPath = Join-Path $root "dist\BD-TTS-$version-win64.zip"
        if (Test-Path -LiteralPath $zipPath) {
            Remove-Item -LiteralPath $zipPath -Force
        }
        Compress-Archive -Path (Join-Path $dist '*') -DestinationPath $zipPath
        Write-Host ''
        Write-Host "Wrote $zipPath" -ForegroundColor Green
    }

    Write-Host ''
    Write-Host 'Done. Run dist\BD-TTS\BD-TTS.exe.' -ForegroundColor Green
}
finally {
    Pop-Location
}
