#Requires -Version 5.1
<#
.SYNOPSIS
  Builds the Windows release ZIP from the public tree (make_public_tree.py output).

.DESCRIPTION
  1. Release build of tmf-client (--features fv) without debug info, symbols stripped, local source paths remapped
     (panic messages otherwise carry absolute paths of the build machine, e.g. the cargo registry in the user folder).
  2. Copies tmf-client.exe, render-bench.exe (video export; built with --features video,fv), the physics DLLs from TMF_FV_DIST, README, CHANGELOG, license files into a staging folder.
  3. Neutralises build-machine user paths inside the vcpkg DLLs (same length, informational strings only).
  4. Fails if any staged file still contains a "<drive>:\Users\<name>" path or a private literal from -Patterns.
  5. Writes the ZIP and its SHA-256.

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\release\make_zip.ps1 `
    -Tree <public tree> -Patterns <private-patterns.txt outside the repository>
#>
[CmdletBinding()]
param(
    [string]$Tree = (Join-Path $HOME "tmnf-release\public-tree"),
    [string]$FvDist = $env:TMF_FV_DIST,
    [string]$TargetDir = (Join-Path $HOME "tmnf-release\target"),
    [string]$OutDir = (Join-Path $HOME "tmnf-release\out"),
    [string]$Name = "opentmf-windows-x64",
    [string]$Patterns = "",
    [string]$VcRedist = "",
    [int]$Jobs = 3,
    [switch]$SkipBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

if (-not $FvDist -or -not (Test-Path -LiteralPath (Join-Path $FvDist "fv_shim.dll"))) {
    throw "TMF_FV_DIST / -FvDist must point to the folder with fv_shim.dll"
}
$Tree = (Resolve-Path -LiteralPath $Tree).Path
& python -I (Join-Path $Tree "scripts\release\fv_abi.py") (Join-Path $FvDist "fv_shim.dll")
if ($LASTEXITCODE -ne 0) { throw "the physics library does not fit this source" }
if (-not $env:OPENTMF_LIST) {
    Write-Host "WARNING: OPENTMF_LIST is not set. These programs know NO list of public servers; do not release them." -ForegroundColor Yellow
}
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE ".rustup" }

if (-not $SkipBuild) {
    $env:CARGO_TARGET_DIR = $TargetDir
    $env:CARGO_BUILD_JOBS = "$Jobs"
    $env:TMF_FV_DIST = $FvDist
    $env:CARGO_PROFILE_RELEASE_DEBUG = "false"
    $env:CARGO_PROFILE_RELEASE_STRIP = "symbols"
    $env:CARGO_INCREMENTAL = "0"
    $env:RUSTFLAGS = "--remap-path-prefix=$Tree=src --remap-path-prefix=$cargoHome=cargo --remap-path-prefix=$rustupHome=rustup"
    Push-Location -LiteralPath $Tree
    try {
        & cargo build --release --locked -p tmf-client --features fv
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
        # A call of its own: in one call cargo would switch the feature "mods" on for both programs.
        & cargo build --release --locked -p tmf-client-mods --features fv
        if ($LASTEXITCODE -ne 0) { throw "cargo build tmf-client-mods failed ($LASTEXITCODE)" }
        # The client starts render-bench next to itself for the video export.
        & cargo build --release --locked -p tmf-render --features video,fv --bin render-bench
        if ($LASTEXITCODE -ne 0) { throw "cargo build render-bench failed ($LASTEXITCODE)" }
        & cargo build --release --locked -p tmf-launcher
        if ($LASTEXITCODE -ne 0) { throw "cargo build tmf-launcher failed ($LASTEXITCODE)" }
        # The launcher starts the server next to itself (Servers page).
        & cargo build --release --locked -p opentmf-server
        if ($LASTEXITCODE -ne 0) { throw "cargo build opentmf-server failed ($LASTEXITCODE)" }
        # Starts tmf-client-mods next to itself (docs/MAP-MCP.md).
        & cargo build --release --locked -p tmf-map-mcp
        if ($LASTEXITCODE -ne 0) { throw "cargo build tmf-map-mcp failed ($LASTEXITCODE)" }
    } finally {
        Pop-Location
    }
}

$stage = Join-Path $OutDir $Name
if (Test-Path -LiteralPath $stage) { Remove-Item -Recurse -Force -LiteralPath $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

Copy-Item -LiteralPath (Join-Path $TargetDir "release\tmf-client.exe") -Destination $stage
Copy-Item -LiteralPath (Join-Path $TargetDir "release\tmf-client-mods.exe") -Destination $stage
Copy-Item -LiteralPath (Join-Path $TargetDir "release\render-bench.exe") -Destination $stage
Copy-Item -LiteralPath (Join-Path $TargetDir "release\opentmf-server.exe") -Destination $stage
Copy-Item -LiteralPath (Join-Path $TargetDir "release\opentmf-map-mcp.exe") -Destination $stage
# The launcher is the entry point for users: settings, then Play starts tmf-client.exe or tmf-client-mods.exe next to it.
Copy-Item -LiteralPath (Join-Path $TargetDir "release\tmf-launcher.exe") -Destination (Join-Path $stage "OpenTMF.exe")
if ($env:OPENTMF_LIST) {
    foreach ($exe in @("tmf-client.exe", "tmf-client-mods.exe", "opentmf-server.exe")) {
        $text = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes((Join-Path $stage $exe)))
        if (-not $text.Contains($env:OPENTMF_LIST)) { throw "OPENTMF_LIST is set, but not in $exe" }
    }
}
foreach ($dll in @("fv_shim.dll", "libcrypto-3-x64.dll", "z.dll")) {
    Copy-Item -LiteralPath (Join-Path $FvDist $dll) -Destination $stage
}
# The built-in add-ons for other launchers (TM Horizon): list and pictures.
$addons = Join-Path $Tree "crates\tmf-launcher\assets\addons"
Copy-Item -LiteralPath (Join-Path $addons "addons.json") -Destination $stage
New-Item -ItemType Directory -Force -Path (Join-Path $stage "addons") | Out-Null
Copy-Item -Path (Join-Path $addons "*.jpg") -Destination (Join-Path $stage "addons")
foreach ($doc in @("README.md", "CHANGELOG.md", "THIRD_PARTY_LICENSES.md", "LICENSE")) {
    $p = Join-Path $Tree $doc
    if (Test-Path -LiteralPath $p) { Copy-Item -LiteralPath $p -Destination $stage }
}
Copy-Item -Recurse -LiteralPath (Join-Path $Tree "LICENSES") -Destination $stage
# Phone copy tool (double-click Copy-to-Phone.cmd); opentmf.apk is a separate download and not part of the ZIP.
foreach ($f in @("Copy-to-Phone.ps1", "Copy-to-Phone.cmd")) {
    Copy-Item -LiteralPath (Join-Path $Tree "scripts\$f") -Destination $stage
}
# Visual C++ runtime, app-local (permitted by Microsoft's redistribution terms): the client, render-bench and fv_shim.dll
# import VCRUNTIME140/MSVCP140; a clean Windows without the VC++ redistributable would otherwise not start them.
if (-not $VcRedist) {
    $roots = @("${env:ProgramFiles(x86)}\Microsoft Visual Studio", "$env:ProgramFiles\Microsoft Visual Studio")
    $VcRedist = $roots | ForEach-Object { Get-ChildItem -Directory -Path "$_\*\*\VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT" -ErrorAction SilentlyContinue } |
        Sort-Object { [version]($_.FullName -replace '^.*\\Redist\\MSVC\\([\d.]+)\\.*$', '$1') } -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if (-not $VcRedist -or -not (Test-Path -LiteralPath (Join-Path $VcRedist "vcruntime140.dll"))) {
    throw "VC++ runtime folder (Microsoft.VC14x.CRT, x64) not found; pass -VcRedist"
}
foreach ($dll in @("vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll")) {
    Copy-Item -LiteralPath (Join-Path $VcRedist $dll) -Destination $stage
}
$images = Join-Path $Tree "docs\images"
if (Test-Path -LiteralPath $images) {
    New-Item -ItemType Directory -Force -Path (Join-Path $stage "docs") | Out-Null
    Copy-Item -Recurse -LiteralPath $images -Destination (Join-Path $stage "docs")
    # README.md and CHANGELOG.md link to them.
    Copy-Item -Path (Join-Path $Tree "docs\*.md") -Destination (Join-Path $stage "docs")
}

# Latin-1 keeps one char per byte, so string offsets are byte offsets.
$latin1 = [System.Text.Encoding]::GetEncoding(28591)
$userPath = [regex]'(?i)[A-Z]:[\\/]+Users[\\/]+([^\\/\x00"<>|]+)'

foreach ($dll in @("libcrypto-3-x64.dll", "z.dll")) {
    $path = Join-Path $stage $dll
    $bytes = [System.IO.File]::ReadAllBytes($path)
    $text = $latin1.GetString($bytes)
    $n = 0
    foreach ($m in $userPath.Matches($text)) {
        $g = $m.Groups[1]
        for ($i = 0; $i -lt $g.Length; $i++) { $bytes[$g.Index + $i] = [byte][char]'x' }
        $n++
    }
    if ($n -gt 0) {
        [System.IO.File]::WriteAllBytes($path, $bytes)
        Write-Host "neutralised $n build path(s) in $dll"
    }
}

$literals = @()
if ($Patterns) {
    foreach ($line in [System.IO.File]::ReadAllLines($Patterns, [System.Text.Encoding]::UTF8)) {
        if ($line.Trim() -eq "" -or $line.TrimStart().StartsWith("#")) { continue }
        $parts = $line.Split("`t")
        if ($parts[0] -eq "lit" -and $parts.Length -ge 3 -and $parts[2] -eq "-") { $literals += $parts[1] }
    }
}

$bad = 0
foreach ($f in Get-ChildItem -Recurse -File -LiteralPath $stage) {
    $bytes = [System.IO.File]::ReadAllBytes($f.FullName)
    $texts = @($latin1.GetString($bytes), [System.Text.Encoding]::Unicode.GetString($bytes))
    foreach ($t in $texts) {
        foreach ($m in $userPath.Matches($t)) {
            if ($m.Groups[1].Value -notmatch '^(x+|<user>|Public|Default)$') {
                Write-Host "USER PATH in $($f.Name) at offset $($m.Index)"
                $bad++
            }
        }
        foreach ($lit in $literals) {
            if ($t.IndexOf($lit, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                Write-Host "PRIVATE LITERAL in $($f.Name)"
                $bad++
            }
        }
    }
    if ($f.Extension -eq ".pdb") { Write-Host "PDB in package: $($f.Name)"; $bad++ }
}
if ($bad -gt 0) { throw "$bad private finding(s) in the package; nothing zipped" }

$zip = Join-Path $OutDir "$Name.zip"
if (Test-Path -LiteralPath $zip) { Remove-Item -Force -LiteralPath $zip }
# Compress-Archive (5.1) writes "\" as separator; ZIP entries must use "/" (unzip warns, Linux/macOS keep the "\" in names).
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [System.IO.Compression.ZipFile]::Open($zip, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    $root = $stage.TrimEnd([char]92, [char]47)
    foreach ($f in Get-ChildItem -Recurse -File -LiteralPath $stage) {
        $entry = $f.FullName.Substring($root.Length + 1).Replace([string][char]92, '/')
        [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $f.FullName, $entry, [System.IO.Compression.CompressionLevel]::Optimal)
    }
} finally {
    $archive.Dispose()
}
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
Set-Content -LiteralPath "$zip.sha256" -Value "$hash  $Name.zip" -Encoding ascii
Write-Host "ZIP: $zip ($([math]::Round((Get-Item -LiteralPath $zip).Length / 1MB, 1)) MB)"
Write-Host "SHA-256: $hash"
