# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 f0rsieXD
#
# Builds the release executable and everything a GitHub release needs, into
# dist\installer\:
#   CFUC-Setup-<version>.exe       the installer (Inno Setup 6 is required)
#   CFUC-<version>-portable.zip    the program and its legal files, no installer
#   SHA256SUMS.txt                 checksums of both
# The version comes from Cargo.toml. Use -SkipBuild to reuse target\release.
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location $root
try {
    $version = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
    if (-not $version) { throw 'could not read the version from Cargo.toml' }

    if (-not $SkipBuild) {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }
    }

    $iscc = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $iscc) { throw 'Inno Setup 6 not found (winget install JRSoftware.InnoSetup)' }

    $out = Join-Path $root 'dist\installer'
    New-Item -ItemType Directory -Force $out | Out-Null
    Get-ChildItem $out -File | Remove-Item -Force

    & $iscc "/DAppVersion=$version" 'installer\cfuc.iss'
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }

    # Portable zip: the same files, no installer, legal files included.
    $stage = Join-Path $out 'portable'
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item 'target\release\cfuc.exe' "$stage\CFUC.exe"
    Copy-Item 'target\release\cfuc-diag.exe' "$stage\cfuc-diag.exe"
    foreach ($f in 'LICENSE', 'NOTICE.md', 'THIRD_PARTY_LICENSES.md', 'PRIVACY.md', 'README.md') { Copy-Item $f $stage }
    Compress-Archive -Path "$stage\*" -DestinationPath "$out\CFUC-$version-portable.zip" -Force
    Remove-Item $stage -Recurse -Force

    $lines = Get-ChildItem $out -File | Where-Object { $_.Name -match '^CFUC-.*\.(exe|zip)$' } | ForEach-Object {
        '{0} *{1}' -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name
    }
    [IO.File]::WriteAllLines("$out\SHA256SUMS.txt", $lines)

    Write-Host "`nBuilt version $version in $out"
    Get-ChildItem $out -File | ForEach-Object { '{0,-34} {1,10:N0} bytes' -f $_.Name, $_.Length }
    Write-Host "`nSHA256SUMS.txt:"; $lines
}
finally { Pop-Location }
