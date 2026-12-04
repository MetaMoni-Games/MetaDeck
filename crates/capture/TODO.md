# meta-deck-capture - status and open items

Port of Sunshine `platform/windows/display_base.cpp`, `display_vram.cpp`, `video_colorspace.cpp` and the HLSL shaders under
`src_assets/windows/assets/shaders/directx` (copied byte-identical into `shaders/directx`, embedded with `include_str!`,
compiled at runtime with `D3DCompile` exactly like `platf::dxgi::init()`, includes resolved from the embedded table).
Windows only. Measured on the development PC (RTX 4090 on `\\.\DISPLAY1`, 3840x2160 at 59.997 Hz, SDR, capture format B8G8R8A8_UNORM).

## Integration contract (host and nvenc crate)

Threads and devices follow Sunshine: two D3D11 devices on the adapter that owns the output.

1. `Duplicator::new(&CaptureConfig)` - selects the output (default = primary monitor), creates the capture device, raises GPU
   priority, starts DXGI output duplication. `CaptureConfig::for_stream(framerate)`; set `framerate_x100`,
   `hdr_requested` (`dynamicRange > 0`), `adapter_name`, `output_name` from the session / settings.
2. `duplicator.create_encode_device()` -> `GpuDevice` (D3D11 device + immediate context created with
   `D3D11_CREATE_DEVICE_VIDEO_SUPPORT`, GPU thread priority 7). **The nvenc crate opens its NVENC session on
   `encode_device.device()` and creates its input texture on that same device** (`D3D11_BIND_RENDER_TARGET`; NV12, P010,
   AYUV, or R16_UINT with height x 3 for 10-bit 4:4:4 through CUDA interop).
3. `Converter::new(&encode_device, &nvenc_input_texture, ConverterConfig::for_display(duplicator.info(), out_w, out_h,
   OutputFormat, SunshineColorspace, fp16_sdr_gamma_encoded))`. The texture format and size are validated. Colourspace for a
   client config: `SunshineColorspace::from_client_config(encoderCscMode, dynamicRange, duplicator.is_hdr())`; change later
   with `converter.apply_colorspace(..)`.
4. Capture thread: `let mut capture_loop = duplicator.capture_loop();` then `capture_loop.next(CursorMode)` in a loop. It is
   `display_base_t::capture()` one iteration per call (factory `IsCurrent`, frame pacing group, 200 ms timeout,
   10 ms idle sleep). Results: `Capture::Frame(Frame)` (= `push(img, true)`), `Capture::Timeout` (= `push(nullptr, false)`,
   the encoder repeats its last frame), `Capture::Reinit` (drop everything and build a new `Duplicator`, `Converter`,
   NVENC session), `Capture::Interrupted`, `Capture::Error`. `duplicator.snapshot(timeout, CursorMode)` is the raw
   `snapshot()` for callers that pace themselves. `duplicator.interrupt_handle()` stops a blocked image-pool wait.
5. Encode thread: `converter.convert(&frame)` renders the frame (cursor already blended) into the NVENC input texture.
   `Frame` is `Send`; keep it alive until the conversion finished (the pool recycles an image when no `Frame` refers to it,
   pool size 12 as in `video.cpp`). `Frame::change()` tells whether the desktop image or only the cursor changed,
   `Frame::timestamp()` is the DWM present time mapped to `Instant`.
6. First IDR before any desktop frame exists: `duplicator.dummy_frame()` is a blank frame (`Frame::is_blank()`), converting
   it leaves the cleared output (this is `alloc_img` + `dummy_img` + `convert`).
7. HDR: `duplicator.is_hdr()` and `duplicator.hdr_metadata()` (`HdrMetadata` = `SS_HDR_METADATA` fields, same scaling).
8. `needs_encoder_reenumeration()` and `display_names()` are the free functions of `display_base.cpp`
   (`needs_encoder_reenumeration()` answers false for a stale factory when the adapters that own an output are unchanged,
   `mark_encoders_enumerated()` records that state after a probe: `docs/deviations.md`). Call
   `display_names()` before `Duplicator::new` (a second duplication of the same output from the same process fails, as in
   Sunshine).
9. Host duties outside this crate: `set_thread_name("video::capture")` / `adjust_thread_priority(Critical)` and display
   switching live in `crates/video/src/capture_thread.rs:172,203`. Not ported: the display-device (resolution / HDR
   toggle) configuration (`docs/todo.md`).

Keyed-mutex protocol: capture side takes key 0 around `CopyResource` + cursor blend, the converter takes key 0 around its draw
(`img_d3d_t::capture_mutex` / `encoder_mutex`). Rotation is applied by the vertex shaders (`rotate_texture_steps`).

## Ported (Sunshine reference -> here)

- display_base.cpp: adapter/output selection incl. 2 tries with display wake, `test_dxgi_duplication`, `display_names`,
  `DuplicateOutput1` with the FP16 / B8G8R8A8 / B8G8R8X8 / R8G8B8A8 list and `DuplicateOutput` fallback (2 attempts, 200 ms),
  `AcquireNextFrame` status mapping, protected-content warning, D3D11 device creation (same 7 feature levels, flags 0),
  GPU scheduling priority (SeIncreaseBasePriority privilege, HAGS query through D3DKMT, `D3DKMT_SCHEDULINGPRIORITYCLASS`
  realtime / high rule), `SetGPUThreadPriority(7)`, `SetMaximumFrameLatency(1)`, per-monitor-v2 DPI awareness, thread desktop
  sync, `ES_DISPLAY_REQUIRED`, high-resolution waitable timer, frame pacing group + adjusted client frame rate + overshoot
  logger, HDR detection and metadata, output colour space logging, refresh rate detection, `needs_encoder_reenumeration`.
- display_vram.cpp: cursor shape -> alpha and XOR images (colour, masked colour, monochrome), GPU cursor viewport for all four
  rotations, alpha / invert blend states, cursor VS / PS (+ HDR white normalisation, 300 / 80), full `snapshot()` state machine
  (surface vs image, delayed surface destruction, dummy fallback), shared NT handle + keyed mutex images, image pool with
  trimming, converter (shader plan per format, downscaling UV shaders, viewports with letterbox, subsample offset, rotation,
  RTV formats, black texture clear, FP16 transfer selection, colour matrix constant buffers).
- video_colorspace.cpp: `colorspace_from_client_config`, `colorspace_to_string`, `colorspace_is_hdr`,
  `color_vectors_from_colorspace` (generated from the same Kr/Kb formulas, checked against independent Python float32 numbers).
- video.h: `framerate_to_rational`, `framerateX100_to_rational`, `capture_frame_interval`.
- Output formats: NV12, P010, AYUV, Y410, R16_UINT planar 4:4:4 (`OutputFormat`).

## Not ported (on purpose)

- WGC capture (`display_wgc.cpp`, `display_wgc_vram_t`, `wgc_capture_t`): DXGI duplication only.
- RAM path (`display_ram.cpp`, `display_ram_t`, `display_ddup_ram_t`) and all AVCodec / AMF / QSV encode devices.
- `avcodec_colorspace_from_sunshine_colorspace` (FFmpeg enums): the NVENC path maps colours in
  `nvenc_colorspace_from_sunshine_colorspace` (nvenc crate).
- `display_vram_t::is_codec_supported` vendor checks (the development PC has only NVIDIA for NVENC).
- MinHook patch of `win32u!NtGdiDdDDIGetCachedHybridQueryValue` (`NtGdiDdDDIGetCachedHybridQueryValueHook`): it only prevents DXGI
  output reparenting on hybrid-GPU laptops. The development PC's only display is attached to the RTX 4090 and duplication works without it
  (hardware test `output_is_selected_on_the_nvidia_adapter`). TODO[port] revisit if the display ever moves to the iGPU.

## Deviations and assumptions (check these)

- TODO[port] `qpc_time_difference`: the reference snapshot computes `(counter1 - counter2) * frequency / 1e9`, which is
  dimensionally wrong (would map every frame time to about "now"). Implemented as `(counter1 - counter2) * 1e9 / frequency`
  (`qpc.rs`, unit tested). Confirm against upstream Sunshine when the repository is refreshed.
- Default output: Sunshine maps an empty `output_name` through libdisplaydevice (`getDisplayName("")`, submodule not in the
  snapshot). Assumed result = primary monitor (`MonitorFromPoint(0,0,DEFAULTTOPRIMARY)` matched against `DXGI_OUTPUT_DESC.Monitor`);
  if the primary output cannot be duplicated the first capturable output is used (Sunshine's old default).
- TODO[port] `av_d2q` (used by `framerateX100_to_rational` for rates that are not NTSC multiples) is re-implemented from the
  FFmpeg `libavutil/rational.c` algorithm; FFmpeg is not in `reference/`. Exact-representable rates are unit tested (144, 25,
  143.75, 59.97); compare against FFmpeg for odd rates before relying on them.
- `snapshot` releases the DXGI frame before returning (the `Frame` owns a copy). Sunshine releases it in `release_snapshot()`
  right after the push callback; a `ReleaseFrame` failure is reported on the next call (`Reinit` or `Error`).
- Image pool: `pull_free_image` waits in 1 ms steps like Sunshine; it returns `Interrupted` when the interrupt handle is set.
- Shader compile flags follow `NDEBUG`: debug builds add `D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION`.
- `nv_realtime_hags` defaults to true (Sunshine default). With HAGS on and the process elevated this requests the REALTIME GPU
  priority class; without admin Windows refuses and a warning is logged. Hardware tests set it to false (HIGH class).
- P010 / NV12 bars: Sunshine clears the Y plane to 0 and UV to 0.5 (not limited-range black); kept as is.
- Y410 render-target textures cannot be created on the RTX 4090 (`E_INVALIDARG`); NVENC never uses Y410 (it uses AYUV for 4:4:4
  8-bit and R16_UINT through CUDA for 10-bit). The Y410 path stays ported for completeness and is skipped by the hardware test.

## Hardware test results (development PC, `cargo test -p meta-deck-capture`)

All 114 tests pass (about 20 s). The 14 hardware tests (`src/hardware_tests.rs`) skip with a message when no capturable
output exists and otherwise check: adapter is the RTX 4090 and primary output `\\.\DISPLAY1` 3840x2160 59997/1000 Hz;
`display_names()`; `snapshot` returns frames (a 64x64 magenta test window is shown briefly in the top-left corner so a static
desktop still presents a frame; no input is injected); the capture loop; dummy frame; a real desktop frame converted to NV12
and P010 (the magenta window is found with the exact BT.709 limited code values); synthetic frames for six colours in NV12 and
P010 against the closed-form BT.709 limited matrix, Rec.601 / BT.709 / BT.2020 full-range NV12, letterbox bars and centring,
the downscaling UV shaders, FP16 linear -> sRGB (SDR), FP16 80-nit white -> PQ (P010, HDR policy), AYUV, planar R16 4:4:4.

## Open items

- TODO[port] HDR display path (cursor white normalisation + PQ shaders on a real HDR capture) is only synthetic tested; the
  display is SDR. Re-test with Windows HDR enabled.
- TODO[port] Rotated displays (90 / 180 / 270) are covered by pure math tests only; no rotated monitor on the development PC.
- TODO[port] `D3D11_CREATE_DEVICE_DEBUG` toggle (`D3D11_CREATE_DEVICE_FLAGS`) is a constant 0 in Sunshine; no switch added.

## Test notes
- `hardware_tests::real_desktop_frame_converts_to_nv12_and_p010` is `#[ignore]` (2026-11-05): it shows a magenta window in the
  top-left corner of the live desktop and fails whenever another window covers it (27 real frames converted correctly, but the
  window was hidden). Conversion accuracy is covered by the synthetic-frame tests; run it by hand with
  `cargo test -p meta-deck-capture -- --ignored real_desktop` on an idle desktop.

## Cleared

- Frame pacing against the encoder's repeat-frame logic: `crates/video/src/encode_loop.rs` + `minimum_fps.rs` consume `Capture::Timeout`; cadence and repeat counts measured in `crates/video/TODO.md` (video hardware test).
- Capture thread name/priority and display switching: `crates/video/src/capture_thread.rs:172-173,203`.
