# Build the self-contained Windows x64 release distribution under dist\.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\make_dist.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\make_dist.ps1 -SkipBuild
#   powershell -ExecutionPolicy Bypass -File scripts\make_dist.ps1 -SkipBuild -SkipInstaller
#
# Outputs:
#   dist\seda-<version>-win64\seda.exe, seda-gui.exe, README.md, LICENSE, RELEASE_NOTES.md, docs\..., examples\blinky\...
#   dist\seda-<version>-win64.zip
#   dist\seda-<version>-setup.exe  (Inno Setup installer; default dir C:\Program Files\SYUBEA\sEDA)
#   dist\seda.exe                 (latest standalone executable copy)
#   dist\SHA256SUMS.txt           (hashes of every packaged file, the zip and the installer)
param(
    [switch]$SkipBuild,
    [switch]$SkipInstaller,
    [string]$Version = "",
    [Alias("SpcbDir")]
    [string]$RoutingDir = "",
    [string]$BridgeDir = ""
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

$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = "cargo" }

if (-not $RoutingDir) {
    foreach ($cand in @((Join-Path $root "sEDA-Routing"), (Join-Path $root "..\sEDA-Routing"))) {
        if (Test-Path (Join-Path $cand "Cargo.toml")) {
            $RoutingDir = [System.IO.Path]::GetFullPath($cand)
            break
        }
    }
}
if (-not $RoutingDir -or -not (Test-Path (Join-Path $RoutingDir "Cargo.toml"))) {
    throw "sEDA-Routing subproject not found (expected sEDA-Routing/ or sibling ../sEDA-Routing; or pass -SpcbDir)"
}
$RoutingDir = [System.IO.Path]::GetFullPath($RoutingDir)
$routingToml = Get-Content (Join-Path $RoutingDir "Cargo.toml") -Raw
$routingVerMatch = [regex]::Match($routingToml, '(?m)^version = "([^"]+)"')
$routingVersion = if ($routingVerMatch.Success) { $routingVerMatch.Groups[1].Value } else { "unknown" }

if (-not $BridgeDir) {
    $cand = Join-Path $root "opencode-bridge"
    if (Test-Path (Join-Path $cand "Cargo.toml")) { $BridgeDir = [System.IO.Path]::GetFullPath($cand) }
}
if (-not $BridgeDir -or -not (Test-Path (Join-Path $BridgeDir "Cargo.toml"))) {
    throw "opencode-bridge subproject not found (expected opencode-bridge/ or pass -BridgeDir)"
}
$BridgeDir = [System.IO.Path]::GetFullPath($BridgeDir)
$bridgeToml = Get-Content (Join-Path $BridgeDir "Cargo.toml") -Raw
$bridgeVerMatch = [regex]::Match($bridgeToml, '(?m)^version = "([^"]+)"')
$bridgeVersion = if ($bridgeVerMatch.Success) { $bridgeVerMatch.Groups[1].Value } else { "unknown" }

if (-not $SkipBuild) {
    $env:CARGO_INCREMENTAL = "0"
    & $cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    Push-Location $RoutingDir
    try {
        & $cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "sEDA-Routing cargo build --release failed" }
    } finally {
        Pop-Location
    }
    Push-Location $BridgeDir
    try {
        & $cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "opencode-bridge cargo build --release failed" }
    } finally {
        Pop-Location
    }
}

$exe = Join-Path $root "target\release\seda.exe"
$gui = Join-Path $root "target\release\seda-gui.exe"
$routingExe = Join-Path $RoutingDir "target\release\seda-routing.exe"
$bridge = Join-Path $BridgeDir "target\release\opencode-bridge.exe"
if (-not (Test-Path $exe)) { throw "release binary not found: $exe (run without -SkipBuild)" }
if (-not (Test-Path $gui)) { throw "native GUI binary not found: $gui (run without -SkipBuild)" }
if (-not (Test-Path $routingExe)) { throw "bundled seda-routing binary not found: $routingExe (run without -SkipBuild)" }
if (-not (Test-Path $bridge)) { throw "bundled opencode-bridge binary not found: $bridge (run without -SkipBuild)" }

$name = "seda-$Version-win64"
$dist = Join-Path $root "dist"
$pkg = Join-Path $dist $name
if (Test-Path $pkg) { Remove-Item -Recurse -Force $pkg }
New-Item -ItemType Directory -Force -Path $pkg | Out-Null

Copy-Item $exe (Join-Path $pkg "seda.exe") -Force
Copy-Item $gui (Join-Path $pkg "seda-gui.exe") -Force
Copy-Item $routingExe (Join-Path $pkg "seda-routing.exe") -Force
Copy-Item $bridge (Join-Path $pkg "opencode-bridge.exe") -Force
Copy-Item (Join-Path $root "README.md") (Join-Path $pkg "README.md") -Force
$license = Join-Path $root "LICENSE"
if (Test-Path $license) { Copy-Item $license (Join-Path $pkg "LICENSE") -Force }
$docs = Join-Path $root "docs"
if (Test-Path $docs) { Copy-Item $docs (Join-Path $pkg "docs") -Recurse -Force }
$routingReadme = Join-Path $RoutingDir "README.md"
if (Test-Path $routingReadme) {
    $pkgDocs = Join-Path $pkg "docs"
    New-Item -ItemType Directory -Force -Path $pkgDocs | Out-Null
    Copy-Item $routingReadme (Join-Path $pkgDocs "sEDA-Routing-README.md") -Force
}
$bridgeReadme = Join-Path $BridgeDir "README.md"
if (Test-Path $bridgeReadme) {
    $pkgDocs = Join-Path $pkg "docs"
    New-Item -ItemType Directory -Force -Path $pkgDocs | Out-Null
    Copy-Item $bridgeReadme (Join-Path $pkgDocs "opencode-bridge-README.md") -Force
}
$bridgeSkills = Join-Path $BridgeDir "skills"
if (Test-Path $bridgeSkills) {
    Copy-Item $bridgeSkills (Join-Path $pkg "skills") -Recurse -Force
}
$blinky = Join-Path $root "examples\blinky"
if (Test-Path $blinky) {
    $exDir = Join-Path $pkg "examples"
    New-Item -ItemType Directory -Force -Path $exDir | Out-Null
    Copy-Item $blinky (Join-Path $exDir "blinky") -Recurse -Force
}

$sha = (Get-FileHash (Join-Path $pkg "seda.exe") -Algorithm SHA256).Hash.ToLower()
$size = (Get-Item (Join-Path $pkg "seda.exe")).Length
$guiSha = (Get-FileHash (Join-Path $pkg "seda-gui.exe") -Algorithm SHA256).Hash.ToLower()
$guiSize = (Get-Item (Join-Path $pkg "seda-gui.exe")).Length
$routingSha = (Get-FileHash (Join-Path $pkg "seda-routing.exe") -Algorithm SHA256).Hash.ToLower()
$routingSize = (Get-Item (Join-Path $pkg "seda-routing.exe")).Length
$bridgeSha = (Get-FileHash (Join-Path $pkg "opencode-bridge.exe") -Algorithm SHA256).Hash.ToLower()
$bridgeSize = (Get-Item (Join-Path $pkg "opencode-bridge.exe")).Length
$commit = ""
try { $commit = (& git -C $root rev-parse --short HEAD 2>$null | Out-String).Trim() } catch { }
if (-not $commit) { $commit = "unknown" }
$built = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")

$notes = @"
# sEDA $Version ($name)

Self-contained Windows x64 release of sEDA: schematic capture, BOM, native PCB CAD,
ERC/DRC, Gerber/Excellon export, A4 PDF / PNG / XLSX outputs, AP214 STEP export/import
(assembly hierarchy, CSG shape fusion, copper layers, silkscreen, drill holes), bundled
sEDA-Routing $routingVersion routing engine (seda-routing.exe), embedded opencode-bridge $bridgeVersion
OpenAI-compatible OpenCode adapter (opencode-bridge.exe + seda-cli skill), release update
check/self-update (seda update + --list/--release + editor auto-check/Update dialog with release selector),
native via-in-pad DRC + package DRC quality gate, embedded Web editor, MCP stdio server and AI assistant.

- Version: $Version
- Built (UTC): $built
- Commit: $commit
- Native window app: seda-gui.exe ($guiSize bytes, SHA-256 $guiSha)
- CLI executable: seda.exe ($size bytes, SHA-256 $sha)
- Bundled router: seda-routing.exe (sEDA-Routing $routingVersion, $routingSize bytes, SHA-256 $routingSha)
- Bundled OpenCode bridge: opencode-bridge.exe ($bridgeVersion, $bridgeSize bytes, SHA-256 $bridgeSha)
- Windows installer: seda-$Version-setup.exe (Inno Setup; default folder C:\Program Files\SYUBEA\sEDA)
- Languages: editor UI in Korean, Spanish and English (select in the top bar; ?lang=ko|es|en URL override)
- Platform: Windows x64, statically linked C runtime (no extra DLLs required)

## Quick start

Double-click seda-gui.exe for the native desktop window (embedded Microsoft Edge WebView2;
uses the project in the current folder or creates a demo project under %SEDA_HOME%\demo,
default %USERPROFILE%\sEDA\demo). Microsoft Edge WebView2 Runtime is preinstalled on
Windows 10/11; if it is missing, a message box explains it and the editor opens in the
default browser instead. seda.exe (no arguments) is the console/browser launcher, and the
full CLI is available from seda.exe:

    .\seda.exe --version
    .\seda.exe doctor
    .\seda.exe new .\demo --name demo --width 60 --height 40
    .\seda.exe --project .\demo sch add-part --part R_0603 --ref R1 --x 20 --y 20
    .\seda.exe --project .\demo board sync
    .\seda.exe --project .\demo save
    .\seda.exe --project .\demo board step --out .\demo\out\board.step --fuse-shapes --copper --silkscreen --drill-holes
    .\seda.exe step-import .\demo\out\board.step --out .\demo\out\board_mesh.stl
    .\seda.exe --project .\demo serve --host 127.0.0.1 --port 8765
    .\seda.exe update --check
    .\seda.exe update --list
    .\seda.exe update --release 0.1.71
    .\seda.exe update

The Windows installer (seda-$Version-setup.exe) installs this folder to
C:\Program Files\SYUBEA\sEDA (all users) and creates Start Menu shortcuts, an optional
desktop icon and an optional PATH entry (uninstall removes them again).

Sample project: examples\blinky (run .\seda.exe --project .\examples\blinky info).

Documentation: README.md in this folder (overview, quick start, screenshots) and
docs\REFERENCE.md (CLI reference, output formats, validation notes, known limitations).
LICENSE is the MIT license text. scripts\make_dist.ps1 in the source repository
regenerates this package.
"@
Set-Content -Path (Join-Path $pkg "RELEASE_NOTES.md") -Value $notes -Encoding UTF8

$files = @(
    "seda.exe",
    "seda-gui.exe",
    "seda-routing.exe",
    "opencode-bridge.exe",
    "README.md",
    "LICENSE",
    "RELEASE_NOTES.md",
    "examples\blinky\README.md",
    "examples\blinky\blinky.seda.json"
)
$docsPkg = Join-Path $pkg "docs"
if (Test-Path $docsPkg) {
    Get-ChildItem $docsPkg -Recurse -File | Sort-Object FullName | ForEach-Object {
        $files += $_.FullName.Substring($pkg.Length + 1)
    }
}
$skillsPkg = Join-Path $pkg "skills"
if (Test-Path $skillsPkg) {
    Get-ChildItem $skillsPkg -Recurse -File | Sort-Object FullName | ForEach-Object {
        $files += $_.FullName.Substring($pkg.Length + 1)
    }
}

$zip = Join-Path $dist "$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$fs = [System.IO.File]::Open($zip, [System.IO.FileMode]::Create)
$archive = New-Object System.IO.Compression.ZipArchive($fs, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($f in $files) {
        $p = Join-Path $pkg $f
        if (Test-Path $p) {
            # Forward-slash entry names (portable across unzip tools), folder prefix included.
            $entryName = "$name/" + ($f -replace '\\', '/')
            [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $p, $entryName, [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
        }
    }
} finally {
    $archive.Dispose()
    $fs.Dispose()
}

Copy-Item (Join-Path $pkg "seda.exe") (Join-Path $dist "seda.exe") -Force

$lines = @()
foreach ($f in $files) {
    $p = Join-Path $pkg $f
    if (Test-Path $p) {
        $h = (Get-FileHash $p -Algorithm SHA256).Hash.ToLower()
        $rel = "$name/" + ($f -replace '\\', '/')
        $lines += "$h  $rel"
    }
}
$zh = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
$lines += "$zh  $name.zip"

$setupLine = ""
if (-not $SkipInstaller) {
    & (Join-Path $root "scripts\make_installer.ps1") -Version $Version -PayloadDir $pkg -OutputDir $dist
    if ($LASTEXITCODE -ne 0) { throw "installer build failed" }
    $setupPath = Join-Path $dist "seda-$Version-setup.exe"
    if (-not (Test-Path $setupPath)) { throw "installer not found: $setupPath" }
    $sh = (Get-FileHash $setupPath -Algorithm SHA256).Hash.ToLower()
    $ss = (Get-Item $setupPath).Length
    $lines += "$sh  seda-$Version-setup.exe"
    $setupLine = "setup:   $setupPath ($ss bytes)  sha256=$sh"
}

Set-Content -Path (Join-Path $dist "SHA256SUMS.txt") -Value $lines -Encoding ASCII

Write-Output "package: $pkg"
Write-Output "zip:     $zip ($((Get-Item $zip).Length) bytes)"
Write-Output "exe:     $((Get-Item (Join-Path $pkg 'seda.exe')).Length) bytes  sha256=$sha"
Write-Output "gui:     $((Get-Item (Join-Path $pkg 'seda-gui.exe')).Length) bytes  sha256=$guiSha"
Write-Output "routing: $routingSize bytes  sha256=$routingSha  (sEDA-Routing $routingVersion)"
Write-Output "bridge:  $bridgeSize bytes  sha256=$bridgeSha  (opencode-bridge $bridgeVersion)"
if ($setupLine) { Write-Output $setupLine }
Write-Output "commit:  $commit"
