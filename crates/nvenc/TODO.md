# meta-deck-nvenc - open items

Open `TODO[port]` items only. Everything else of Sunshine's standalone NVENC path
(`reference/sunshine/src/nvenc/*`, the nvenc parts of `video.cpp`, `config.cpp`, `platform/windows/display_vram.cpp`)
is ported. Bindings: `scripts/gen_nvenc_bindings.sh` of the original repository (nvEncodeAPI.h 13.1, bindgen 0.73.2; the script is
not in this copy, `docs/todo.md`).

## Open
- TODO[port] SDK 13.0 / 12.0 / 11.0 implementations. Sunshine compiles one `nvenc_base` per header set and picks the
  newest one the driver supports (`nvenc_dynamic_factory.cpp`, `select_nvenc_sdk_version`). Only 13.1 bindings exist
  here; the selection logic is ported (`version.rs`) and fails with `NvencError::SdkNotBundled` / `DriverTooOld`
  when the driver supports less than 13.1. Driver 616.92 on the development PC reports 13.1, so nothing is blocked.
- TODO[port] Frame rate rational: Sunshine calls ffmpeg `av_d2q(x100 / 100.0, 1 << 26)` for rates that are neither NTSC
  multiples nor 23.97/23.98. ffmpeg is not in `reference/`, so `framerate.rs` reduces `x100 / 100` by the gcd. This equals
  `av_d2q` whenever the reduced denominator is at most 100 (every exact x100 rate); check against ffmpeg if a rate with an
  inexact double ever matters.

## Notes
- HDR mastering metadata is not passed to NVENC by Sunshine (no SEI). HDR is signalled only through the VUI /
  AV1 colour fields (`ColorspaceKind::Bt2020Hdr` = BT.2020 + SMPTE 2084). `hdr_info_t` goes to the client through the
  control stream (`crates/proto`, `crates/stream/src/control.rs`).

## Cleared
- `NvidiaHostOptions` applied: `realtime_hags` in `crates/video/src/display.rs:52` (capture GPU priority); `opengl_vulkan_on_dxgi` / `latency_over_power` through `host/src/config_map.rs:47` (`nvprefs_options`) into `host/src/cli.rs:196` (nvprefs).
- `video.cpp` capture/encode loop (minimum fps target, repeat-last-frame, `encode_run`): `crates/video/src/encode_loop.rs`, `minimum_fps.rs`; host bridge `host/src/video_bridge.rs`.

## Measured on the development PC (RTX 4090, driver 616.92, NVENC API 13.1, 2 NVENC engines)
`cargo test -p meta-deck-nvenc --test hardware -- --nocapture` (preset P1, ultra-low-latency, CBR, quarter-res two-pass,
async events; solid-colour frames, so sizes are tiny; time = `encode_frame` including the async wait):

| Case | avg ms | max ms |
|---|---|---|
| H.264 1080p60 NV12 | 2.40 | 4.16 |
| HEVC 1080p60 NV12 | 1.87 | 2.85 |
| AV1 1080p60 NV12 | 1.77 | 2.77 |
| H.264 2160p60 NV12 | 7.30 | 7.80 |
| HEVC 2160p60 NV12 | 3.37 | 5.32 |
| AV1 2160p60 NV12 | 3.27 | 5.21 |
| HEVC 1080p60 P010 (HDR PQ) | 1.91 | 3.02 |
| AV1 1080p60 P010 (HDR PQ) | 1.82 | 2.89 |
| HEVC 2160p60 P010 (HDR PQ) | 3.54 | 5.97 |
| H.264 1080p60 AYUV 4:4:4 | 3.31 | 5.05 |
| HEVC 1080p60 AYUV 4:4:4 | 2.44 | 3.41 |

10-bit 4:4:4 through CUDA (`crates/nvenc/src/cuda.rs`, port of `nvenc_d3d11_on_cuda.cpp`, 2026-11-29, driver
32.0.16.2140, `nvcuda.dll` of the driver): `hevc 1080p60 yuv444p16 cuda` create 109.8 ms (the CUDA context), encode avg
2.86 ms max 5.60 ms; `hevc 2160p60 yuv444p16 cuda` create 122.2 ms, avg 5.12 ms max 8.71 ms. AV1 10-bit 4:4:4 is still
refused (`Yuv444Unsupported`, the GPU has no AV1 4:4:4).

Findings that shape behaviour (no action needed):
- HEVC 2160p splits each frame over both NVENC engines (`sfe-auto`), so the first frame carries 2 slices although 1 was
  requested; AV1 2160p emits frame header + tile group OBUs instead of one frame OBU. Since driver 32.0.16.2140
  (2026-11-21; measured 2026-11-28, was 32.0.16.1692 on 2026-11-04) H.264 2160p is split the same way: 2 slices in the
  first frame of `h264 2160p60 nv12`, so the hardware test allows a split at 3840 wide for H.264 and HEVC.
- H.264 with intra refresh: `NvEncInvalidateRefFrames` fails with `NV_ENC_ERR_UNSUPPORTED_PARAM`; Sunshine's control flow
  (`nvenc_encode_session_t::invalidate_ref_frames`) then forces an IDR frame, which `StreamEncoder` reproduces.
- AV1 4:4:4, H.264 10-bit and resolutions above the codec limit (H.264 4096x4096 here) are rejected by the same capability
  checks as Sunshine (`Yuv444Unsupported`, `TenBitUnsupported`, `ResolutionUnsupported`).
