# meta-deck-video - status and open items

Port of the Windows path of `reference/sunshine/src/video.cpp` for the encoders `nvenc` and `amdvce` (async capture path,
`encode_run`, `encode_nvenc`, `encode_avcodec`, `make_port`, `resolve_dynamic_range`, `probe_encoders` / `validate_encoder` /
`validate_config`, `cbs::validate_sps`). `amdvce` runs on `crates/amf` (FFmpeg amfenc ported). Out of scope on purpose:
QSV/Media Foundation/VAAPI/software/VideoToolbox/Vulkan encoders, SPS rewriting (`cbs` make_sps), the sync capture path
(`PARALLEL_ENCODING` is set for both encoders). See `PORT_NOTES.md` for the public surface and differences.

## Open
- TODO[port] `allow_encoder_probing()` (libdisplaydevice `enumerate_devices`, refuse probing when no display device is
  active on Windows 11 24H2) and `display_device::map_output_name` (empty output name -> device name): the submodule is not in
  `reference/`. `output_name` is passed through unchanged and the capture crate maps an empty name to the primary monitor.
- TODO[port] AV1 4:4:4 is rejected by the nvenc capability checks on the RTX 4090 ("gpu doesn't support YUV444 encode"), so
  `SCM_AV1_HIGH8_444` is not advertised (H.264 High 4:4:4 and HEVC Rext 8-bit 4:4:4 are).
- TODO[port] HDR capture path on a real HDR display is untested (the PC's display is SDR); the HDR info event and the
  Main10-on-SDR path are tested only for 10-bit encoding of an SDR desktop.
- TODO[port] Multi-session capture (several `capture_ctx_t` on one capture thread) and the sync capture path
  (`captureThreadSync`, `encode_run_sync`) are not ported; Moonlight/Sunshine use one stream here.
- TODO[measure] the picture after an IDR capped with `amd_max_au_size = 1709568` on the 890M (the size is measured below;
  `docs/todo.md`, internet stream quality).
- TODO[port] `config::video.encoder` (choose an encoder by name, the first probe loop of `probe_encoders`) is not a setting;
  the codec-requirement loop and the fallback loop are ported.

## Cleared
- 10-bit 4:4:4 on NVENC (2026-11-29): `crates/nvenc` encodes `yuv444p16` through CUDA, so the probe on the RTX 4090 desktop finds
  HEVC Rext10_444 (`ServerCodecModeSupport = 0x1f0301`, was 0xF0301) and the pipeline scenario `hevc rext10 4:4:4
  1080p60 moving window` (runs only when HEVC Rext10_444 is advertised) passed: 219 packets, 60.8 fps, p50 3.94 ms. AV1
  High10_444 stays unadvertised (no AV1 4:4:4 on the RTX 4090).
- `platf::enable_mouse_keys()` after every encoded frame (`video.cpp:2514`): `crates/video/src/encode_loop.rs` calls `meta_deck_winsys::streaming::enable_mouse_keys` after `request_normal_frame`; the state to restore is process wide like Sunshine's `previous_mouse_keys_state`/`enabled_mouse_keys` (`crates/winsys/src/streaming.rs`).
- `switch_display` raised from the input shortcut: `host/src/gs_host.rs:233` (`InputEvent::SwitchDisplay` -> `switch_display.raise`), consumed at `crates/video/src/capture_thread.rs:203`. `display_cursor` toggled by `InputEvent::ToggleCursor` at `host/src/gs_host.rs:229`.
- Host wiring (a) `probe_encoders` before serverinfo: `host/src/cli.rs:231`; (b) re-probe at launch when no session is active: `host/src/gs_host.rs:107` (`reprobe_for_launch`); (c) `hdr` events to `HostMessage::HdrMode`: `host/src/video_bridge.rs:121`, `crates/stream/src/control.rs:176`; (d) `touch_port` events to `InputHandler`: `host/src/video_bridge.rs:125`, `crates/proto/src/input/handler.rs` (`set_touch_port`).

## Measured on the Radeon 890M handheld (AMF runtime 1.4.37.0, 2560x1600 at 120 Hz SDR, unlocked, 2026-11-11)
`META_DECK_TEST_SCENARIO=1600p` (or `wan`) with `cargo test --release -p meta-deck-video --test hardware -- --nocapture`
(the 1600p and 2160p 62988 kbps cases only run when the label filter names them, they are too load-sensitive for the build
gate), the test process raised to High priority (the streaming host runs at High), original-repository build d99c7ab. The test wakes the display first: the handheld turns its panel off after 60 s and
`DuplicateOutput` answers `E_ACCESSDENIED` while it is off. Another session ran cargo builds on the PC during most runs; the
table is the run that started at 12% CPU. `probe_encoders`: 1.1-2.6 s (a host start of the same day took 1.27 s).

| Case (amdvce, Sunshine defaults) | fps | latency ms p50 / p95 / max |
|---|---|---|
| HEVC 2560x1600 60 fps 30000 kbps moving window | 60.9 | 12.82 / 20.92 / 33.49 |
| HEVC 2560x1600 120 fps 30000 kbps moving window | 90.6 | 16.83 / 23.35 / 64.46 |
| AV1 2560x1600 120 fps 30000 kbps moving window | 97.9 | 12.88 / 23.55 / 41.19 |
| HEVC 3840x2160 60 fps 62988 kbps moving window (4 runs) | 50.0-60.0 | 24.58-35.54 / 35.78-47.55 / 60.44-89.33 |

Frame sizes at HEVC 3840x2160 60 fps 62988 kbps (per-frame budget 131225 bytes): IDR 177, 282 and 275 KB with
`amd_enforce_hrd` off and on alike; other frames p50 0.3-0.5 KB, max 52-53 KB (a 96x96 moving window on a still desktop).
`amd_quality = speed` and `amd_vbaq = disabled` gave no consistent gain (HEVC 1600p120: balanced 90.6 / 95.0 fps, speed 72.4 /
103.6 fps, VBAQ off 78.1 / 86.0 fps, the spread follows the CPU load of the other build), so Sunshine's defaults stay.
`amd_max_au_size = 1709568` (one FEC block with 20% FEC and 1024-byte packets) is obeyed on the 890M: HEVC 2160p60 62988 kbps
IDR frames 187 / 317 / 303 KB unset against 177 / 205 / 208 KB capped (two runs each, 9-20% CPU before the run, 59.2-60.9 fps,
latency p50 15.6-17.1 ms either way); the largest other frame 68 KB unset, 59 KB capped. The picture after a capped IDR is not
measured, so the setting stays unset (Sunshine: leave it empty unless oversized frames skip FEC).
While a leaked headless Chrome used about 5 cores and a third of the GPU (debug build): 1600p60 23.78 / 34.17 ms, HEVC
1600p120 66.4 fps, AV1 1600p120 80.0 fps.

## Measured on the Radeon 890M handheld (AMF runtime 1.4.37.0, 2560x1600 SDR, locked session, 2026-11-06)
`probe_encoders` (about 6 s): `nvenc` not supported on this GPU, `amdvce` chosen; H.264 passed (4:4:4 no, VUI yes), HEVC
passed (4:4:4 no, Main10 yes), AV1 passed (4:4:4 no, Main10 yes), reference frame invalidation no, `active_hevc_mode = 3`,
`active_av1_mode = 3`, `ServerCodecModeSupport = 0x30301` (H264 | HEVC | HEVC_MAIN10 | AV1_MAIN8 | AV1_MAIN10). The pipeline
test passed (first IDR at index 1, requested IDR, invalidation answered by an IDR); the locked desktop gave repeat frames only.
Loopback e2e with Moonlight PC 6.2.0 (HEVC 1920x1080 60 fps 15 Mbps): paired, launched, 0% network drops, 1.38 ms decode.

## Measured on the RTX 4090 desktop (driver 32.0.16.2140, \\.\DISPLAY1 3840x2160 SDR, 2026-11-28)

Original-repository build 52766ed, `cargo test --release -p meta-deck-video --test hardware` run as `hardware_pipeline --nocapture` with
the test process at High priority; nobody streaming, input idle 8 min, GPU 3D 7%, CPU 31% (another session's Unity and
the Chrome Remote Desktop host running). `probe_encoders took 1.30 s` (about 9 s on 2026-11-05). Every scenario passed:
two IDR frames (the first and the requested one) and one frame after reference frame invalidation.

| Case | packets | captured | repeats | fps | kbps | latency ms min / p50 / p95 / max |
|---|---|---|---|---|---|---|
| HEVC 1080p60 static desktop | 84 | 7 | 76 | 23.0 | 2072 | 2.31 / 4.97 / 53.12 / 53.12 |
| HEVC 1080p60 moving window | 223 | 221 | 1 | 60.8 | 4477 | 4.82 / 5.85 / 7.44 / 20.55 |
| AV1 2160p60 moving window | 224 | 222 | 1 | 60.7 | 16455 | 16.01 / 16.71 / 18.57 / 31.46 |
| HEVC Main10 1080p60 moving window | 225 | 223 | 1 | 60.7 | 1494 | 5.07 / 6.48 / 7.71 / 18.88 |

Frame bytes (budget = bitrate / fps): HEVC 1080p IDR 37368-38833 of 41667, AV1 2160p IDR 69274 / 80098 of 104167 (max
frame 103655).

AV1 2160p60 p50 16.71 ms here against 12.40 ms on 2026-11-05 is not a regression: six more runs of that scenario the
same night (`META_DECK_TEST_SCENARIO="av1 2160p60"`, High priority, input idle 11 min) with
`META_DECK_TEST_NVENC_SPLIT_ENCODE` (Sunshine's `nvenc_split_encode` values) gave p50 10.98 / 4.70 / 15.97 ms with
`driver_decides` and 8.41 / 18.25 / 12.74 ms with `disabled`. Inside one run min and p50 stay about 1 ms apart, between
runs the whole distribution moves by up to one frame (min 3.51-17.28 ms): the latency includes where the capture
schedule starts against the display refresh, so compare runs only by many repeats. Split frame encoding has no
visible effect on AV1 2160p60 latency.

## Measured on the RTX 4090 desktop (driver 616.92, \\.\DISPLAY1 3840x2160 SDR, `cargo test -p meta-deck-video --test hardware -- --nocapture`)

`probe_encoders` (about 9 s, 10 probe sessions): H.264 passed (4:4:4 yes, HDR no), HEVC passed (4:4:4 8-bit yes, Main10 yes,
Rext10_444 no), AV1 passed (4:4:4 no, Main10 yes, Rext10_444 no), reference frame invalidation yes, `active_hevc_mode = 3`,
`active_av1_mode = 3`, `ServerCodecModeSupport = 0xF0301` (H264 | H264_HIGH8_444 | HEVC | HEVC_MAIN10 | HEVC_REXT8_444 |
AV1_MAIN8 | AV1_MAIN10), `MaxLumaPixelsHEVC = 1869449984`, applist `IsHdrSupported = 1`.

Pipeline runs of 4 s each (latency = packet received on the consumer thread minus the DWM present time of the captured frame,
repeat frames carry no timestamp). A topmost 96x96 test window moves every 8 ms for the "moving" cases. Every run: first packet
IDR with frame index 1, strictly increasing frame indices, the mid-stream IDR request produced a second IDR, the invalidation
range produced a frame flagged `after_ref_frame_invalidation`.

| Case | packets | fps | kbps | repeats | latency ms min / p50 / p95 / max |
|---|---|---|---|---|---|
| HEVC 1080p60 (desktop mostly idle) | 157 | 55.8 | 9184 | 7 | 2.18 / 7.76 / 18.74 / 31.68 |
| HEVC 1080p60 moving window | 185 | 60.1 | 10389 | 1 | 2.15 / 7.19 / 10.27 / 12.71 |
| AV1 2160p60 moving window | 188 | 60.0 | 39953 | 2 | 3.38 / 12.40 / 15.76 / 23.16 |
| HEVC Main10 1080p60 moving window | 186 | 60.3 | 4991 | 1 | 2.15 / 6.31 / 10.75 / 22.25 |

An earlier 2 s run with a quieter desktop produced 17 repeat frames at about 30 fps (the `minimum_fps_target` default of
`framerate / 2`). The repeat count depends on desktop activity; the test only reports it.
