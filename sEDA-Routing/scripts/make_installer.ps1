# Build the Windows x64 installer for sEDA-Routing with Inno Setup 6.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\make_installer.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\make_installer.ps1 -SkipBuild
#
# Output:
#   dist\sEDA-Routing-Setup-<version>-x64.exe
#   dist\sEDA-Routing-Setup-<version>-x64.exe.sha256
#
# The installer defaults to {commonpf}\SYUBEA\sEDA-Routing and optionally adds
# that directory to the system PATH (checked by default, recommended for sEDA).
param(
    [switch]$SkipBuild,
    [string]$Version = "",
    [string]$ISCC = ""
)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$cargoToml = Get-Content (Join-Path $root "Cargo.toml") -Raw
if (-not $Version) {
    $m = [regex]::Match($cargoToml, '(?m)^version = "([^"]+)"')
    if (-not $m.Success) { throw "cannot read version from Cargo.toml" }
    $Version = $m.Groups[1].Value
}

if (-not $SkipBuild) {
    $env:CARGO_INCREMENTAL = "0"
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
}

$exe = Join-Path $root "target\release\seda-routing.exe"
if (-not (Test-Path $exe)) {
    throw "release binary not found: $exe (run without -SkipBuild)"
}

if (-not $ISCC) {
    $candidates = @(
        $env:ISCC_EXE,
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    )
    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath $c)) { $ISCC = $c; break }
    }
}
if (-not $ISCC -or -not (Test-Path -LiteralPath $ISCC)) {
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) { $ISCC = $cmd.Source }
}
if (-not $ISCC -or -not (Test-Path -LiteralPath $ISCC)) {
    throw "Inno Setup 6 ISCC.exe not found (install Inno Setup or pass -ISCC PATH)"
}

$parts = @($Version -split '[^0-9]+' | Where-Object { $_ -ne "" })
while ($parts.Count -lt 4) { $parts += "0" }
$quad = ($parts | Select-Object -First 4) -join "."
if ($quad -notmatch '^\d+\.\d+\.\d+\.\d+$') {
    throw "invalid version for VersionInfoVersion: $Version (expected numeric x.y.z)"
}

$script = Join-Path $PSScriptRoot "installer.iss"
$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null

& $ISCC "/DAppVersion=$Version" "/DAppVersionQuad=$quad" $script
if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }

$setup = Join-Path $dist "sEDA-Routing-Setup-$Version-x64.exe"
if (-not (Test-Path $setup)) { throw "installer not produced: $setup" }
$sha = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLower()
$shaPath = "$setup.sha256"
Set-Content -Path $shaPath -Value "$sha  $(Split-Path -Leaf $setup)" -Encoding ASCII
$size = (Get-Item -LiteralPath $setup).Length
Write-Host "Built $setup ($size bytes)"
Write-Host "SHA-256 $sha"
