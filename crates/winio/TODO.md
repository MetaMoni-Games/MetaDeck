# meta-deck-winio TODO

Open items only. Details and reasons are in `PORT_NOTES.md`.

## TODO[port]

1. Per-client touch/pen contexts (`allocate_client_input_context` / `client_context_t`) need the `InputPlatform` trait change
   proposed in `PORT_NOTES.md` (`alloc_client_input`, `ClientInput::touch_update/pen_update`); `crates/platform/src/input.rs`
   still has `touch_update` / `pen_update` on `InputPlatform` and `WinInput` owns one touchscreen and one pen tablet.
2. Verify with a Moonlight client that a silent default device with `continuous_audio` (10 five-millisecond
   packets per second, Sunshine's `REFERENCE_TIME / 1000` wait) does not cause client-side underruns; port is faithful.
3. First live run of SendInput, the synthetic pointer devices and the ViGEm X360/DS4 paths is a manual step: the tests
   never inject input, create a pointer device or plug a gamepad. DS4 extended report, rumble and lightbar are implemented
   from `ViGEmClient.cpp` but unverified until ViGEmBus is installed.

## Notes

- Not ported on purpose: `install_steam_audio_drivers` (the host never installs a driver) and `is_sink_available` (only `display_device.cpp` uses it).

## Cleared

- DS4 extended report submit, DS4 rumble/lightbar notifications and the 100 ms timestamp repeat (`vigem_raw`, `vigem_bus`).
- Pen hover, secondary/tertiary buttons, NumLock/PrintScreen/Pause scan codes: behaviour now follows `windows_backend.cpp`
  (any pen button toggles the barrel flag; keys without a table entry are sent as virtual keys).
- `rebind_gamepad` on `InputPlatform` and `WinInput`: `crates/platform/src/input.rs:155`, `crates/winio/src/win_input.rs:188`, driven by `crates/proto/src/input/retained.rs:93`.
- Audio sinks (`audio_control_t`, `get_audio_ctx_ref`): `crates/winio/src/audio_sink.rs`, `audio_context.rs`.
- `config::audio.stream` (audio off): `host/src/audio_bridge.rs:40`; custom `surround-params` parser (`rtsp.cpp` 1174-1195): `crates/gamestream/src/sdp.rs:188`, mapped to `StreamParams` at `host/src/audio_bridge.rs:24`.

## Operator actions

- Install ViGEmBus when gamepads are wanted (allocation retries on every request, no restart needed).
