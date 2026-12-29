# Building from source

The client has two parts: the **physics library** (ForeverValidator, C++, plus our C shim `cpp/fv_shim`) and the
**Rust workspace**. Build the physics library first; the Rust build links against it through `TMF_FV_DIST`.

Requirements on every platform:

- Rust stable (edition 2024; tested with rustc 1.99), `cargo`.
- CMake 3.24+, Ninja, a C++17 compiler.
- OpenSSL 3 (libcrypto) and zlib development files for ForeverValidator.
- An installed TrackMania Nations Forever or United Forever to run the client and the data tests.

## 1. Physics library

ForeverValidator is fetched from its public repository at the commit pinned in `scripts/build-fv.sh` (`FV_REF`);
the patches in `cpp/fv_patches/` are applied on top. They speed up loading and replace ForeverValidator's LZO
decompressor with the MIT-licensed [lzokay](https://github.com/AxioDL/lzokay); no simulation result changes.

### Linux / macOS

```sh
# Debian/Ubuntu: sudo apt install cmake ninja-build pkg-config libssl-dev zlib1g-dev g++ clang   (g++ below 16 fails)
# macOS:         brew install cmake ninja pkg-config openssl@3
export TMF_FV_DIST="$PWD/target/fv-dist"
bash scripts/build-fv.sh --fetch
```

Output: `libfv_shim.so` (Linux) or `libfv_shim.dylib` (macOS) in `$TMF_FV_DIST`. ARM64 Linux cross builds:
`scripts/build-fv-aarch64.sh`.

### Windows

Needs Visual Studio Build Tools (with the C++ workload, clang-cl, CMake and Ninja components) and OpenSSL + zlib from
[vcpkg](https://vcpkg.io) (`vcpkg install openssl zlib --triplet x64-windows`).

```powershell
git clone https://github.com/Skycrafter-dev/ForeverValidator.git fv-src
git -C fv-src checkout <FV_REF from scripts/build-fv.sh>
$env:FV_SOURCE_DIR = "$PWD\fv-src"
$env:FV_DEPS_ROOT  = "<vcpkg>\installed\x64-windows"
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-fv.ps1 `
  -VsRoot "C:\Program Files (x86)\Microsoft Visual Studio\<version>\BuildTools"
```

Output in `target\fv-build\dist` (override with `-BuildDir` or `TMF_FV_BUILD_DIR`): `fv_shim.dll`, `fv_shim.lib`,
`fv_shim.h`, `libcrypto-3-x64.dll`, `z.dll`.

## 2. Client and tools

```sh
export TMF_FV_DIST=<folder from step 1>          # PowerShell: $env:TMF_FV_DIST = "..."
cargo build --release -p tmf-client --features fv        # Original
cargo build --release -p tmf-client-mods --features fv   # with mods, in a call of its own
```

The build script of `tmf-physics-sys` copies the physics library next to the binaries
(`target/release/`). It stops if the library was built from another version of the shim: then repeat step 1. Without `--features fv` the client builds with a mock simulation instead of the real physics and
without game textures (development only).

Linux needs the usual windowing and audio development packages:
`libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev`.

Other binaries: `tmf-editor-app` (track editor), `tmf-launcher` (settings launcher), `replay-check`,
`corpus-check` (physics verification), `render-bench` in `tmf-render` (benchmark, `--features fv`).

Packages: `bash scripts/release/make_unix.sh <folder>` (Linux x86_64, macOS arm64) and `scripts/release/make_zip.ps1`
(Windows). `OPENTMF_LIST="name#key"` in the environment builds in a list of public servers, see
[PUBLIC-SERVER.md](PUBLIC-SERVER.md); the scripts warn when it is missing.

## 3. Tests

```sh
cargo test --release --workspace
```

Tests that need game data are marked `#[ignore]`; run them with `-- --ignored` after pointing `TMF_PACKS` at your
`Packs` folder. Some of them also expect copies of replays in `testdata/` (git-ignored, never committed).

Physics check against a replay of your own install:

```sh
cargo run --release -p replay-check -- "<game folder>/Packs" <replay>.Replay.Gbx
```

It prints the simulated finish time; it must equal the time stored in the replay.

## 4. Android APK

Requirements: Android SDK with the NDK (tested with NDK 29) and the SDK's CMake package, a JDK (`javac`, `keytool`),
the Rust targets `aarch64-linux-android` (phones) and optionally `x86_64-linux-android` (emulator). The physics build
for Android currently runs on a Windows host; the OpenSSL build runs on Linux or WSL2. No Gradle is needed.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
export ANDROID_HOME=<sdk>                      # default: ANDROID_SDK_ROOT or the Android Studio location

# 1. Static OpenSSL libcrypto per ABI (Linux/WSL2)
bash scripts/build-openssl-android.sh --ndk <sdk>/ndk/<ver> --src openssl-3.x.tar.gz --out <deps> --abi arm64-v8a

# 2. Physics library per ABI (Windows PowerShell)
#    powershell -File scripts\build-fv-android.ps1 -Abi arm64-v8a -Sdk <sdk> -DepsRoot <deps>
#    output: <data dir>\tmnf-fv-build\android\<abi>\dist\libfv_shim.so

# 3. APK (Git Bash or Linux)
export TMF_ANDROID_DEPS=<deps> TMF_FV_ANDROID=<folder with <abi>/dist>
bash scripts/build-apk.sh --abi arm64-v8a                 # debuggable, signed with the SDK debug key
```

A release APK is not debuggable and is signed with your own key:

```sh
export TMF_KEYSTORE=<keystore.jks> TMF_KEYSTORE_PASS_FILE=<file with the password> TMF_KEY_ALIAS=<alias>
bash scripts/build-apk.sh --abi arm64-v8a --release --name opentmf.apk
```

APKs signed with different keys cannot update each other; uninstall the other build first. Copying the game data to the
phone: [ANDROID.md](ANDROID.md).

## Notes

- `.cargo/config.toml` adds an rpath on Linux/macOS so the client finds `libfv_shim` next to the binary.
- Physics results do not depend on the compiler: the Linux x86_64 and ARM64 builds produce bit-identical replay
  results to Windows (FMA contraction disabled).
