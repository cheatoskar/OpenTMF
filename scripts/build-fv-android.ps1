#Requires -Version 5.1
<#
.SYNOPSIS
  Baut ForeverValidator (schlank, nur CPU) plus den C-Shim libfv_shim.so für Android (NDK-clang, Windows-Host).

.DESCRIPTION
  Ableitung von scripts/build-fv.ps1 (Patches, FV-Stand) und scripts/build-fv-aarch64.sh (-ffp-contract=off).
  Voraussetzungen: Android-SDK mit NDK und CMake-Paket (sdkmanager "ndk;<ver>" "cmake;<ver>"), statische
  OpenSSL-libcrypto je ABI aus scripts/build-openssl-android.sh (zlib liefert das NDK-Sysroot).
  libc++ wird statisch eingebunden (ANDROID_STL=c++_static), die .so braucht nur Systembibliotheken.
  Ergebnis (TMF_FV_DIST für cargo --target <abi>-linux-android):
    <BuildDir>\<Abi>\dist\libfv_shim.so, fv_shim.h

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-fv-android.ps1 -Abi arm64-v8a
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-fv-android.ps1 -Abi x86_64
#>
[CmdletBinding()]
param(
    [ValidateSet("arm64-v8a", "x86_64")]
    [string]$Abi = "arm64-v8a",
    [string]$BuildDir = "$env:LOCALAPPDATA\tmnf-fv-build\android",
    [string]$FvSource = $env:FV_SOURCE_DIR,
    [string]$Sdk = $(if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }),
    [string]$Ndk = "",
    # Folder with <Abi>\lib\libcrypto.a and <Abi>\include (scripts/build-openssl-android.sh --out).
    [string]$DepsRoot = "$env:LOCALAPPDATA\tmnf-android-deps",
    [int]$Api = 28,
    [int]$Jobs = 4,
    [switch]$Clean
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
$ShimSource = Join-Path $RepoRoot "cpp\fv_shim"
if (-not $Ndk) {
    $Ndk = (Get-ChildItem -Directory (Join-Path $Sdk "ndk") | Sort-Object { [version]$_.Name } | Select-Object -Last 1).FullName
}
$CMakeDir = (Get-ChildItem -Directory (Join-Path $Sdk "cmake") | Sort-Object { [version]$_.Name } | Select-Object -Last 1).FullName
$CMake = Join-Path $CMakeDir "bin\cmake.exe"
$Ninja = Join-Path $CMakeDir "bin\ninja.exe"
$Toolchain = Join-Path $Ndk "build\cmake\android.toolchain.cmake"
$Deps = Join-Path $DepsRoot $Abi
$AbiBuild = Join-Path $BuildDir $Abi

foreach ($p in @($CMake, $Ninja, $Toolchain, (Join-Path $FvSource "CMakeLists.txt"),
                 (Join-Path $Deps "lib\libcrypto.a"), (Join-Path $Deps "include\openssl\evp.h"))) {
    if (-not (Test-Path -LiteralPath $p)) { throw "Fehlt: $p" }
}

if ($Clean -and (Test-Path -LiteralPath $AbiBuild)) {
    Remove-Item -Recurse -Force -LiteralPath $AbiBuild
}
New-Item -ItemType Directory -Force -Path $AbiBuild | Out-Null

function Invoke-Checked([string]$Exe, [string[]]$ArgList) {
    Write-Host ">> $Exe $($ArgList -join ' ')"
    & $Exe @ArgList
    if ($LASTEXITCODE -ne 0) { throw "Fehlgeschlagen (Exit $LASTEXITCODE): $Exe" }
}

# Patched FV copy shared by both ABIs (same patches and stamp as build-fv.ps1).
$patches = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot "cpp\fv_patches") -Filter "*.patch" -ErrorAction SilentlyContinue | Sort-Object Name)
if ($patches.Count -gt 0) {
    $fvHead = (& git -C $FvSource rev-parse HEAD 2>$null)
    if ($LASTEXITCODE -ne 0 -or -not $fvHead) { $fvHead = "unknown" }
    $stampText = ($fvHead, (($patches | ForEach-Object { (Get-FileHash -LiteralPath $_.FullName).Hash }) -join ",")) -join ";"
    $patchedSrc = Join-Path $BuildDir "fv-src"
    $stampFile = Join-Path $patchedSrc ".tmnf-patched"
    if (-not (Test-Path -LiteralPath $stampFile) -or ((Get-Content -LiteralPath $stampFile -Raw).Trim() -ne $stampText)) {
        Write-Host "Patche ForeverValidator-Kopie: $patchedSrc"
        if (Test-Path -LiteralPath $patchedSrc) { Remove-Item -Recurse -Force -LiteralPath $patchedSrc }
        & robocopy $FvSource $patchedSrc /E /XD .git build /NFL /NDL /NJH /NJS /NP | Out-Null
        if ($LASTEXITCODE -ge 8) { throw "robocopy fehlgeschlagen (Exit $LASTEXITCODE)" }
        foreach ($patch in $patches) {
            & git -C $patchedSrc apply --whitespace=nowarn $patch.FullName
            if ($LASTEXITCODE -ne 0) { throw "Patch nicht anwendbar: $($patch.Name)" }
        }
        Set-Content -LiteralPath $stampFile -Value $stampText -Encoding ascii
    }
    $FvSource = $patchedSrc
}

$fwd = { param($p) $p -replace "\\", "/" }
if (-not (Test-Path -LiteralPath (Join-Path $AbiBuild "CMakeCache.txt"))) {
    Invoke-Checked $CMake @(
        "-S", (& $fwd $ShimSource),
        "-B", (& $fwd $AbiBuild),
        "-G", "Ninja",
        "-DCMAKE_MAKE_PROGRAM=$(& $fwd $Ninja)",
        "-DCMAKE_BUILD_TYPE=Release",
        "-DCMAKE_TOOLCHAIN_FILE=$(& $fwd $Toolchain)",
        "-DANDROID_ABI=$Abi",
        "-DANDROID_PLATFORM=android-$Api",
        "-DANDROID_STL=c++_static",
        "-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON",
        # Mandatory on ARM64: clang contracts a*b+c into fmadd by default, which changes the physics.
        "-DCMAKE_C_FLAGS=-ffp-contract=off",
        "-DCMAKE_CXX_FLAGS=-ffp-contract=off",
        "-DCMAKE_SHARED_LINKER_FLAGS=-Wl,-z,max-page-size=16384",
        "-DFV_SOURCE_DIR=$(& $fwd $FvSource)",
        "-DCMAKE_FIND_ROOT_PATH=$(& $fwd $Deps)",
        "-DOPENSSL_ROOT_DIR=$(& $fwd $Deps)",
        "-DOPENSSL_USE_STATIC_LIBS=ON",
        "-DOPENSSL_INCLUDE_DIR=$(& $fwd (Join-Path $Deps 'include'))",
        "-DOPENSSL_CRYPTO_LIBRARY=$(& $fwd (Join-Path $Deps 'lib\libcrypto.a'))",
        "-DOPENSSL_SSL_LIBRARY=$(& $fwd (Join-Path $Deps 'lib\libssl.a'))"
    )
}

Invoke-Checked $CMake @("--build", (& $fwd $AbiBuild), "--target", "fv_shim", "--parallel", "$Jobs")

$dist = Join-Path $AbiBuild "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Copy-Item -Force (Join-Path $AbiBuild "libfv_shim.so") $dist
Copy-Item -Force (Join-Path $ShimSource "fv_shim.h") $dist
Write-Host "Fertig: $dist"
Get-ChildItem $dist | Format-Table Name, Length -AutoSize | Out-String | Write-Host
