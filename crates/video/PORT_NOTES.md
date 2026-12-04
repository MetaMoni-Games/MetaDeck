# meta-deck-video port notes

Source: `reference/sunshine/src/video.cpp` (Windows path, encoders `nvenc` and `amdvce`), `video.h`, `config.cpp` (video block), `cbs.cpp` (`validate_sps`), `nvhttp.cpp`
(`get_codec_mode_flags`, serverinfo/applist), `rtsp.cpp` (probe-dependent SDP lines), `platform/windows/display_vram.cpp`
(`d3d_nvenc_encode_device_t`, `is_codec_supported`).

## Public surface

| Item | Sunshine |
|---|---|
| `VideoPipeline::new(VideoSettings, EncoderCapabilities)`, `run(ClientConfig, &VideoContext)` | `video::capture()` + `capture_async()` (blocks until the stream ends) |
| `VideoContext` (`packets`, `shutdown`, `idr`, `invalidate_ref_frames`, `hdr`, `touch_port`, `switch_display`, `display_cursor`) | the `mail::` queues/events used by `capture_async` / `encode_run` / `captureThread` |
| `Queue<T>`, `Event<T>` | `safe::queue_t` (32 items, drop-all-on-overflow) / `safe::event_t` (single slot, newest wins) |
| `VideoPacket { frame: EncodedFrame, frame_timestamp }` | `packet_raw_generic` + `after_ref_frame_invalidation` + `frame_timestamp` |
| `HdrInfo`, `VideoTouchPort`, `PortDisplay`, `make_port` | `hdr_info_raw_t`, `input::touch_port_t`, `video::make_port` |
| `probe_encoders(&VideoSettings)`, `EncoderProber` | `probe_encoders()` / `validate_encoder()` / `validate_config()` |
| `EncoderCapabilities` (`codec_mode_flags()`, `max_luma_pixels_hevc()`, `is_hdr_supported()`, `advertises_*`) | `active_hevc_mode`, `active_av1_mode`, `last_encoder_probe_*`, `get_codec_mode_flags()`, serverinfo/applist/SDP uses |
| `scm::*` | `SCM_*` from `moonlight-common-c/src/Limelight.h` |

Adapter hints for the integrator:
- `ClientConfig` = `video::config_t` field for field (all `i32`). `framerate_x100` = `framerateX100`.
- Per-session mail: create one `VideoContext`, keep clones for stream.cpp's side (raise `idr`, `invalidate_ref_frames`; pop
  `packets`, `hdr`, `touch_port`; raise `shutdown`; toggle `display_cursor`). `run` raises `idr` itself, like `capture()`.
- `EncoderCapabilities::codec_mode_flags()` is the `ServerCodecModeSupport` value; `max_luma_pixels_hevc()` is
  `MaxLumaPixelsHEVC`; `is_hdr_supported()` is the applist `IsHdrSupported`; `advertises_ref_pic_invalidation()`,
  `advertises_hevc_sprop_parameter_sets()`, `advertises_av1_rtpmap()` are the three probe-dependent RTSP DESCRIBE lines.
- Packets carry no `replacements`: Sunshine sets them only for avcodec packets of an encoder whose SPS lacks VUI; the
  AMF SPS on the 890M carries VUI (`crates/amf/TODO.md`), NVENC packets go out unmodified.
- `EncoderCapabilities::encoder` names the chosen encoder (`EncoderKind::Nvenc` / `Amdvce`); its flags follow the Sunshine
  tables (`nvenc`: `PARALLEL_ENCODING | REF_FRAMES_INVALIDATION | YUV444_SUPPORT | ASYNC_TEARDOWN`, `amdvce`:
  `PARALLEL_ENCODING`), so RFI and 4:4:4 are advertised for NVENC only and the AMF session is torn down on the encode thread.
- `validate_sps` (`sps.rs`) reads `vui_parameters_present_flag` of the first SPS in the IDR packet (ITU-T H.264 7.3.2.1.1,
  H.265 7.3.2.2.1 including `st_ref_pic_set` derivation) like `cbs::validate_sps`; a parse failure counts as no VUI.
- amdvce packets carry the capture timestamp only when their frame index equals the frame just sent (`encode_avcodec`
  `av_packet->pts == frame_nr`); NVENC packets always carry it (`encode_nvenc`).
- `VideoSettings::max_bitrate` is kept but not applied: Sunshine applies it only in the avcodec session
  (`make_avcodec_encode_session`), the NVENC path takes `client_config.bitrate` as is.
- `VideoSettings::nvidia_host.realtime_hags` and `fp16_sdr_gamma_encoded` are forwarded to the capture crate.

## Structural differences (needed by Rust ownership, behaviour kept)

- `display_t` is shared between threads in Sunshine. Here the capture thread owns the `Duplicator` and publishes an
  `Arc<DisplayShared>` (display geometry, HDR flag and metadata, adapter, dummy frame) behind a `Weak`, which is `display_wp`.
  The "wait until `display_wp.use_count() == 1`" reinit step becomes `Arc::strong_count == 1`.
- `make_nvenc_encode_device` creates a new D3D11 device per encode device; here the adapter is found by LUID
  (`IDXGIFactory4::EnumAdapterByLuid`) and `GpuDevice::new(.., Encode)` runs on the encode thread. HDR state is read when
  the display is created; a Windows HDR toggle invalidates the duplication, which reaches the same reinit path.
- `captureThread` serves a list of sessions in Sunshine; the port serves exactly one (`run`). The "initial capture ctx",
  `capture_ctx_queue` and the per-ctx `images` collapse into one `Event<Frame>` and an `AtomicBool` running flag. The capture
  thread ends when the stream ends (Sunshine ends it when the last reference to the shared thread is dropped).
- The image pool (12 images, 3 s trim) is inside `meta_deck_capture::Duplicator`.
- `frame_nr` starts at 1 and survives encoder re-creation, as the `int &frame_nr` of `capture_async`.
- `encode_run` ends with `StreamEncoder::teardown_async` (flag `ASYNC_TEARDOWN`). Only the NVENC encoder is torn down on the
  detached thread; the display `Arc` held by the session is released immediately, so a hung NVENC teardown cannot block a
  capture reinit (Sunshine's detached thread keeps the display alive).
- `wait_for_display_release` also stops when the stream is shutting down (Sunshine has no such exit).
- `capture_async` spins on `display_wp.expired()` without sleeping; the port calls `thread::yield_now()` in that spin.

## Kept reference behaviour worth knowing

- `minimum_fps_target`: `config.framerate / 2` is an integer division (59 -> 29). A client framerate of 1 gives target 0 and
  an infinite `max_frametime` in the reference; the port waits `Duration::MAX`.
- `encode_run` / `capture_async` retry immediately and forever when the session cannot be created (no back-off), exactly as
  the reference loop does; `make_encode_device` failure (D3D device) ends `run` with an error.
- `invalidate_ref_frames` is a single-slot event: if stream.cpp raises two ranges before the encode loop looks, the older
  one is lost (reference behaviour; `Event` reproduces it).
- Probe quirks reproduced bit for bit: `validate_config` returns `-1` on failure and `-1 & VUI_PARAMS` is non-zero, so a
  failed HEVC/AV1 max-ref probe still sets `VUI_PARAMETERS`; the autoselect probe of HEVC/AV1 is skipped (result `-1`) when
  H.264 passed with max reference frames, which makes `PASSED` false if the max-ref probe of that codec failed; capability
  bits of a codec that did not pass keep their initial "all set" value (the exported booleans AND them with `PASSED`).
- `hevc_mode`/`av1_mode` are accepted as 0..5 (`config.cpp` clamps the config file to 0..3; 4 and 5 are only meaningful
  for the CUDA 10-bit 4:4:4 path).

## Encoder selection

- `probe_encoders` walks Sunshine's list in order (`nvenc`, then `amdvce`; `quicksync` and `mediafoundation` are not
  ported): the codec-requirement loop when `hevc_mode` or `av1_mode` is 2 or more, then the fallback loop; an encoder that
  fails validation is removed from the list. `config::video.encoder` (encoder name) is not a setting here.
- `expect_failure` is true for an encoder other than the previously chosen one (`EncoderProber` keeps it across re-probes).
- `is_codec_supported` keeps the vendor table of `display_vram_t` and its AMF runtime checks (AV1 needs AMF 1.4.30,
  dynamic range needs 1.4.23; a missing DLL or export only warns).

## Defects in the reference (none changed)

- `validate_config` queues its probe packet on the global `mail::video_packets` queue shared with a live stream. The port
  uses no queue for probing, so this cannot interfere.
- No deviation from Sunshine behaviour that would belong in `docs/deviations.md` was needed.

## Duplicated code

- `thread_util.rs` is a copy of the priority/name helpers in `crates/winio/src/thread_util.rs` (winio pulls in Opus/ViGEm,
  which this crate must not depend on). Dedupe when a small shared crate exists.
