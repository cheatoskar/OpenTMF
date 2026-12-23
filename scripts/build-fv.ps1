#Requires -Version 5.1
<#
.SYNOPSIS
  Builds ForeverValidator (slim, CPU only) plus the C shim fv_shim.dll into BuildDir (default: %LOCALAPPDATA%\tmnf-fv-build).

.DESCRIPTION
  Release, clang-cl + Ninja from the VS Build Tools, CUDA/HIP/Vulkan off, no tests.
  Result (read by crates/tmf-physics-sys/build.rs):
    <BuildDir>\dist\fv_shim.dll, fv_shim.lib, fv_shim.h
    <BuildDir>\dist\libcrypto-3-x64.dll, z.dll   (runtime dependencies of FV)

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-fv.ps1
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-fv.ps1 -Target forevervalidator_native
#>
[CmdletBinding()]
param(
    [string]$BuildDir = $(if ($env:TMF_FV_BUILD_DIR) { $env:TMF_FV_BUILD_DIR } else { Join-Path (Split-Path -Parent $PSScriptRoot) "target\fv-build" }),
    [string]$FvSource = $env:FV_SOURCE_DIR,
    # OpenSSL (crypto) and zlib, needed by FV; taken from an existing vcpkg tree (read only).
    [string]$DepsRoot = $env:FV_DEPS_ROOT,
    [string]$VsRoot = "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools",
    # Another clang-cl than the one of the Build Tools (a copied LLVM folder).
    [string]$ClangCl = "",
    [string]$Target = "fv_shim",
    [int]$Jobs = [Environment]::ProcessorCount,
    [switch]$Clean,
    # Debug info (no codegen change) so TMF_FV_SAMPLE can name functions; use a separate -BuildDir.
    [switch]$Symbols
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
$ShimSource = Join-Path $RepoRoot "cpp\fv_shim"
$Vcvars = Join-Path $VsRoot "VC\Auxiliary\Build\vcvars64.bat"
$CMake = Join-Path $VsRoot "Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe"
$Ninja = Join-Path $VsRoot "Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe"
if (-not $ClangCl) { $ClangCl = Join-Path $VsRoot "VC\Tools\Llvm\x64\bin\clang-cl.exe" }

foreach ($p in @($Vcvars, $CMake, $Ninja, $ClangCl, (Join-Path $FvSource "CMakeLists.txt"),
                 (Join-Path $DepsRoot "lib\libcrypto.lib"), (Join-Path $DepsRoot "lib\z.lib"))) {
    if (-not (Test-Path -LiteralPath $p)) { throw "Missing: $p" }
}

if ($Clean -and (Test-Path -LiteralPath $BuildDir)) {
    Write-Host "Deleting $BuildDir"
    Remove-Item -Recurse -Force -LiteralPath $BuildDir
}
New-Item -ItemType Directory -Force -Path $BuildDir | Out-Null
if ($Symbols) {
    $env:CXXFLAGS = "/Z7"
    $env:CFLAGS = "/Z7"
    $env:LDFLAGS = "/DEBUG"
}

# Take over the compiler environment of vcvars64.bat.
Write-Host "Loading the compiler environment from vcvars64.bat"
$envDump = & cmd.exe /c "`"$Vcvars`" >nul 2>&1 && set"
if ($LASTEXITCODE -ne 0) { throw "vcvars64.bat failed" }
foreach ($line in $envDump) {
    $i = $line.IndexOf("=")
    if ($i -gt 0) { [Environment]::SetEnvironmentVariable($line.Substring(0, $i), $line.Substring($i + 1)) }
}

function Invoke-Checked([string]$Exe, [string[]]$ArgList) {
    Write-Host ">> $Exe $($ArgList -join ' ')"
    & $Exe @ArgList
    if ($LASTEXITCODE -ne 0) { throw "Fehlgeschlagen (Exit $LASTEXITCODE): $Exe" }
}

# FV is built from a patched copy (cpp/fv_patches/*.patch: pure speed-ups, no change to any result), made once per
# BuildDir and again whenever FV's HEAD or a patch changes. A BuildDir configured against another source tree needs -Clean.
$patches = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot "cpp\fv_patches") -Filter "*.patch" -ErrorAction SilentlyContinue | Sort-Object Name)
if ($patches.Count -gt 0) {
    $fvHead = (& git -C $FvSource rev-parse HEAD 2>$null)
    if ($LASTEXITCODE -ne 0 -or -not $fvHead) { $fvHead = "unknown" }
    $stampText = ($fvHead, (($patches | ForEach-Object { (Get-FileHash -LiteralPath $_.FullName).Hash }) -join ",")) -join ";"
    $patchedSrc = Join-Path $BuildDir "fv-src"
    $stampFile = Join-Path $patchedSrc ".tmnf-patched"
    if (-not (Test-Path -LiteralPath $stampFile) -or ((Get-Content -LiteralPath $stampFile -Raw).Trim() -ne $stampText)) {
        Write-Host "Patching the ForeverValidator copy: $patchedSrc"
        if (Test-Path -LiteralPath $patchedSrc) { Remove-Item -Recurse -Force -LiteralPath $patchedSrc }
        & robocopy $FvSource $patchedSrc /E /XD .git build /NFL /NDL /NJH /NJS /NP | Out-Null
        if ($LASTEXITCODE -ge 8) { throw "robocopy failed (exit $LASTEXITCODE)" }
        foreach ($patch in $patches) {
            & git -C $patchedSrc apply --whitespace=nowarn $patch.FullName
            if ($LASTEXITCODE -ne 0) { throw "Patch does not apply: $($patch.Name)" }
        }
        Set-Content -LiteralPath $stampFile -Value $stampText -Encoding ascii
    }
    $FvSource = $patchedSrc
}

$fwd = { param($p) $p -replace "\\", "/" }
if (-not (Test-Path -LiteralPath (Join-Path $BuildDir "CMakeCache.txt"))) {
    Invoke-Checked $CMake @(
        "-S", (& $fwd $ShimSource),
        "-B", (& $fwd $BuildDir),
        "-G", "Ninja",
        "-DCMAKE_MAKE_PROGRAM=$(& $fwd $Ninja)",
        "-DCMAKE_BUILD_TYPE=Release",
        "-DCMAKE_CXX_COMPILER=$(& $fwd $ClangCl)",
        "-DFV_SOURCE_DIR=$(& $fwd $FvSource)",
        "-DOPENSSL_ROOT_DIR=$(& $fwd $DepsRoot)",
        "-DOPENSSL_USE_STATIC_LIBS=OFF",
        "-DZLIB_ROOT=$(& $fwd $DepsRoot)",
        "-DCMAKE_INSTALL_PREFIX=$(& $fwd (Join-Path $BuildDir 'dist'))"
    )
}

Invoke-Checked $CMake @("--build", (& $fwd $BuildDir), "--target", $Target, "--parallel", "$Jobs")

if ($Target -eq "fv_shim") {
    $dist = Join-Path $BuildDir "dist"
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    Copy-Item -Force (Join-Path $BuildDir "fv_shim.dll") $dist
    Copy-Item -Force (Join-Path $BuildDir "fv_shim.lib") $dist
    Copy-Item -Force (Join-Path $ShimSource "fv_shim.h") $dist
    foreach ($dll in @("libcrypto-3-x64.dll", "z.dll")) {
        Copy-Item -Force (Join-Path $DepsRoot "bin\$dll") $dist
    }
    Write-Host "Fertig: $dist"
    Get-ChildItem $dist | Format-Table Name, Length -AutoSize | Out-String | Write-Host
}
