# meta-deck-proto TODO

Open items only. Each item is something the references do not determine, or something that belongs to another crate.

## Open

- TODO[port] Retained input keeps the gamepad slots, modifier/shortcut flags, scroll accumulators and touch port per client, but
  not Sunshine's `input_queue` (`input.cpp` `input_t::input_queue`): it lives in `InputHandler::queue` and starts empty on
  resume. Also fresh per session: the key press map, the key repeat and the left-button delay state (`KeyboardState`,
  `MouseState`). Per-client touch/pen contexts (`client_context`) need the `InputPlatform` trait change proposed in
  `crates/winio/PORT_NOTES.md`.
- TODO[port] No automated interop test with the `moonlight-common-c` binary (video decrypt/FEC recovery, audio FEC, encrypted
  control, input); the unit and integration tests decode with logic transcribed from it. Streaming to the official Moonlight PC
  client is a manual run.
- TODO[port] FEC throughput at the highest settings (4K 120 fps, 150+ Mbps): measured 0.2 ms per 200 KB frame single threaded;
  enable the `parallel` feature of fec-rs only if the host profile shows it is needed.

## Notes

- HDR metadata values for `HostMessage::HdrMode` come from the display/NVENC side (`video::hdr_info_t`), not decided here.
- The UDP ping handshake helpers (`ping`) are provided here; the host-side duties (RTP timestamps, pacing, `InputConfig`) live in
  `crates/stream` and `host/`.

## Cleared

- Retained per-client input (gamepad slots, modifier/shortcut flags, scroll accumulators, touch port): `crates/proto/src/input/client.rs` (`ClientInput`), `retained.rs` (`InputStore::alloc`, rebind on resume).
- `InputEvent::{SwitchDisplay, ToggleCursor}` applied: `host/src/gs_host.rs:233` (`switch_display`, `display_cursor`).
- `InputHandler::tick` at `next_deadline()`: `crates/stream/src/input.rs:89,125`.
- RTP timestamp base and send pacing/batching: `crates/stream/src/video_send.rs` (`rtp_timestamp`, `send_batch_size`).
- `InputConfig` built from the settings document: `host/src/config_map.rs:80` (`input_config`).
