# Third-party components

This project contains no game data. Everything listed here is either compiled into the binaries or shipped next to
them in the Windows package. Full license texts are in [`LICENSES/`](LICENSES/).

## ForeverValidator (physics)

- Upstream: https://github.com/Skycrafter-dev/ForeverValidator, commit pinned in `scripts/build-fv.sh` (`FV_REF`).
- License: **MIT**, "Copyright (c) 2026 Skycrafter-dev contributors" - [`LICENSES/ForeverValidator-MIT.txt`](LICENSES/ForeverValidator-MIT.txt).
- Statically linked into `fv_shim.dll` / `libfv_shim.so` / `libfv_shim.dylib`, with the local patches in
  `cpp/fv_patches/` (performance only, same MIT terms, except `0007-lzo-mit-replacement.patch`, see lzokay below).
  Some Rust files are ports of ForeverValidator code
  (for example the pack key catalog in `crates/tmf-pak/src/keys.rs`); they say so in their header.

## TMVS (night sky of the improved look)

- Source: the TMVS shader `shaders/tmvs.hlsl` (functions `hash13`, `noise3`, `fbm`, `stars`, `galaxy`).
- License: **MIT**, "Copyright (c) 2026 The TM Vibrant Shaders authors (https://github.com/cheatoskar/TM-Vibrant-Shaders)" - [`LICENSES/TMVS-MIT.txt`](LICENSES/TMVS-MIT.txt).
- Ported to WGSL in `crates/tmf-render/src/improved.wgsl` (only compiled in when the improved look is on).

## FFmpeg Bink video decoder (animated screens and menu planet)

- Source: FFmpeg n9.0.2 (commit `946fcce07b6dcd0331c8cc609192aeff5e1924f8`), files `libavcodec/bink.c`,
  `libavcodec/binkdsp.c` and `libavcodec/binkdata.h`; Copyright (c) 2009 Konstantin Shishkov, Copyright (C) 2011 Peter Ross.
- License: **LGPL-2.1-or-later** - [`LICENSES/FFmpeg-LGPL-2.1.txt`](LICENSES/FFmpeg-LGPL-2.1.txt).
- Ported to Rust in `crates/tmf-bink/src/native/` (`mod.rs`, `dsp.rs`, `tables.rs`, Bink 1 revisions d to i, video only).
  These files keep FFmpeg's copyright and license notice and stay under LGPL-2.1-or-later; they are compiled into the
  binaries, which as a whole are GPL-3.0-or-later (permitted by LGPL-2.1). The YUV to RGB step
  (`crates/tmf-bink/src/yuv.rs`) is own code that reproduces libswscale's fixed-point rounding.

## lzokay (LZO1X codec inside ForeverValidator)

- Upstream: https://github.com/AxioDL/lzokay.
- License: **MIT**, "The MIT License", Copyright (c) 2018 Jack Andersen - [`LICENSES/lzokay-MIT.txt`](LICENSES/lzokay-MIT.txt).
- Via `cpp/fv_patches/0007-lzo-mit-replacement.patch` it replaces ForeverValidator's own
  `src/format/compression/lzo1x.cpp` (which had no license header). It provides the LZO1X decompressor used to read
  `.pak`/`.replay` bodies, and is statically linked into `fv_shim.dll` / `libfv_shim.so` / `libfv_shim.dylib`.

## Libraries shipped as DLLs on Windows (dependencies of ForeverValidator)

| File | Component | License |
|---|---|---|
| `libcrypto-3-x64.dll` | OpenSSL 3.6.3 (libcrypto), (c) The OpenSSL Project Authors | Apache-2.0 - [`LICENSES/OpenSSL-Apache-2.0.txt`](LICENSES/OpenSSL-Apache-2.0.txt) |
| `z.dll` | zlib 1.3.2, (c) Jean-loup Gailly and Mark Adler | zlib - [`LICENSES/zlib.txt`](LICENSES/zlib.txt) |

Both were built with vcpkg (`x64-windows`); the only change to the binaries is that a build-machine path in
informational strings is replaced by a neutral string of the same length.

## Microsoft Visual C++ runtime (Windows package only)

`vcruntime140.dll`, `vcruntime140_1.dll` and `msvcp140.dll` are the unmodified Visual C++ redistributable files
(Visual Studio Build Tools, folder `VC\Redist`), shipped app-local so that no separate redistributable
install is needed. They are redistributed under the Visual Studio redistribution terms (`redist.txt`,
<https://visualstudio.microsoft.com/license-terms/>) and are not covered by this project's license.

## Fonts compiled into the binaries

egui's default fonts (crate `epaint_default_fonts`) are embedded for the developer UI, the launcher and the editor.
The game's menus and HUD use the fonts of your installed game at runtime; they are not shipped.

| Font | License |
|---|---|
| Ubuntu-Light | Ubuntu Font Licence 1.0 - [`LICENSES/fonts/UFL.txt`](LICENSES/fonts/UFL.txt) |
| Hack Regular | MIT / Bitstream Vera - [`LICENSES/fonts/Hack-Regular.txt`](LICENSES/fonts/Hack-Regular.txt) |
| Noto Emoji | SIL Open Font License 1.1 - [`LICENSES/fonts/OFL.txt`](LICENSES/fonts/OFL.txt) |
| emoji-icon-font, egui-icons | MIT - [`LICENSES/fonts/emoji-icon-font-mit-license.txt`](LICENSES/fonts/emoji-icon-font-mit-license.txt), [`LICENSES/fonts/egui-icons.txt`](LICENSES/fonts/egui-icons.txt) |

## Rust crates

414 crates from crates.io (normal and build dependencies on all targets, from `Cargo.lock`). All are under
permissive licenses; where a crate offers a choice, the permissive option applies (`r-efi`: MIT/Apache-2.0 instead of
LGPL-2.1; `self_cell`: Apache-2.0 instead of GPL-2.0). No crate is copyleft-only.

| License expression | Crates |
|---|---|
| MIT OR Apache-2.0 (incl. spellings `Apache-2.0 OR MIT`, `MIT/Apache-2.0`, `Apache-2.0/MIT`, `Apache-2.0 / MIT`) | 269 |
| MIT | 74 |
| Zlib OR Apache-2.0 OR MIT (and reorderings) | 22 |
| Apache-2.0 | 11 (ab_glyph, ab_glyph_rasterizer, codespan-reporting, cpal, gethostname, openssl, owned_ttf_parser, spirv, unicode-general-category, winit, zopfli) |
| Unlicense OR MIT | 6 |
| Unicode-3.0, or (MIT OR Apache-2.0) AND Unicode-3.0 | 6 |
| Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 4 |
| ISC | 3 (inotify, inotify-sys, libloading) |
| BSD-3-Clause | 3 (ogg, tiny-skia, tiny-skia-path) |
| BSD-2/BSD-3 OR MIT OR Apache-2.0, BSD-3-Clause OR Apache-2.0 | 7 |
| Zlib | 2 (foldhash, zlib-rs) |
| BSD-2-Clause | 1 (arrayref) |
| Apache-2.0 AND MIT, 0BSD OR MIT OR Apache-2.0 | 2 |
| (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 | 1 (epaint_default_fonts) |
| MIT OR Apache-2.0 OR LGPL-2.1-or-later | 1 (r-efi) |
| Apache-2.0 OR GPL-2.0-only | 1 (self_cell) |
| CDLA-Permissive-2.0 | 1 (webpki-root-certs) |

The license and notice files of every crate are collected verbatim in
[`LICENSES/THIRD-PARTY-CRATES.txt`](LICENSES/THIRD-PARTY-CRATES.txt) (Apache-2.0 text once in
[`LICENSES/Apache-2.0.txt`](LICENSES/Apache-2.0.txt)). Regenerate with
`cargo metadata --format-version 1 --locked > meta.json` and `scripts/release/licenses.py`.

## Tools used at runtime but not shipped

- **ffmpeg / ffprobe** for the video export, and as fallback for Bink videos the built-in decoder rejects (none of the
  game's own files): started as an external program chosen by the user; not linked or bundled.
