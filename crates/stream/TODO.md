# meta-deck-stream TODO

Source of truth: `reference/sunshine/src/stream.cpp` (+ `stream.h`, the `input::alloc/reset` lifecycle of `input.cpp`,
`network.cpp` bind rules). Packet formatting lives in `crates/proto`; this crate is the session runtime.

## Open

- TODO[port] Source address of the control connection (`session->localAddress` from the ENet peer, `stream.cpp:717`) is not tracked:
  video batches go out without IP_PKTINFO when the socket is bound to the wildcard address, so the OS picks the source.
  Matters only on a multi-homed host.
- TODO[port] `streaming_will_stop` (`host/src/stream_host.rs:100`) does not run `display_device::revert_configuration()` or
  the tray update of `proc_t::terminate`; display-device handling is not ported (`docs/todo.md`).
- TODO[port] ENet host QoS option (`ENET_SOCKOPT_QOS`) of `net::host_create` is not set (tokio-enet has no such option).

## Notes

- `StreamHost` hooks are all defaulted in `src/host.rs`; the host implements them in `host/src/stream_host.rs`.
- `session_hang_detected()` is the 10 s join watchdog (`lifetime::debug_trap`); the default aborts the process.

## Deviations from stream.cpp (Rust constraints, behaviour on the wire is the same)

- FEC is computed for the whole frame before the first packet is sent (proto's `VideoPacketizer::packetize`
  returns every block); Sunshine encodes block by block between the paced sends. Only frames split into several FEC
  blocks (> ~200 packets at 20 %) see a later first send. Pacing, batch sizes and `ratecontrol_next_frame_start` follow
  Sunshine exactly.
- `ratecontrol_packets_in_1ms` is 0 for `packet_size > ~12 500` (division by zero in Sunshine); `step_offset` divides by
  `max(1, n)`. Normal Moonlight packet sizes (<= 1392) never reach this.
- Periodic min/max/avg latency loggers (`frame_processing_latency_logger`, `frame_*_latency_logger`) are not ported; the
  per-frame verbose line is a `trace!`.
- recvThread runs one blocking thread per UDP socket (50 ms read timeout so it notices shutdown) instead of one asio loop.
  Routing tables are `Mutex<HashMap>` instead of the `message_queue_queue` hand-off; `try_emplace` semantics are kept.
- Addresses in ping routing and the v1 control match are normalised (`IpAddr::to_canonical`) so a v4-mapped peer on a
  dual-stack socket still matches.
- ENet: tokio-enet's `Peer::disconnect_now` resets without sending the DISCONNECT command, unlike
  `enet_peer_disconnect_now` (which flushes first). Rejected peers and stopped sessions therefore get a graceful
  `peer.disconnect(0)` that goes out at the next `service()` call (no wait for the ack). `address_family = both` binds
  `::` for the ENet host through tokio-enet, which does not expose `IPV6_V6ONLY`; the UDP video/audio sockets do clear it.
  The ENet channel limit is 255 (`ENET_PROTOCOL_MAXIMUM_CHANNEL_COUNT`, what `enet_host_create(..., 0, ...)` expands to).
- Control thread service interval is `HostStreamConfig::control_service_interval` = 150 ms (Sunshine `iterate(150ms)`):
  queued rumble/HDR messages are sent at the next loop turn, so up to 150 ms after the platform queued them when the
  client is silent. Lower it in the host config if gamepad feedback feels late (not a Sunshine value).
- `StreamConfig::video.framerate` is carried for the integrator but stream.cpp never uses it (pacing is 80 % of 1 Gbps).

## Input pipeline

- Retained input: `SessionIo::input` is the host-wide `InputStore` (proto); the input thread calls `InputStore::alloc` with
  `input_session_id` (rebinds retained pads on resume), `Session::join` neutralises the pads (`input::reset`) and calls
  `terminate_gamepads()` when the last session ends with no app running (`stream.cpp` stop path).
- Input runs on one `stream::input` thread per session instead of Sunshine's shared task pool; timers use
  `InputHandler::next_deadline`/`tick`. `InputEvent` (display switch, cursor toggle) goes to `SessionIo::input_events`.
- The touch port `Event` is refreshed once per input loop turn (Sunshine refreshes per packet).

## Policy applied elsewhere (not this crate)

- LAN/WAN encryption mode and the `packetsize` cap are applied by the RTSP layer into `StreamConfig.encryption_flags_enabled`
  and `StreamConfig.packet_size` (rtsp.cpp); this crate takes the final values.
- `HostStreamConfig` (ping_timeout 10 s, fec_percentage 20, address family ipv4, base port 47989, bind address) mirrors
  `config::stream`/`config::sunshine` defaults; the host fills it from the settings document.

## Cleared
- Batched UDP send (`stream.cpp:1790-1892`): `crates/stream/src/video_send.rs` `send_packets` sends each pacing group with `meta_deck_winsys::net::send_batch` (WSASendMsg + UDP_SEND_MSG_SIZE over the contiguous `PacketBatch`) and falls back to one `send_to` per packet when it fails; measured on the development PC: a 3-segment batch arrives as 3 datagrams.

- Thread priorities (`adjust_thread_priority` High/Critical): `host/src/stream_host.rs:53` -> `winsys::priority`; called from `crates/stream/src/{audio_send,video_send,control}.rs`.
- Socket QoS (`enable_socket_qos`): `host/src/stream_host.rs:61` -> `winsys::qos` (`crates/winsys/src/qos.rs:173`), called at `crates/stream/src/av_session.rs:145,184`.
- High precision timer (`create_timer`): `host/src/stream_host.rs:77` (`WinTimer`).
- `streaming_will_start` / `streaming_will_stop` (MMCSS, priority class, timer resolution, nvprefs, Mouse Keys): `host/src/stream_host.rs:94,100` -> `winsys::streaming`.
- `app_running()` and `launch_session_clear()`: `host/src/stream_host.rs:84,88`.
- Audio source adapter (`AudioRunner` behind `AudioSource`): `host/src/audio_bridge.rs:38`; video side (`VideoSource`): `host/src/video_bridge.rs:87`.
