<#
.SYNOPSIS
Copies your OWN TrackMania game files from this PC to the OpenTMF app on a USB-connected Android phone (via adb).

.DESCRIPTION
Finds your TrackMania United Forever / Nations Forever installs, lets you pick one, and copies Packs and GameData to
/sdcard/Android/data/<package>/files/<TmUnitedForever|TmNationsForever>, the folder the app reads. Optionally installs
opentmf.apk first. Nothing is downloaded except, if you agree, Google's official Android platform-tools (adb).
GameData\Highlands, Painter and Skins are optional and skipped unless -IncludeOptional is given.

An install counts as valid when Packs\packlist.dat and the GameData folder exist. It is United when Packs contains
any environment pack besides Stadium (Alpine, Bay, Coast, Island, Rally, Speed); Nations has only Stadium.pak.

Double-click Copy-to-Phone.cmd (next to this file) for the guided way.

.PARAMETER ApkPath
APK to install first. Default: opentmf.apk next to this script or in your Downloads folder (you are asked).

.PARAMETER GameDir
Game folder (containing Packs and GameData) or its Packs folder. Default: search and show a menu.

.PARAMETER Package
Android package name. Default: opentmf.app.

.PARAMETER AdbPath
adb.exe or the folder containing it. Default: search PATH, ANDROID_HOME, the Android SDK, a platform-tools folder here.

.PARAMETER Serial
Device serial number, for when more than one device is connected.

.PARAMETER SkipApk
Do not install or check the APK.

.PARAMETER SkipData
Do not copy game data (install the APK only).

.PARAMETER IncludeOptional
Also copy GameData\Highlands, Painter and Skins.

.PARAMETER DryRun
Search, verify, find adb and list devices, print what would be copied and where. Writes nothing.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/Copy-to-Phone.ps1

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/Copy-to-Phone.ps1 -SkipApk -GameDir "D:/Games/TmUnitedForever"

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/Copy-to-Phone.ps1 -ApkPath C:/path/to/opentmf.apk -DryRun
#>
# Messages are ASCII on purpose (Windows PowerShell 5.1 reads BOM-less files as ANSI).

param(
    [string]$ApkPath,
    [string]$GameDir,
    [string]$Package = "opentmf.app",
    [string]$AdbPath,
    [string]$Serial,
    [switch]$SkipApk,
    [switch]$SkipData,
    [switch]$IncludeOptional,
    [switch]$DryRun
)

$ErrorActionPreference = "Continue"
$scriptDir = $PSScriptRoot
if (-not $scriptDir) { $scriptDir = (Get-Location).Path }
$optional = @("Highlands", "Painter", "Skins")
$gameFolders = @("TmUnitedForever", "TmNationsForever")
$nonStadium = @("Alpine.pak", "Bay.pak", "Coast.pak", "Island.pak", "Rally.pak", "Speed.pak")

function Stop-Script([string]$msg) {
    Write-Host ""
    Write-Host "ERROR: $msg" -ForegroundColor Red
    exit 1
}

# Returns $null at end of input, so piped or closed stdin never loops forever.
function Read-Line([string]$prompt) {
    try {
        $r = Read-Host $prompt
    } catch {
        return $null
    }
    if ($null -eq $r) { return $null }
    return $r.Trim()
}

function Confirm-YesNo([string]$question) {
    while ($true) {
        $a = Read-Line "$question [y/n]"
        if ($null -eq $a) { return $false }
        if ($a -match "^(y|yes|j|ja)$") { return $true }
        if ($a -match "^(n|no|nein)$") { return $false }
    }
}

function Format-Gb([int64]$bytes) {
    return ([double]$bytes / 1GB).ToString("0.0", [System.Globalization.CultureInfo]::InvariantCulture) + " GB"
}

function Get-FolderBytes([string]$path) {
    $m = Get-ChildItem -LiteralPath $path -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object -Property Length -Sum
    if ($null -eq $m.Sum) { return [int64]0 }
    return [int64]$m.Sum
}

# --- game install discovery -------------------------------------------------------------------------------------

# Mirrors the Windows part of crates/tmf-paths (Program Files, Steam libraries); registry and other drives are extra.
function Get-GameCandidates {
    $c = New-Object System.Collections.ArrayList
    $pfs = @(${env:ProgramFiles(x86)}, $env:ProgramFiles, $env:ProgramW6432) | Where-Object { $_ }
    foreach ($pf in $pfs) {
        foreach ($g in $gameFolders) { [void]$c.Add((Join-Path $pf $g)) }
    }
    foreach ($d in [System.IO.DriveInfo]::GetDrives()) {
        if ($d.DriveType -ne "Fixed" -or -not $d.IsReady) { continue }
        $root = $d.RootDirectory.FullName
        foreach ($g in $gameFolders) {
            [void]$c.Add((Join-Path $root $g))
            [void]$c.Add((Join-Path (Join-Path $root "Games") $g))
            [void]$c.Add((Join-Path (Join-Path $root "Program Files (x86)") $g))
            [void]$c.Add((Join-Path (Join-Path $root "Program Files") $g))
        }
    }

    $uninstall = @(
        "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"
    )
    foreach ($key in $uninstall) {
        Get-ChildItem -Path $key -ErrorAction SilentlyContinue | ForEach-Object {
            $p = Get-ItemProperty -LiteralPath $_.PSPath -ErrorAction SilentlyContinue
            if ($p -and $p.DisplayName -match "TmUnited|TmNations|TrackMania" -and $p.InstallLocation) {
                [void]$c.Add(([string]$p.InstallLocation).Trim('"'))
            }
        }
    }

    $steamRoots = New-Object System.Collections.ArrayList
    foreach ($k in @(
            @("HKCU:\Software\Valve\Steam", "SteamPath"),
            @("HKLM:\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
            @("HKLM:\SOFTWARE\Valve\Steam", "InstallPath"))) {
        $v = (Get-ItemProperty -Path $k[0] -ErrorAction SilentlyContinue).($k[1])
        if ($v) { [void]$steamRoots.Add([string]$v) }
    }
    if (${env:ProgramFiles(x86)}) { [void]$steamRoots.Add((Join-Path ${env:ProgramFiles(x86)} "Steam")) }
    $libs = New-Object System.Collections.ArrayList
    foreach ($root in $steamRoots) {
        [void]$libs.Add($root)
        $vdf = Join-Path $root "steamapps\libraryfolders.vdf"
        if (Test-Path -LiteralPath $vdf -PathType Leaf) {
            $text = Get-Content -LiteralPath $vdf -Raw -ErrorAction SilentlyContinue
            foreach ($m in [regex]::Matches([string]$text, '"path"\s+"([^"]+)"')) {
                [void]$libs.Add($m.Groups[1].Value.Replace('\\', '\'))
            }
        }
    }
    foreach ($lib in $libs) {
        $common = Join-Path $lib "steamapps\common"
        if (Test-Path -LiteralPath $common -PathType Container) {
            Get-ChildItem -LiteralPath $common -Directory -ErrorAction SilentlyContinue |
                Where-Object { $_.Name -like "trackmania*" } | ForEach-Object { [void]$c.Add($_.FullName) }
        }
    }
    return $c
}

# Accepts the game folder or its Packs folder. Returns an object with .Error set when it is not a valid install.
function Test-GameDir([string]$path) {
    $r = [pscustomobject]@{ Path = $null; Packs = $null; GameData = $null; Kind = $null; Folder = $null; Bytes = [int64]0; Error = $null }
    if (-not $path) { $r.Error = "No path given."; return $r }
    $path = $path.Trim().Trim('"')
    try { $full = [System.IO.Path]::GetFullPath($path).TrimEnd('\') } catch { $r.Error = "Not a valid path: $path"; return $r }
    if (-not (Test-Path -LiteralPath $full -PathType Container)) { $r.Error = "Folder not found: $full"; return $r }
    if ((Split-Path -Leaf $full) -ieq "Packs" -and (Test-Path -LiteralPath (Join-Path $full "packlist.dat") -PathType Leaf)) {
        $full = Split-Path -Parent $full
    }
    $packs = Join-Path $full "Packs"
    $gd = Join-Path $full "GameData"
    if (-not (Test-Path -LiteralPath (Join-Path $packs "packlist.dat") -PathType Leaf)) {
        $r.Error = "Packs\packlist.dat is missing in '$full'. Pick the folder that contains 'Packs' and 'GameData'."
        return $r
    }
    if (-not (Test-Path -LiteralPath $gd -PathType Container)) { $r.Error = "The GameData folder is missing in '$full'."; return $r }
    $paks = @(Get-ChildItem -LiteralPath $packs -File -Filter "*.pak" -ErrorAction SilentlyContinue | ForEach-Object { $_.Name.ToLowerInvariant() })
    $isUnited = $false
    foreach ($n in $nonStadium) { if ($paks -contains $n.ToLowerInvariant()) { $isUnited = $true } }
    if ($isUnited) {
        $r.Kind = "United"; $r.Folder = "TmUnitedForever"
    } elseif ($paks -contains "stadium.pak") {
        $r.Kind = "Nations"; $r.Folder = "TmNationsForever"
    } else {
        $r.Kind = "Unknown"; $r.Folder = "TmUnitedForever"
    }
    $r.Path = $full; $r.Packs = $packs; $r.GameData = $gd
    return $r
}

function Select-GameInstall {
    Write-Host "Searching for TrackMania installs ..."
    $seen = @{}
    $found = New-Object System.Collections.ArrayList
    foreach ($cand in (Get-GameCandidates)) {
        $info = Test-GameDir $cand
        if ($info.Error) { continue }
        $key = $info.Path.ToLowerInvariant()
        if ($seen.ContainsKey($key)) { continue }
        $seen[$key] = $true
        $info.Bytes = (Get-FolderBytes $info.Packs) + (Get-FolderBytes $info.GameData)
        [void]$found.Add($info)
    }
    while ($true) {
        Write-Host ""
        if ($found.Count -eq 0) { Write-Host "No TrackMania install was found automatically." -ForegroundColor Yellow }
        else { Write-Host "Found these installs (Packs + GameData):" }
        for ($i = 0; $i -lt $found.Count; $i++) {
            $f = $found[$i]
            Write-Host ("  [{0}] {1,-8} {2}  ({3})" -f ($i + 1), $f.Kind, $f.Path, (Format-Gb $f.Bytes))
        }
        Write-Host "  [m] Enter a path manually"
        Write-Host "  [q] Quit"
        $a = Read-Line "Your choice"
        if ($null -eq $a -or $a -ieq "q") { exit 0 }
        if ($a -ieq "m") {
            $p = Read-Line "Path to the game folder (the one with 'Packs' and 'GameData'), or to its Packs folder"
            if ($null -eq $p -or $p -eq "") { continue }
            $info = Test-GameDir $p
            if ($info.Error) { Write-Host $info.Error -ForegroundColor Yellow; continue }
            $info.Bytes = (Get-FolderBytes $info.Packs) + (Get-FolderBytes $info.GameData)
            return $info
        }
        $n = 0
        if ([int]::TryParse($a, [ref]$n) -and $n -ge 1 -and $n -le $found.Count) { return $found[$n - 1] }
        Write-Host "Please type a number from the list, m or q." -ForegroundColor Yellow
    }
}

# --- adb --------------------------------------------------------------------------------------------------------

function Find-Adb {
    if ($AdbPath) {
        if (Test-Path -LiteralPath $AdbPath -PathType Leaf) { return $AdbPath }
        $c = Join-Path $AdbPath "adb.exe"
        if (Test-Path -LiteralPath $c -PathType Leaf) { return $c }
        Stop-Script "adb not found at '$AdbPath'."
    }
    $cmd = Get-Command adb -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $roots = @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT)
    if ($env:LOCALAPPDATA) { $roots += (Join-Path $env:LOCALAPPDATA "Android\Sdk") }
    foreach ($root in $roots) {
        if ($root) {
            $c = Join-Path $root "platform-tools\adb.exe"
            if (Test-Path -LiteralPath $c -PathType Leaf) { return $c }
        }
    }
    $local = Join-Path $scriptDir "platform-tools\adb.exe"
    if (Test-Path -LiteralPath $local -PathType Leaf) { return $local }
    return $null
}

function Install-PlatformTools {
    $url = "https://dl.google.com/android/repository/platform-tools-latest-windows.zip"
    $zip = Join-Path ([System.IO.Path]::GetTempPath()) "opentmf-platform-tools.zip"
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        Write-Host "Downloading $url ..."
        Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
        Write-Host "Extracting to $scriptDir ..."
        Expand-Archive -LiteralPath $zip -DestinationPath $scriptDir -Force
    } catch {
        Stop-Script ("Could not download or extract the platform-tools: $($_.Exception.Message)`n" +
            "Download them by hand from developer.android.com/tools/releases/platform-tools, unzip them and run this tool again.")
    } finally {
        if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force -ErrorAction SilentlyContinue }
    }
    $exe = Join-Path $scriptDir "platform-tools\adb.exe"
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { Stop-Script "The download did not contain adb.exe." }
    return $exe
}

function Get-AdbDevices {
    $out = @(& $adb devices -l)
    $list = @()
    foreach ($line in $out) {
        if ($line -match '^(\S+)\s+(device|unauthorized|offline|authorizing|recovery|sideload|no permissions)\b(.*)$') {
            $sn = $Matches[1]; $st = $Matches[2]; $rest = $Matches[3]
            $model = ""
            if ($rest -match 'model:(\S+)') { $model = $Matches[1] }
            $list += [pscustomobject]@{ Serial = $sn; State = $st; Model = $model }
        }
    }
    if ($Serial) { $list = @($list | Where-Object { $_.Serial -eq $Serial }) }
    return $list
}

function Write-DeviceHelp {
    Write-Host ""
    Write-Host "No usable phone found. Please do this on the phone:" -ForegroundColor Yellow
    Write-Host "  1. Settings > About phone > Software information: tap 'Build number' 7 times (turns on Developer options)."
    Write-Host "  2. Settings > Developer options: turn on 'USB debugging'."
    Write-Host "  3. Connect the phone to this PC with a USB data cable and unlock it."
    Write-Host "  4. Accept the 'Allow USB debugging?' (RSA key) prompt on the phone, ideally with 'Always allow'."
    Write-Host "  If the phone asks for the USB mode, choose 'File transfer'. USB tethering is NOT needed."
}

# Returns the serial of the chosen phone, or $null in a dry run without a ready phone.
function Select-Device {
    while ($true) {
        $devs = @(Get-AdbDevices)
        $ready = @($devs | Where-Object { $_.State -eq "device" })
        if ($ready.Count -eq 1) { return $ready[0].Serial }
        if ($ready.Count -gt 1) {
            Write-Host ""
            Write-Host "More than one phone is connected:"
            for ($i = 0; $i -lt $ready.Count; $i++) {
                Write-Host ("  [{0}] {1}  {2}" -f ($i + 1), $ready[$i].Serial, $ready[$i].Model)
            }
            $a = Read-Line "Which one? (number, q = quit)"
            if ($null -eq $a -or $a -ieq "q") { exit 0 }
            $n = 0
            if ([int]::TryParse($a, [ref]$n) -and $n -ge 1 -and $n -le $ready.Count) { return $ready[$n - 1].Serial }
            continue
        }
        foreach ($d in $devs) {
            if ($d.State -eq "unauthorized") {
                Write-Host "Phone $($d.Serial) is 'unauthorized': unlock it and accept the USB debugging prompt." -ForegroundColor Yellow
            } else {
                Write-Host "Phone $($d.Serial) is '$($d.State)'." -ForegroundColor Yellow
            }
        }
        Write-DeviceHelp
        if ($DryRun) {
            Write-Host "(dry run: continuing without a phone)"
            return $null
        }
        $a = Read-Line "Press Enter to check again, or type q to quit"
        if ($null -eq $a -or $a -ieq "q") { exit 0 }
    }
}

# Free space on /sdcard in bytes, or $null when the output cannot be understood.
function Get-PhoneFreeBytes {
    $out = @(& $adb @adbArgs shell df -k /sdcard 2>$null)
    if ($out.Count -eq 0) { $out = @(& $adb @adbArgs shell df /sdcard 2>$null) }
    if ($out.Count -lt 2) { return $null }
    $tokens = ((@($out | Select-Object -Skip 1)) -join " ").Split(@(" ", "`t"), [System.StringSplitOptions]::RemoveEmptyEntries)
    for ($i = 1; $i -lt $tokens.Count; $i++) {
        if ($tokens[$i] -match '^\d+%$' -and $tokens[$i - 1] -match '^\d+$') {
            return [int64]$tokens[$i - 1] * 1024
        }
    }
    return $null
}

function Test-PhonePackage {
    $out = @(& $adb @adbArgs shell pm list packages $Package 2>$null)
    foreach ($l in $out) { if ($l.Trim() -eq "package:$Package") { return $true } }
    return $false
}

function Find-DefaultApk {
    $dirs = @($scriptDir)
    if ($env:USERPROFILE) { $dirs += (Join-Path $env:USERPROFILE "Downloads") }
    foreach ($d in $dirs) {
        $c = Join-Path $d "opentmf.apk"
        if (Test-Path -LiteralPath $c -PathType Leaf) { return $c }
    }
    return $null
}

function Install-Apk([string]$apk) {
    Write-Host "Installing $apk ..."
    $out = @(& $adb @adbArgs install -r $apk)
    $out | ForEach-Object { Write-Host "  $_" }
    if ($LASTEXITCODE -ne 0 -or -not ($out -match "Success")) {
        if ($out -match "INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
            Stop-Script ("The same app with a different signature is installed on the phone. Uninstall the old version " +
                "(WARNING: this also deletes the app folder with the game data), then run this tool again.")
        }
        Stop-Script "adb install failed (see message above)."
    }
}

# =====================================================================================================================

Write-Host "OpenTMF: copy your TrackMania game files to your Android phone"
if ($DryRun) { Write-Host "DRY RUN: nothing will be written, installed or downloaded." -ForegroundColor Cyan }
Write-Host ""

# --- 1. game folder ---------------------------------------------------------------------------------------------
$game = $null
$toCopy = [int64]0
if (-not $SkipData) {
    if ($GameDir) {
        $game = Test-GameDir $GameDir
        if ($game.Error) { Stop-Script $game.Error }
        $game.Bytes = (Get-FolderBytes $game.Packs) + (Get-FolderBytes $game.GameData)
    } else {
        $game = Select-GameInstall
    }
    $toCopy = (Get-FolderBytes $game.Packs)
    foreach ($item in Get-ChildItem -LiteralPath $game.GameData -Force -ErrorAction SilentlyContinue) {
        if ((-not $IncludeOptional) -and $item.PSIsContainer -and ($optional -contains $item.Name)) { continue }
        if ($item.PSIsContainer) { $toCopy += Get-FolderBytes $item.FullName } else { $toCopy += $item.Length }
    }
    Write-Host ""
    Write-Host "Game install: $($game.Kind) at $($game.Path)"
    if ($game.Kind -eq "Unknown") {
        Write-Host "  Packs holds neither Stadium.pak nor the other environment packs; treating it as United." -ForegroundColor Yellow
    }
    Write-Host "  To copy: $(Format-Gb $toCopy)"
    if (-not $IncludeOptional) { Write-Host "  (GameData\Highlands, Painter and Skins are skipped; -IncludeOptional copies them)" }
}

# --- 2. adb -----------------------------------------------------------------------------------------------------
$adb = Find-Adb
if (-not $adb) {
    Write-Host ""
    Write-Host "adb (Android Debug Bridge) was not found on this PC." -ForegroundColor Yellow
    Write-Host "It is the small tool from Google that talks to the phone over USB."
    Write-Host "I can download Google's official 'platform-tools' (about 10 MB) from dl.google.com into:"
    Write-Host "  $(Join-Path $scriptDir 'platform-tools')"
    if ($DryRun) {
        Write-Host "(dry run: would ask now and download only after a yes; continuing without adb)"
    } else {
        if (-not (Confirm-YesNo "Download it now?")) {
            Stop-Script ("adb is needed. Download the 'SDK Platform-Tools for Windows' from developer.android.com/tools/releases/platform-tools, " +
                "unzip them next to this tool in a folder named 'platform-tools', and run this tool again.")
        }
        $adb = Install-PlatformTools
    }
}
$adbArgs = @()
$target = $null
$serialPicked = $null
if ($adb) {
    Write-Host "adb: $adb"
    # No pipe here: the adb daemon would inherit it and the pipeline would never end.
    Start-Process -FilePath $adb -ArgumentList "start-server" -WindowStyle Hidden -Wait

    # --- 3. phone -----------------------------------------------------------------------------------------------
    $serialPicked = Select-Device
    if ($serialPicked) {
        $adbArgs = @("-s", $serialPicked)
        Write-Host "Phone: $serialPicked"
    }
}

if ($game) { $target = "/sdcard/Android/data/$Package/files/$($game.Folder)" }

# --- 4. app on the phone ----------------------------------------------------------------------------------------
if ($serialPicked -and -not $SkipApk) {
    $apk = $ApkPath
    $ask = $false
    if ($apk) {
        if (-not (Test-Path -LiteralPath $apk -PathType Leaf)) { Stop-Script "APK not found: $apk" }
    } else {
        $apk = Find-DefaultApk
        $ask = $true
    }
    $install = $false
    if ($apk) {
        if ($DryRun) { Write-Host "Would install the app: $apk"; $install = $false }
        elseif ($ask) { $install = Confirm-YesNo "Found $apk. Install or update the OpenTMF app on the phone now?" }
        else { $install = $true }
    }
    if ($install) {
        Install-Apk $apk
    } elseif (-not (Test-PhonePackage)) {
        if ($DryRun) {
            Write-Host "The OpenTMF app ($Package) is not installed on the phone yet." -ForegroundColor Yellow
        } else {
            Write-Host ""
            Write-Host "The OpenTMF app ($Package) is not installed on the phone." -ForegroundColor Yellow
            Write-Host "Install opentmf.apk first (download it from the GitHub Releases of OpenTMF; put it next to this tool or"
            Write-Host "in your Downloads folder and run this tool again, or open it on the phone), then start the app once,"
            Write-Host "close it, and run this tool again."
            exit 1
        }
    } elseif ($DryRun) {
        Write-Host "The OpenTMF app ($Package) is installed on the phone."
    }
}

# --- 5. space check ---------------------------------------------------------------------------------------------
if ($game -and $serialPicked) {
    $free = Get-PhoneFreeBytes
    if ($null -eq $free) {
        Write-Host "Free space on the phone: could not be determined, continuing." -ForegroundColor Yellow
    } else {
        Write-Host "Free space on the phone: $(Format-Gb $free) (needed: about $(Format-Gb $toCopy))"
        if ($free -lt ($toCopy * 1.05)) {
            Write-Host "The phone seems to have too little free storage." -ForegroundColor Yellow
            if (-not $DryRun -and -not (Confirm-YesNo "Try to copy anyway?")) { exit 1 }
        }
    }
    $otherFolder = $gameFolders | Where-Object { $_ -ne $game.Folder }
    $otherCheck = @(& $adb @adbArgs shell ls "/sdcard/Android/data/$Package/files/$otherFolder/Packs/packlist.dat" 2>$null)
    if (($otherCheck -join " ") -match "packlist.dat" -and ($otherCheck -join " ") -notmatch "No such") {
        Write-Host "Note: the phone also has a $otherFolder folder; the app prefers TmUnitedForever when both exist." -ForegroundColor Yellow
    }
}

# --- 6. copy ----------------------------------------------------------------------------------------------------
if ($game) {
    Write-Host ""
    if ($DryRun) {
        Write-Host "DRY RUN: would copy" -ForegroundColor Cyan
        Write-Host "  $($game.Packs)"
        Write-Host "  $($game.GameData)  (without $($optional -join ', ') unless -IncludeOptional)"
        Write-Host "to the phone folder"
        Write-Host "  $target"
        Write-Host "Nothing was written."
        exit 0
    }
    if (-not $serialPicked) { Stop-Script "No phone connected." }
    Write-Host "Copying game files to $target"
    & $adb @adbArgs shell mkdir -p "$target/GameData"
    if ($LASTEXITCODE -ne 0) { Stop-Script "Could not create the target folder on the phone ($target)." }

    Write-Host "Copying Packs (about 1 GB for United, may take a few minutes) ..."
    & $adb @adbArgs push $game.Packs "$target/"
    if ($LASTEXITCODE -ne 0) { Stop-Script "Copying Packs failed (enough free space? stable connection? phone still unlocked?)." }

    Write-Host "Copying GameData ..."
    foreach ($item in Get-ChildItem -LiteralPath $game.GameData -Force) {
        if ((-not $IncludeOptional) -and $item.PSIsContainer -and ($optional -contains $item.Name)) {
            Write-Host "  skipped (optional, use -IncludeOptional to copy it): $($item.Name)"
            continue
        }
        & $adb @adbArgs push $item.FullName "$target/GameData/"
        if ($LASTEXITCODE -ne 0) { Stop-Script "Copying GameData\$($item.Name) failed." }
    }

    $check = @(& $adb @adbArgs shell ls "$target/Packs/packlist.dat" 2>$null)
    if (($check -join " ") -match "packlist.dat" -and ($check -join " ") -notmatch "No such") {
        Write-Host "Check: packlist.dat is present on the phone." -ForegroundColor Green
    } else {
        Write-Host "Warning: packlist.dat could not be confirmed on the phone. On some Android versions 'adb shell' cannot see this folder; if in doubt, start the app and see whether it finds the data." -ForegroundColor Yellow
    }
    Write-Host ""
    Write-Host "Done. Start the OpenTMF app on the phone." -ForegroundColor Green
} elseif ($DryRun) {
    Write-Host "Nothing was written."
} else {
    Write-Host ""
    Write-Host "Done." -ForegroundColor Green
}
exit 0
