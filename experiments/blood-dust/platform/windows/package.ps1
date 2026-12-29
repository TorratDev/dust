#!/usr/bin/env pwsh
# Assemble a redistributable Windows x86_64 package for the Blood desktop UI.
# Runs on Windows; see platform/windows/README.md for host requirements.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Fail {
    param([string]$Message)
    [Console]::Error.WriteLine("error: $Message")
    exit 1
}

function Show-Usage {
    @'
usage: platform\windows\package.ps1 [--skip-build] [--version X] [--out-dir DIR]

  --skip-build, -SkipBuild  Reuse target\dust-desktop-ui.exe instead of building it.
  --version X, -Version X   Package version (default: packages\desktop_ui\package.blood).
  --out-dir DIR, -OutDir DIR  Output directory (default: target\dist).
  --help, -Help             Show this help.

Environment:
  BLOOD_BIN=path            Blood compiler (default: blood.exe from PATH).
  BLOOD_TOOLCHAIN           Defaults to "local".
'@ | Write-Host
}

$Version = ''
$SkipBuild = $false
$OutDir = ''
$Help = $false

$i = 0
while ($i -lt $args.Count) {
    $arg = [string]$args[$i]
    if ($arg -eq '--help' -or $arg -eq '-h' -or $arg -eq '-Help') {
        $Help = $true
        $i += 1
    } elseif ($arg -eq '--version' -or $arg -eq '-Version') {
        if ($i + 1 -ge $args.Count) { Fail "missing value for $arg" }
        $Version = [string]$args[$i + 1]
        $i += 2
    } elseif ($arg -match '^--?version=(.*)$') {
        $Version = $Matches[1]
        $i += 1
    } elseif ($arg -eq '--skip-build' -or $arg -eq '-SkipBuild' -or $arg -eq '--no-build') {
        $SkipBuild = $true
        $i += 1
    } elseif ($arg -eq '--out-dir' -or $arg -eq '-OutDir') {
        if ($i + 1 -ge $args.Count) { Fail "missing value for $arg" }
        $OutDir = [string]$args[$i + 1]
        $i += 2
    } elseif ($arg -match '^--?out-dir=(.*)$') {
        $OutDir = $Matches[1]
        $i += 1
    } else {
        Fail "unknown argument: $arg"
    }
}

if ($Help) {
    Show-Usage
    exit 0
}

if ([System.Environment]::OSVersion.Platform -ne [System.PlatformID]::Win32NT) {
    Fail "Windows packaging must run on Windows (detected $([System.Environment]::OSVersion.Platform))"
}

$CallerPwd = (Get-Location).Path
$Root = (Resolve-Path (Join-Path (Join-Path $PSScriptRoot '..') '..')).Path
$RepoRoot = (Resolve-Path (Join-Path (Join-Path $Root '..') '..')).Path
$Manifest = Join-Path (Join-Path $Root 'packages') (Join-Path 'desktop_ui' 'package.blood')

if (-not (Test-Path -LiteralPath $Manifest -PathType Leaf)) {
    Fail "dust_desktop_ui manifest not found: packages\desktop_ui\package.blood"
}

if ([string]::IsNullOrEmpty($Version)) {
    $versionMatch = Select-String -Path $Manifest -Pattern '^\s*version:\s*"([^"]*)"' | Select-Object -First 1
    if (-not $versionMatch) {
        Fail "could not read version from packages\desktop_ui\package.blood"
    }
    $Version = $versionMatch.Matches[0].Groups[1].Value
}
if ($Version -notmatch '^[A-Za-z0-9][A-Za-z0-9._+-]*$') {
    Fail "invalid --version '$Version'"
}

if ([string]::IsNullOrEmpty($OutDir)) {
    $OutDir = Join-Path (Join-Path $Root 'target') 'dist'
} elseif (-not [System.IO.Path]::IsPathRooted($OutDir)) {
    $OutDir = Join-Path $CallerPwd $OutDir
}
$OutDir = [System.IO.Path]::GetFullPath($OutDir)

if ([string]::IsNullOrWhiteSpace($env:BLOOD_TOOLCHAIN)) {
    $env:BLOOD_TOOLCHAIN = 'local'
}

$Bin = Join-Path (Join-Path $Root 'target') 'dust-desktop-ui.exe'
if (-not $SkipBuild) {
    $BloodExe = $null
    $Blood = $env:BLOOD_BIN
    if (-not [string]::IsNullOrWhiteSpace($Blood)) {
        if (Test-Path -LiteralPath $Blood -PathType Leaf) {
            $BloodExe = (Resolve-Path -LiteralPath $Blood).Path
        } else {
            $cmd = Get-Command $Blood -ErrorAction SilentlyContinue
            if ($cmd) { $BloodExe = $cmd.Source }
        }
    } else {
        $cmd = Get-Command 'blood.exe' -ErrorAction SilentlyContinue
        if (-not $cmd) { $cmd = Get-Command 'blood' -ErrorAction SilentlyContinue }
        if ($cmd) { $BloodExe = $cmd.Source }
    }
    if (-not $BloodExe) {
        Fail "Blood compiler not found (set BLOOD_BIN or PATH)"
    }
    $manifestName = Select-String -Path $Manifest -Pattern '^\s*name:\s*"dust_desktop_ui"' -Quiet
    if (-not $manifestName) {
        Fail "dust_desktop_ui package not found under packages\desktop_ui"
    }
    New-Item -ItemType Directory -Force -Path (Join-Path $Root 'target') | Out-Null
    Push-Location $Root
    try {
        $verLine = & $BloodExe --version 2>&1 | Select-Object -First 1
        Write-Host "==> Using $verLine"
        Write-Host "==> Building dust_desktop_ui"
        & $BloodExe build dust_desktop_ui.main --release --opt 3 --lto full -o $Bin
        if ($LASTEXITCODE -ne 0) {
            Fail "blood build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path -LiteralPath $Bin -PathType Leaf)) {
    Fail "dust_desktop_ui binary missing: target\dust-desktop-ui.exe (omit --skip-build to build it)"
}

$License = Join-Path $RepoRoot 'LICENSE'
if (-not (Test-Path -LiteralPath $License -PathType Leaf)) {
    Fail "repository LICENSE not found: $License"
}

$PlatformDir = Join-Path (Join-Path $Root 'platform') 'windows'
foreach ($name in @('PACKAGE-README.md', 'THIRD-PARTY-NOTICES.md')) {
    $path = Join-Path $PlatformDir $name
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        Fail "Windows package template missing: platform\windows\$name"
    }
}

$DistName = "dust-blood-ui-$Version-windows-x86_64"
$Stage = Join-Path $OutDir $DistName
$Zip = Join-Path $OutDir ($DistName + '.zip')

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
if (Test-Path -LiteralPath $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
if (Test-Path -LiteralPath $Zip) { Remove-Item -LiteralPath $Zip -Force }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

Copy-Item -LiteralPath $Bin -Destination (Join-Path $Stage 'dust-desktop-ui.exe')
Copy-Item -LiteralPath $License -Destination (Join-Path $Stage 'LICENSE')
Copy-Item -LiteralPath (Join-Path $PlatformDir 'THIRD-PARTY-NOTICES.md') -Destination (Join-Path $Stage 'THIRD-PARTY-NOTICES.md')

$ReadmeText = [System.IO.File]::ReadAllText((Join-Path $PlatformDir 'PACKAGE-README.md'))
$ReadmeText = $ReadmeText.Replace('@@VERSION@@', $Version)
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $Stage 'README.md'), $ReadmeText, $Utf8NoBom)

foreach ($name in @('dust-desktop-ui.exe', 'README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.md')) {
    if (-not (Test-Path -LiteralPath (Join-Path $Stage $name) -PathType Leaf)) {
        Fail "staged package file missing: $name"
    }
}

if (Get-Command Compress-Archive -ErrorAction SilentlyContinue) {
    Push-Location $OutDir
    try {
        Compress-Archive -Path $DistName -DestinationPath $Zip -Force
    } finally {
        Pop-Location
    }
    if (-not (Test-Path -LiteralPath $Zip -PathType Leaf)) {
        Fail "zip archive was not created: $Zip"
    }
} else {
    Write-Warning "Compress-Archive not available; skipped zip archive"
}

Write-Host "==> Package directory: $Stage"
if (Test-Path -LiteralPath $Zip -PathType Leaf) {
    $zipSize = [Math]::Round((Get-Item -LiteralPath $Zip).Length / 1MB, 2)
    Write-Host "==> Zip: $Zip ($zipSize MB)"
}
