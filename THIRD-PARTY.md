# Third-party sources

This host is a Rust port of LizardByte/Sunshine and is licensed GPL-3.0-only (`LICENSE`). The projects below are the
upstream sources the port was written from. Versions, commits and licences are the ones recorded when the snapshots
were taken; the licence texts under `licenses/` are byte-for-byte copies of the files found in those snapshots (the
snapshots store them with CRLF line endings).

Paths written as `reference/<project>/...` in the docs name files of these snapshots. The snapshots themselves are not
part of this repository; the upstream files that are in it are listed under "Upstream files in this repository".

## Upstream projects

| Project | Version / commit | Licence | Used for | Licence text |
|---|---|---|---|---|
| Sunshine (LizardByte/Sunshine) | 2efa60fb85a54fb61495d12c6b22d405e89627d3 (2026-11-03): the zip snapshot of `master` taken on 2026-11-04, submodules empty, matches this commit file for file (compared on 2026-12-04) | GPL-3.0 (`package.json` of the snapshot: `GPL-3.0-only`) | the ported host: every protocol constant, default and formula comes from it | `licenses/sunshine-GPL-3.0.txt`, `licenses/sunshine-NOTICE.txt` |
| moonlight-common-c, with `enet` and `nanors` | e80a786afedeaccff63e839e68c8f3d8a057c13d; `enet`: aca87840b57f045a1f7f9299e4b1b9b8e2a5e2f1; `nanors`: a9b1636f9c98dbfdd0daeaf6982ccd24d1c30f29 | GPL-3.0 (`LICENSE.txt`); `enet`: MIT; `nanors`: MIT | the client side of the same protocol (reference for packet layouts and tests) | `licenses/moonlight-common-c-GPL-3.0.txt`, `licenses/moonlight-common-c-enet-MIT.txt`, `licenses/moonlight-common-c-nanors-MIT.txt` |
| moonshine | 25cb5d11df930ecc0f6aea18a18fb2efab5c287d | BSD-2-Clause | an existing Rust GameStream host for Linux: its Rust patterns and crates (fec-rs, tokio-enet, opus, rcgen/rsa/x509-parser, rustls) are reused where Sunshine's protocol logic is the same | `licenses/moonshine-BSD-2-Clause.txt` |
| nv-codec-headers | tag `n13.1.15.0`, 0a6fba9a2820628b8103464f4c8753ee05838baa | MIT | `nvEncodeAPI.h` for the NVENC bindings (Sunshine uses 13.1): `crates/nvenc/src/bindings.rs` | see "Licence text not found" |
| nvapi (NVIDIA/nvapi; Sunshine's `third-party/nvapi` submodule) | 70d337d (`COMMIT` file of the snapshot: 70d337db9186e968eab622f7e786de7e437faf3d; the Sunshine commit above pins its submodule at 87dca625e83fd89a983e19b904e5f3a580da90d2, the port was written from 70d337d) | MIT | headers for the `nvprefs` port: `crates/winsys/src/nvprefs` | `licenses/nvapi-MIT.txt` |
| libvirtualhid (LizardByte/libvirtualhid; Sunshine's `third-party/libvirtualhid`) | 9f4cac3 (`COMMIT` file of the snapshot: 9f4cac3fff75430c028ef8bb8ddc4459968949f8) | MIT for the parts used: Sunshine master's Windows keyboard/mouse/touch/pen path (`src/platform/windows/windows_backend.cpp` SendInput + `keylayout.hpp`). Its Windows UMDF driver/broker (LizardByte SAL) is not ported | `crates/winio` input | `licenses/libvirtualhid-MIT.txt`, `licenses/libvirtualhid-LICENSE.md`, `licenses/libvirtualhid-license-map.md` |
| ViGEmClient (LizardByte/Virtual-Gamepad-Emulation-Client; Sunshine's `third-party/ViGEmClient`) | 8d71f67 (`COMMIT` file of the snapshot: 8d71f6740ffff4671cdadbca255ce528e3cd3fef) | MIT | ViGEmBus IOCTL layouts for X360/DS4 (extended DS4 report, notifications): `crates/winio` | `licenses/ViGEmClient-MIT.txt` |
| Simple-Web-Server (LizardByte-infrastructure/Simple-Web-Server; Sunshine's `third-party/Simple-Web-Server` submodule, which the zip snapshot does not pin; headers only) | `master` 546895a93a29062bb178367b46c7afb72da9881e, 2026-11-05 | MIT | the HTTP server library under `nvhttp.cpp` (request parsing, response layout, keep-alive, timeouts): `crates/gamestream/src/sws.rs` | `licenses/Simple-Web-Server-MIT.txt` |
| Boost.PropertyTree (boostorg/property_tree; `include/` only; Sunshine requires Boost >= 1.89.0) | tag `boost-1.89.0`, 2669458cebee100bc1f9f4a9d2f0cd95d07740bc | Boost Software License 1.0 | `boost::property_tree::write_xml` used by `nvhttp.cpp`: `crates/gamestream/src/xml.rs` | `licenses/boost-property_tree-BSL-1.0.txt` |
| FFmpeg (`amfenc*`, `hwcontext_amf*`, `hwcontext_d3d11va*`, `pixfmt.h`) | `release/9.0` 946fcce07b6dcd0331c8cc609192aeff5e1924f8 = 9.0.2 | LGPL-2.1+ | the AMF encoder wrapper Sunshine's `amdvce` runs through: `crates/amf` | `licenses/ffmpeg-amf-LGPL-2.1-or-later.txt`, `licenses/ffmpeg-amf-LICENSE.md` |
| AMF (GPUOpen AMF; `amf/public/include`) | 57ee0cfb0e1a08d9041f77435653794c1b012be0 = v1.5.3 | MIT | the AMF C interface: `crates/amf` | `licenses/amf-MIT.txt` |
| Chromium (`remoting/host/clipboard_win.cc`, `clipboard.h`, `remoting/base/util.cc`) | tag `100.0.4896.127`, 868b46452cfe324558c39dbf9182f86a609296db | BSD-3-Clause | Chrome Remote Desktop's host clipboard: `crates/winsys/src/clipboard.rs` | `licenses/chromium-remoting-BSD-3-Clause.txt` |

FFmpeg and AMF are the versions LizardByte/build-deps master 1198a9cf (2026-11-03) builds Sunshine's FFmpeg with.

### Where each `reference/` folder comes from

A fresh clone has no `reference/` folder (`.gitignore`). To read a cited file or to run the generator scripts, check
out the commit of the table above into the folder named here.

| Folder | Repository | What goes into the folder |
|---|---|---|
| `reference/sunshine` | https://github.com/LizardByte/Sunshine | the whole tree, submodules not initialised |
| `reference/moonlight-common-c` | https://github.com/moonlight-stream/moonlight-common-c | the whole tree; `enet` from https://github.com/cgutman/enet, `nanors` from https://github.com/sleepybishop/nanors |
| `reference/moonshine` | https://github.com/hgaiser/moonshine | the whole tree |
| `reference/nv-codec-headers` | https://github.com/FFmpeg/nv-codec-headers | the whole tree |
| `reference/nvapi` | https://github.com/NVIDIA/nvapi | the whole tree |
| `reference/libvirtualhid` | https://github.com/LizardByte/libvirtualhid | the whole tree |
| `reference/ViGEmClient` | https://github.com/LizardByte/Virtual-Gamepad-Emulation-Client | the whole tree |
| `reference/Simple-Web-Server` | https://github.com/LizardByte-infrastructure/Simple-Web-Server | the headers at the root |
| `reference/boost-property_tree` | https://github.com/boostorg/property_tree | `include/` |
| `reference/ffmpeg-amf` | https://github.com/FFmpeg/FFmpeg | the files named in the table above, at their paths |
| `reference/amf` | https://github.com/GPUOpen-LibrariesAndSDKs/AMF | `amf/public/include` |
| `reference/chromium-remoting` | https://chromium.googlesource.com/chromium/src | the files named in the table above |

The commits of Sunshine, moonlight-common-c (with `enet` and `nanors`), moonshine, nv-codec-headers, FFmpeg and AMF
were confirmed on 2026-12-04 by comparing every file of the snapshot with the upstream commit. For Chromium only the
tag was resolved; its files were not compared.

## Upstream files in this repository

Copied without change from the snapshots above (compared byte for byte on 2026-12-03). `.gitattributes` marks the
`vendor` folders and `licenses/` `-text` so line endings are never converted.

| File here | Upstream file | Project | Read by |
|---|---|---|---|
| `crates/winsys/assets/box.png`, `desktop.png`, `desktop-alt.png`, `steam.png` | `src_assets/common/assets/` | Sunshine (GPL-3.0; `steam.png`: see `licenses/sunshine-NOTICE.txt`) | `crates/winsys/src/apps/image.rs`, `crates/gamestream/src/assets.rs` (default app images) |
| `crates/capture/shaders/directx/` (34 files) | `src_assets/windows/assets/shaders/directx/` | Sunshine (GPL-3.0) | `crates/capture/src/shaders.rs` |
| `crates/winsys/vendor/sunshine/src_assets/windows/assets/apps.json` | `src_assets/windows/assets/apps.json` | Sunshine (GPL-3.0) | a test of `crates/winsys/src/apps/parse.rs` |
| `crates/winsys/vendor/nvapi/nvapi_interface.h`, `NvApiDriverSettings.h` | the same names at the root of the repository | nvapi (MIT, notice in each file) | the tests of `crates/winsys/src/nvprefs/ids.rs` (ids compared with the headers) |
| `crates/amf/vendor/amf/public/include/core/{Buffer,Context,Data,Factory,Interface,Surface,Trace}.h`, `components/{Component,ComponentCaps}.h` | `amf/public/include/` | AMF (MIT, notice in each file) | a test of `crates/amf/src/ffi.rs` (vtable order compared with the headers) |

Generated from upstream headers:
- `crates/nvenc/src/bindings.rs`: `scripts/gen_nvenc_bindings.sh`, rust-bindgen 0.73.2 over
  `include/ffnvcodec/nvEncodeAPI.h` of nv-codec-headers.
- `crates/amf/src/constants.rs`: `scripts/gen_amf_constants.py`, from the AMF and FFmpeg headers above.

Checked on 2026-12-04 from a fresh clone: `reference/nv-codec-headers` at `0a6fba9a2820628b8103464f4c8753ee05838baa`,
`reference/amf` at `57ee0cfb0e1a08d9041f77435653794c1b012be0` (only `amf/public/include`), `reference/ffmpeg-amf/libavutil/pixfmt.h`
from FFmpeg `946fcce07b6dcd0331c8cc609192aeff5e1924f8`. With rust-bindgen 0.73.2, libclang 22.1.8 and rustfmt 1.11.0
both scripts wrote files identical to the committed ones (SHA-256 compared).

## Licence text not found

- nv-codec-headers: the snapshot has no `LICENSE` or `COPYING` file. The per-file notices were copied from the top of
  the headers themselves: `licenses/nv-codec-headers-nvEncodeAPI.h-notice.txt` (lines 1-26 of
  `include/ffnvcodec/nvEncodeAPI.h`) and `licenses/nv-codec-headers-dynlink_cuda.h-notice.txt` (lines 1-26 of
  `include/ffnvcodec/dynlink_cuda.h`: the CUDA entry points and types in `crates/nvenc/src/cuda.rs` were written
  from that header).

## Not ported, licence not copied

- libvirtualhid's Windows UMDF driver, brokers and the files its licence map puts under the LizardByte
  Source-Available License 1.0, and the HIDMaestro descriptor bytes named in the same map: none of it is in this port.

## Rust crates

The crates.io dependencies are pinned in `Cargo.lock`. Their licence texts are in `licenses/crates.md`, written by
`scripts/crate_licenses.py`.
