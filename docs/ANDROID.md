# OpenTMF on Android

This guide installs the OpenTMF app on an Android phone or tablet and copies your own game files to it.

- **No game data included.** The app contains only OpenTMF code and the physics library. You need your own,
  legally installed copy of TrackMania Nations Forever or TrackMania United Forever on a PC.
- **Not affiliated with Nadeo or Ubisoft.** TrackMania is a trademark of its owners.

## Requirements

- Android 9 (API level 28) or newer. The app needs OpenGL ES 3.0; Vulkan is recommended.
- A USB data cable (not a charge-only cable).
- About 1.5 GB of free storage for `Packs` and `GameData` without the optional folders, about 3.3 GB with everything.
- A legally installed TMUF (recommended, contains all seven environments) or TMNF on a PC. Default location:
  `C:\Program Files (x86)\TmUnitedForever` or `C:\Program Files (x86)\TmNationsForever`. It must contain the folders
  `Packs` (with the file `packlist.dat`) and `GameData`.
- Only for the Copy-to-Phone tool (Option B): `adb` from Google's
  [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools). If the tool finds none, it
  offers to download them from Google for you (only after you say yes).

## 1. Install the app

1. Download `opentmf.apk` from [v0.4.0](https://github.com/cheatoskar/OpenTMF/releases/tag/v0.4.0), the newest version with an app.
2. Copy it to the phone (USB with "File transfer" mode, for example into `Download`) and tap it in your file app.
3. Android asks about unknown sources: open **Settings** from the prompt and allow **Install unknown apps** for the
   app you opened the file with (file manager or browser). Go back and tap **Install**.
4. If Google Play Protect warns about an unknown app, choose **Install anyway**. The APK is distributed through GitHub,
   not the Play Store.

Alternatively, the Copy-to-Phone tool from step 3 (Option B) offers to install `opentmf.apk` for you if the file lies in
its folder or in your Downloads folder.

To update later, install the new APK over the old one. Do not uninstall first: Android deletes everything under
`Android/data/<package>` when an app is uninstalled, including your copied game files.

## 2. Start the app once

Start OpenTMF once and close it again. This makes Android create the app folder
`Android/data/opentmf.app/files`. Without game data the app shows a plain blue fallback menu; that is
expected at this point.

## 3. Copy the game files

The app looks for the game data in this order and takes the first folder that contains `Packs/packlist.dat`:

1. `/sdcard/Android/data/opentmf.app/files/TmUnitedForever` (or `TmNationsForever`)
2. `/sdcard/Android/data/opentmf.app/files` directly, if `Packs` lies there
3. `/sdcard/TmUnitedForever` (or `TmNationsForever`)
4. `/sdcard/Download/TmUnitedForever` (or `TmNationsForever`), also one level deeper
   (`Download/TmUnitedForever/TmUnitedForever`)

Location 1 is recommended because it needs no special permission. Locations 3 and 4 only work if you grant the app
"All files access" in the system settings (menu names vary by Android version and manufacturer; on Android 9 and 10 the
plain storage permission is used).

What to copy from the PC installation:

| Folder | Required | Notes |
|---|---|---|
| `Packs` (complete) | yes | about 1 GB |
| `GameData` (complete) | yes | |
| `GameData\Highlands`, `GameData\Painter`, `GameData\Skins` | no | together about 1.8 GB; without them their content (for example custom skins and car painter material) is missing |
| `Nadeo.ini` (from the install folder) | no | only sets the menu language (`Language=`); without it the menus are in English |

Do not copy `Documents\TrackMania` (profiles, replays, tracks, login data), passwords, or account files. The app does
not need them. Copy the files only to your own phone; do not put them in a public or shared cloud.

### Option A: USB and Windows Explorer

1. Connect the phone by USB, select **File transfer** (MTP) and keep the phone unlocked.
2. In Explorer open **This PC > (your phone) > Internal storage > Android > data >
   opentmf.app > files**.
3. Create a folder named `TmUnitedForever` there (exactly this spelling, also for TMNF).
4. Copy `Packs` and `GameData` from your PC installation into it. This takes a few minutes. Leave out
   `GameData\Highlands`, `GameData\Painter` and `GameData\Skins` to save space.
5. Start the app. The original-style menu should appear.

Depending on the device and Android version (restricted since Android 11), Explorer may hide `Android/data` over USB or
refuse to copy into it. In that case use Option B, or this fallback: copy `Packs` and `GameData` to
`Download/TmUnitedForever/` on the phone and allow **All files access** for the app (Settings > Apps > OpenTMF >
Permissions, or Settings > Apps > Special app access > All files access).

### Option B: Copy-to-Phone (easiest)

The Windows ZIP contains `Copy-to-Phone.cmd` and `Copy-to-Phone.ps1` in the OpenTMF folder. Nothing else needs to be
installed on the PC.

One-time setup on the phone:

1. **Settings > About phone > Software information**: tap **Build number** seven times to enable Developer options.
2. **Settings > Developer options**: turn on **USB debugging**.
3. Connect by USB and unlock the phone. If it asks for a USB mode, choose **File transfer**. USB tethering is not
   needed. Accept the "Allow USB debugging" prompt (optionally "Always allow from this computer").

Then:

1. Optionally put `opentmf.apk` into the OpenTMF folder or your Downloads folder; the tool then offers to install it.
2. **Double-click `Copy-to-Phone.cmd`** in the OpenTMF folder.
3. Pick your installation from the numbered list (or enter a path by hand), then follow the questions. The tool shows
   whether it is United or Nations, copies `Packs` and `GameData` to the right folder on the phone and checks the copy.
4. Start the app on the phone.

What the tool does:

- searches for TMUF and TMNF installs: Program Files, the root and `Games` folder of every fixed drive, Steam
  libraries and the Windows uninstall list (it only reads these places),
- accepts the game folder or its `Packs` folder when you type a path, and checks `Packs\packlist.dat` and `GameData`,
- tells United from Nations by the files in `Packs` (United has `Alpine.pak`, `Bay.pak`, `Coast.pak`, `Island.pak`,
  `Rally.pak` and `Speed.pak` besides `Stadium.pak`, Nations only `Stadium.pak`) and copies to `TmUnitedForever` or
  `TmNationsForever` on the phone accordingly,
- finds `adb` (`PATH`, `ANDROID_HOME`, the Android SDK, a `platform-tools` folder next to the tool). If there is none it
  asks whether to download Google's official platform-tools into a `platform-tools` folder next to the tool,
- waits with step-by-step help until a phone is connected and authorized, and lets you choose when several are
  connected,
- checks the free space on the phone, installs the APK if you agree, and skips `GameData\Highlands`, `Painter` and
  `Skins` unless you ask for them.

If the app is not installed yet, the tool says so: install `opentmf.apk`, start the app once, close it, and run the tool
again.

Command line (PowerShell, in the OpenTMF folder); all parameters are optional:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File Copy-to-Phone.ps1 -DryRun
powershell -NoProfile -ExecutionPolicy Bypass -File Copy-to-Phone.ps1 `
    -GameDir "D:/Games/TmUnitedForever" -ApkPath "C:/Downloads/opentmf.apk" -AdbPath "C:/platform-tools"
```

`-DryRun` searches, checks and lists what would be copied and where, and writes nothing. Other parameters:
`-SkipApk` (app already installed), `-SkipData` (install the APK only), `-IncludeOptional` (also copy Highlands,
Painter and Skins), `-Serial <number>` (several devices connected), `-Package` (only for a differently named build).

## Controls

On-screen touch buttons are shown while you drive: accelerate, brake, left, right, respawn, restart and pause. They are
digital (no analog steering) and trigger the same actions as the keyboard keys. A finger may slide from one button to
another.

To rearrange them: pause (pause button or the Back key), tap the "+" at the top centre, then drag a button to move it
or drag the small "+" handle at its lower right corner to resize it. The check mark finishes, the arrow restores the
defaults.

A gamepad works too (default mapping):

| Input | Action |
|---|---|
| A or right trigger | Accelerate |
| X or left trigger | Brake |
| Left stick | Steer (analog) |
| Y | Respawn |
| B | Restart |
| Start | Pause |
| R3 | Camera |
| D-pad or left stick, A, B | Menus: move, confirm, back |

As soon as you use the gamepad, the touch buttons disappear; touching the screen brings them back.

## Opening tracks and replays

You do not copy your own tracks or replays into the game folder. Instead:

- Open a `.Gbx` file from a file manager or browser with **Open with > OpenTMF**, or send it to the app with **Share**.
- Track and replay pages of `tmnf.exchange` and `tmuf.exchange` (and the "Play" button of TMX / ManiaCode `tmtp://`
  links) can be opened in the app. For web links, enable **Open supported links** for OpenTMF in the system's app
  settings once. Sharing the page address (plain text) to the app also works.

## Troubleshooting

| Problem | Cause and fix |
|---|---|
| The app shows a plain blue menu instead of the original menu | The app finds no game data. Check that `.../files/TmUnitedForever/Packs/packlist.dat` exists (exact spelling `TmUnitedForever`, `Packs` directly below it, not one level deeper). Or use the `Download` fallback together with "All files access". |
| `Android/data` is not visible or not writable in Explorer | Android restriction. Use Option B (adb) or the `Download` fallback. |
| "App not installed" / `INSTALL_FAILED_UPDATE_INCOMPATIBLE` | An app with the same name but a different signature is installed. Uninstall the old version (this also deletes `Android/data/opentmf.app`, so back up or re-copy the game data). |
| `INSTALL_FAILED_OLDER_SDK` | Your Android version is too old for the APK. |
| Copy-to-Phone: "No phone found" | Use a data cable, set USB mode to "File transfer", enable USB debugging, unlock the phone; run `adb devices` to check. |
| Copy-to-Phone: "unauthorized" | Accept the "Allow USB debugging" prompt on the phone. If that does not help: Developer options > "Revoke USB debugging authorizations", then reconnect the cable. |
| Copy-to-Phone: copying stops midway | Not enough storage (keep at least 2 GB free), loose cable, or the phone locked itself. Increase the screen timeout and run the tool again (it copies existing files again). |
| Duplicate folder `TmUnitedForever/TmUnitedForever` | Under `Android/data` the app does not look one level deeper (only under `Download/`). Move the contents up one level. |
| Game data gone after uninstalling | Everything under `Android/data/<package>` is deleted on uninstall. Install updates over the old version instead. |
| Stutter, heat | The default settings are meant for PCs. Reduce graphics in the menu; performance on phones is not fully tuned yet. |
