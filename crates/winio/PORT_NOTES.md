# meta-deck-winio port notes

Scope: `reference/sunshine/src/audio.cpp`, `src/platform/windows/audio.cpp`, `src/platform/windows/input.cpp`,
`src/platform/windows/input.h`, `src/platform/virtualhid_input.cpp` (+ `src/input.cpp` for the call contract),
`reference/libvirtualhid` (`src/platform/windows/windows_backend.cpp`, `keylayout.hpp`, `src/core/runtime.cpp`) and
`reference/ViGEmClient` (`include/ViGEm/km/BusShared.h`, `include/ViGEm/Common.h`, `src/ViGEmClient.cpp`).
Windows only (`#![cfg(windows)]`). Public entry points: `AudioRunner` and `WinInput` (`impl InputPlatform`).

## Licence boundary

`reference/libvirtualhid/LICENSE.md` and `LICENSES/license-map.md`: the library source, non-driver backends and headers are
MIT; the Windows UMDF driver (`src/platform/windows/driver/`), the broker (`broker/`) and the entitlement/evaluation sources
are LizardByte SAL (paid licence). Only MIT files are ported: `windows_backend.cpp` (SendInput keyboard/mouse and the
synthetic pointer devices), `keylayout.hpp`, and the `core/runtime.cpp` wrappers that define how Sunshine's calls reach the
backend. Not ported: `WindowsHidKeyboard`, `WindowsHidMouse`, `WindowsGamepad`, `WindowsBackendContext` and the control
channel (UMDF/VHF). Sunshine falls back to SendInput when the licensed HID path is unavailable
(`windows_backend.cpp` `create_keyboard` / `create_mouse`, `driver_input_fallback_allowed`) and to ViGEmBus for gamepads
(`platform/windows/input.cpp` `alloc_gamepad`); this crate is exactly those two fallbacks.

## Source map

| Reference | Rust module |
|---|---|
| `audio.cpp` `stream_configs`, `map_stream`, `apply_surround_params`, frame size | `audio_config` |
| `audio.cpp` `encodeThread` (Opus multistream, bitrate, VBR off, 1400 byte packets) | `opus_encoder`, `audio_runner::run_encode_loop` |
| `audio.cpp` `capture` (capture loop, reinit retry every 5 s, queue of 30, drop-all on overflow) | `audio_runner::run_capture_loop`, `sample_queue`, `stop_signal` |
| `platform/windows/audio.cpp` `mic_wasapi_t`, `formats`, `create_waveformat` (f32 only) | `loopback` |
| `platform/windows/misc.cpp` `adjust_thread_priority`, `set_thread_name` | `thread_util` |
| `windows_backend.cpp` `submit_with_desktop_retry`, `sync_thread_desktop_with_win32`, `send_input` | `desktop_retry`, `send_input` |
| `windows_backend.cpp` `WindowsKeyboard`, `extended_key`, `can_map_virtual_key_to_scan_code`; `keylayout.hpp` | `keyboard`, `key_layout` |
| `windows_backend.cpp` `WindowsMouse`, `mouse_button_flags/data`, `scale_absolute_axis*`; `virtualhid_input.cpp` `pointer_viewports`, `update_mouse_viewport`, `abs_mouse` | `mouse`, `display_geometry` |
| `windows_backend.cpp` `WindowsSyntheticPointerDevice`, `SyntheticPointerApi` | `synthetic_pointer` |
| `windows_backend.cpp` `WindowsTouchscreen`; `virtualhid_input.cpp` `touch_update`, `touch_orientation` | `touchscreen` |
| `windows_backend.cpp` `WindowsPenTablet`; `virtualhid_input.cpp` `pen_update` | `pen_tablet` |
| `platform/windows/input.cpp` `x360_buttons`, `x360_update_state` | `x360_mapping` |
| `platform/windows/input.cpp` DS4 report init, buttons, dpad, special buttons, axes, motion, touch, battery | `ds4_report` |
| `platform/windows/input.cpp` `alloc_gamepad` type selection and warnings | `gamepad_select` |
| `platform/windows/input.cpp` `vigem_t`, notifications, `ds4_update_ts_and_send` | `vigem_bus`, `rumble` |
| `ViGEmClient.cpp` DS4 plugin / wait ready / unplug / `update_ex` / notification | `vigem_raw` |
| `src/input.cpp`, `Limelight.h` protocol constants used by the platform layer | `moonlight` |

## Input: how Sunshine's calls map onto the ported backend

| `platf::` call (`InputPlatform`) | libvirtualhid call in `virtualhid_input.cpp` | Backend behaviour (`windows_backend.cpp`) |
|---|---|---|
| `move_mouse` | `Mouse::move_relative` | `MOUSEEVENTF_MOVE`, dx/dy |
| `move_mouse_in_port` | `update_mouse_viewport` then `move_relative` | same; the viewport is only stored |
| `abs_mouse` | `update_mouse_viewport`, `move_absolute(x - vp.offset_x, y - vp.offset_y, vp.width, vp.height)` (float overload) | `MOUSEEVENTF_MOVE|ABSOLUTE|VIRTUALDESK`, `scale_absolute_axis_to_viewport` (or `scale_absolute_axis` when the viewport is empty) |
| `button_mouse` | `Mouse::button` | left/middle/right, X1 = `XBUTTON1`, X2 = `XBUTTON2`; unknown button logs `Unknown mouse button` |
| `scroll` / `hscroll` | `vertical_scroll` / `horizontal_scroll` (high resolution distance) | `MOUSEEVENTF_WHEEL` / `HWHEEL`, `mouseData = distance` |
| `keyboard_update` | `keyboard_event`: `uses_normalized_key_code = !(flags & SS_KBE_FLAG_NON_NORMALIZED)`, `prefer_native_scan_code = always_send_scancodes` | US table scan code when normalized, else `MapVirtualKeyW(VK, MAPVK_VK_TO_VSC)` when preferred and the key is not Win/Pause; scan code present -> `KEYEVENTF_SCANCODE` and `wVk = 0`; `KEYEVENTF_EXTENDEDKEY` when `extended` or `extended_key()` |
| `unicode` | `Keyboard::type_text` | UTF-16 units, all `KEYEVENTF_UNICODE` downs first, then all ups, one `SendInput` call |
| `touch_update` | `Touchscreen::place_contact / release_contact / cancel_contact / leave_contact` with the active-contact set | up to 10 contacts, flags kept per contact, edge flags cleared after a successful injection, every frame carries all contacts |
| `pen_update` | `PenTablet::button` for changed buttons, `place_tool` | one pen, pressure / tilt masks, any button toggles `PEN_FLAG_BARREL` |

Every `SendInput` and `InjectSyntheticPointerInput` goes through `submit_with_desktop_retry`: on failure it opens the input
desktop (`OpenInputDesktop(DF_ALLOWOTHERACCOUNTHOOK, FALSE, GENERIC_ALL)`), `SetThreadDesktop`, and retries once only when the
desktop handle differs from the last one this thread saw. Touch and pen devices are re-injected every 50 ms while a contact or
pen is active (`synthetic_pointer_repeat_interval`).

Remaining decisions that are not a reference line, with their backing:

- Per-monitor DPI awareness v2 at start (`display_geometry::ensure_per_monitor_dpi_awareness`): the same call as
  `reference/sunshine/src/platform/windows/display_base.cpp` lines 467-476.
- The touchscreen and pen devices are created in `WinInput::new` if `GetProcAddress` finds the three user32 entry points
  (`synthetic_pointer_available`, same check as `make_win32_synthetic_pointer_api`). Sunshine creates them in
  `client_context_t` (per client), see the proposal below.
- `PlatformCaps::PEN_TOUCH` = `native_pen_touch` and synthetic pointer availability (`input.cpp` `get_capabilities`:
  `supports_touchscreen || supports_pen_tablet`, which `windows_backend.cpp` sets from `synthetic_pointer_available`).
  `CONTROLLER_TOUCH` = controller enabled and gamepad choice is `auto` or `ds4` (`configured_gamepad_supports_controller_extensions`).
- `MapVirtualKeyW` runs on the calling thread's keyboard layout, as in the reference.
- Invalid UTF-8 text is dropped with a warning (`MultiByteToWideChar` with `MB_ERR_INVALID_CHARS` fails the call in the reference).
- `unsafe impl Send` for `StoredTouch` / `StoredPen`: they wrap `POINTER_*_INFO` values whose `sourceDevice` and `hwndTarget`
  handles are always null here; the structures are plain data owned by one mutex.

## ViGEm

- X360 stays on `vigem-client` 0.1.4 with `unstable_xtarget_notification`: plugin, wait ready, `XGamepad` updates, rumble
  notification thread. `large motor -> low_freq`, `small motor -> high_freq`, `strength * 256`, duplicate suppression with an
  initial `(0, 0)` as in `vigem_t::rumble`.
- DS4 talks to the bus itself (`vigem_raw`), on the overlapped handle that `Client::connect` opened, exactly like
  `ViGEmClient.cpp`: `IOCTL_VIGEM_PLUGIN_TARGET` over serials `1..=65535` with type 2 and ids `054C:05C4`, then
  `IOCTL_VIGEM_WAIT_DEVICE_READY` (best effort), `IOCTL_DS4_SUBMIT_REPORT` with the 71 byte `DS4_SUBMIT_REPORT_EX`
  (`ERROR_ACCESS_DENIED` -> invalid target, `ERROR_INVALID_PARAMETER` -> not supported, other errors ignored),
  `IOCTL_DS4_REQUEST_NOTIFICATION` (`DS4_REQUEST_NOTIFICATION`, 16 bytes, small motor before large motor) in a loop that ends on
  `ERROR_ACCESS_DENIED` / `ERROR_OPERATION_ABORTED`, `IOCTL_VIGEM_UNPLUG_TARGET`. IOCTL codes are computed with the
  `BUSENUM_*_IOCTL` formula and checked in tests against the values `vigem-client` hard-codes.
  Deliberate deviation: the notification loop also stops (with a warning) on any other error, where `ViGEmClient.cpp` loops forever.
- DS4 rumble goes out as `Feedback::Rumble`, the lightbar as `Feedback::SetRgbLed`, both de-duplicated against an initial zero
  state like `rumble()` / `set_rgb_led()`. Every motion, touch, battery and state update re-submits the report and the 100 ms
  repeat thread keeps the 16 bit timestamp advancing (`ds4_update_ts_and_send`).
- ViGEmBus missing: `WinInput::new` logs Sunshine's probe warning, `alloc_gamepad` returns `Err` and logs `Couldn't setup connection to ViGEm for gamepad support [..]`,
  mouse and keyboard are unaffected. The connection is retried on every allocation, so installing ViGEmBus later needs no restart.
  Nothing in this crate talks to a real bus in tests; the structures are only serialized and inspected.

## Trait additions

`rebind_gamepad` is applied (`vigem_bus::GamepadBus::rebind`): the rumble and lightbar filters and the sender live in one
shared `FeedbackRoute` per pad that the notification threads read, so a rebind swaps the sender and the client-relative
index, resets the filters and (DS4) re-sends the two motion event requests; an empty slot is an error.

Still proposed, not applied (`alloc_client_input` mirrors `allocate_client_input_context`):

```rust
pub trait InputPlatform: Send {
    fn alloc_client_input(&mut self) -> Box<dyn ClientInput>;
}

pub trait ClientInput: Send {
    fn touch_update(&mut self, touch_port: &TouchPort, touch: &TouchInput);
    fn pen_update(&mut self, touch_port: &TouchPort, pen: &PenInput);
}
```

- `alloc_client_input` mirrors `allocate_client_input_context` / `client_context_t`: one touchscreen and one pen tablet per
  client. `Touchscreen` and `PenTablet` in this crate are already independent objects, so `WinInput` would hand them out
  instead of owning one pair, and `InputPlatform::touch_update` / `pen_update` would move to `ClientInput`.

## What `crates/platform` also lacks

- No LI_* constants (touch events, controller types/capabilities, battery states, pen constants, `SS_KBE_FLAG_NON_NORMALIZED`,
  mouse buttons). `winio::moonlight` carries the ones it needs, copied from `Limelight.h`.
- `supported_gamepads` (config UI) does not exist.

## Audio specifics

- Capture format: shared mode loopback on the default render endpoint (`eRender`, `eConsole`), f32 interleaved,
  48 kHz, `AUTOCONVERTPCM | SRC_DEFAULT_QUALITY`, native channel mask taken from the mixer format when the channel count
  matches. The capture format table has 2/6/8 channels like Sunshine; only the capture format (f32) is ported, the other
  sample formats exist for the virtual sink (TODO.md).
- `default_latency_ms = REFERENCE_TIME / 1000` is Sunshine's expression (a 10 ms period waits 100 ms). Measured on the development PC
  with a silent default device and `continuous_audio`: 10 packets per second, each a 5 ms silence frame. With audible output
  the event fires every period (a 1.6 s system sound produced 315 frames of 5 ms, peak amplitude 0.356).
- Encoder: `OPUS_APPLICATION_RESTRICTED_LOWDELAY`, `OPUS_SET_BITRATE(stream.bitrate)`, `OPUS_SET_VBR(0)`, nothing else.
  Packets are encoded into a 1400 byte buffer.
- `AudioConfig.mask` and `AudioFlags.host_audio` are carried like `config_t` but not used by capture.
- Encode failure: Sunshine stops the packet queue; the runner stops the sample queue and raises its stop signal, so
  `is_running()` turns false and the callback is not called again.
- `AudioRunner::start` reports initialisation errors to the caller instead of waiting for shutdown; the log line
  `Unable to initialize audio capture. The stream will not have audio.` is still emitted.

## Unsafe inventory

- `opus_encoder`: FFI to `audiopus_sys`. `OpusMultistreamEncoder` is `Send` because one thread owns the encoder state at a time.
- `loopback`: COM/WASAPI calls, `GetMixFormat` memory freed with `CoTaskMemFree`, packet data copied byte-wise.
- `vigem_raw`: `DeviceIoControl` / `GetOverlappedResult` on the handle owned by the `Arc<Client>` that every user keeps alive;
  the request structures live on the calling stack until the wait returns.
- `thread_util`, `display_geometry`, `keyboard` (`MapVirtualKeyW`), `send_input`, `desktop_retry`, `synthetic_pointer`: single Win32 calls.
  Device handles are stored as `isize` so the owning types stay `Send`.
- `touchscreen` / `pen_tablet`: the two `unsafe impl Send` above and union reads in tests.

## Tests

`cargo test -p meta-deck-winio`: pure mappings and state machines (stream table, Opus encode of all configs, key table spot
checks, keyboard scan/extended rules with fake lookups, text events, absolute axis maths, desktop retry logic with fake submit
and sync closures, touch and pen state machines with a recording injector, DS4 report serialization offsets, ViGEm IOCTL codes and
structure sizes, gamepad selection, rumble/lightbar filters, DS4 touch and battery vectors from the Sunshine tests). Hardware
tests are read-only probes: loopback capture and Opus encode of the default render endpoint, 2/6/8 channel capture open, user32
synthetic pointer entry points, virtual screen size, `MapVirtualKeyW` prefix for the Windows key. The ignored test
`loopback::tests::loopback_hears_a_system_sound` plays `C:\Windows\Media\Alarm01.wav` once. No test calls `SendInput`, creates a
synthetic pointer device, or plugs a virtual gamepad.
