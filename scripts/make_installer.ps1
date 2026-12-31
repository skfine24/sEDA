# Build the sEDA Windows installer (Inno Setup 6) from the portable distribution folder.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\make_installer.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\make_installer.ps1 -Version 0.1.64 `
#       -PayloadDir dist\seda-0.1.64-win64 -OutputDir dist
#
# Requires Inno Setup 6.3+ (ISCC.exe). Install per-user with:
#   winget install --id JRSoftware.InnoSetup --scope user
# or download from https://jrsoftware.org/isdl.php. ISCC.exe is located automatically under
# %LOCALAPPDATA%\Programs\Inno Setup 6, C:\Program Files (x86)\Inno Setup 6 or
# C:\Program Files\Inno Setup 6, or pass -Iscc.
#
# Output:
#   dist\seda-<version>-setup.exe  (default install dir: {autopf}\SYUBEA\sEDA)
param(
    [string]$Version = "",
    [string]$PayloadDir = "",
    [string]$OutputDir = "",
    [string]$Iscc = ""
)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $Version) {
    $cargoToml = Get-Content (Join-Path $root "Cargo.toml") -Raw
    $m = [regex]::Match($cargoToml, '(?m)^version = "([^"]+)"')
    if (-not $m.Success) { throw "cannot read version from Cargo.toml" }
    $Version = $m.Groups[1].Value
}
if (-not $PayloadDir) { $PayloadDir = Join-Path $root "dist\seda-$Version-win64" }
if (-not $OutputDir) { $OutputDir = Join-Path $root "dist" }
$PayloadDir = [System.IO.Path]::GetFullPath($PayloadDir)
$OutputDir = [System.IO.Path]::GetFullPath($OutputDir)

if (-not (Test-Path $PayloadDir)) {
    throw "payload folder not found: $PayloadDir (run scripts\make_dist.ps1 first)"
}
foreach ($required in @("seda.exe", "seda-gui.exe", "seda-routing.exe", "opencode-bridge.exe", "README.md", "LICENSE")) {
    if (-not (Test-Path (Join-Path $PayloadDir $required))) {
        throw "payload is missing $required : $PayloadDir"
    }
}

$wizard = Join-Path $root "scripts\installer\wizard-small.bmp"
if (-not (Test-Path $wizard)) {
    throw "missing $wizard (generate it with: python scripts\make_wizard_image.py)"
}

if (-not $Iscc) {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe"
    )
    foreach ($c in $candidates) {
        if ($c -and (Test-Path $c)) { $Iscc = $c; break }
    }
    if (-not $Iscc) {
        $cmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
        if ($cmd) { $Iscc = $cmd.Source }
    }
}
if (-not $Iscc -or -not (Test-Path $Iscc)) {
    throw "Inno Setup 6 compiler not found. Install Inno Setup 6 (winget install --id JRSoftware.InnoSetup --scope user) or pass -Iscc <path to ISCC.exe>."
}

$iss = Join-Path $root "scripts\seda.iss"
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$setup = Join-Path $OutputDir "seda-$Version-setup.exe"
if (Test-Path $setup) { Remove-Item -Force $setup }

& $Iscc "/DMyAppVersion=$Version" "/DPayloadDir=$PayloadDir" "/DOutputDir=$OutputDir" $iss
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
if (-not (Test-Path $setup)) { throw "installer was not created: $setup" }

$size = (Get-Item $setup).Length
$sha = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
Write-Output "setup:   $setup ($size bytes)  sha256=$sha"
