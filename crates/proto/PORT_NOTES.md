# meta-deck-proto port notes

Source of truth: `reference/sunshine/src/stream.cpp`, `input.cpp`, `input.h`, `crypto.cpp`; client side for byte layouts:
`reference/moonlight-common-c/src`. Rust reference for crate choices: `reference/moonshine`. Sunshine wins on every
difference; the differences found are listed here.

## Public surface

| Module | Sunshine source | Main items |
|---|---|---|
| `video` | `videoBroadcastThread`, `fec::encode`, `concat_and_insert`, `replace`, video AES-GCM prefix | `VideoPacketizer`, `VideoConfig`, `Frame`, `FrameType`, `Replacement`, `PacketBatch`, `header::{rtp_timestamp, packets_per_millisecond, send_batch_size}` |
| `audio` | `audioBroadcastThread`, `encode_audio`, `session::alloc` audio part | `AudioPacketizer`, `AudioConfig`, `AudioPackets` |
| `control` | `packetTypes`, `encode_control`, `send_feedback_msg`, `send_hdr_mode`, `controlBroadcastThread` handlers, `parse_control_packet` | `ControlCodec`, `ControlConfig`, `HostMessage`, `ClientMessage`, `packet_type::*` |
| `ping` | `recvThread` ping routing, `recv_ping` | `route`, `classify`, `SsPing`, `ML_FF_*` |
| `input` | whole `input.cpp` | `InputHandler`, `InputConfig`, `StreamTouchPort`, `InputPacket`, `InputEvent` |
| `crypto` | `crypto::cipher::{gcm_t, cbc_t}`, `SS_ENC_*` | `GcmCipher`, `cbc_encrypt`, `SS_ENC_*` |

Dependencies: `fec-rs` 0.1.0 (RS over GF(2^8), polynomial 0x11d), `aes-gcm` 0.10.3, `aes` 0.8.4 + `cbc` 0.1.2 (one RustCrypto
generation, no duplicate AES versions), `thiserror`, `tracing`. No `unsafe`, no async runtime, no OS calls.

## Video

- Wire layout, `blocksize = packet_size + 16`, `payload_blocksize = packet_size - 16`, FEC block count/alignment
  (`aligned_size`), per-block SOF/EOF flags, `fecInfo = index << 12 | data << 22 | percentage << 4` (computed in 64 bit and
  truncated to 32 bit like the C++), `multiFecBlocks`, `lastPayloadLen`, frame type 1/2/5, latency in 0.1 ms with
  `(us + 50) / 100` clamped to u16, IDR header replacement (first match only, `replace()`), AES-GCM prefix
  (`iv[12] | frameNumber | tag[16]`, IV = 64 bit LE counter + `'V'` at byte 11, whole shard encrypted incl. RTP header)
  are exactly Sunshine's.
- The parity of every block is computed over the shard exactly as Sunshine holds it at `fec::encode` time (RTP header
  zero, `fecInfo` zero); the RTP fields and `fecInfo` are written afterwards, so parity shards carry parity bytes in
  `streamPacketIndex`/`flags`/`extraFlags`/`multiFecFlags` like Sunshine's. The tests recover shards the way
  `RtpVideoQueue.c` does (patch RTP header, sequence, timestamp, `frameIndex`, `multiFecBlocks`).
- Differences from moonshine (Sunshine used): moonshine splits blocks evenly and has no frame type 5, no
  `aligned_size` rule, no multi-block parity percentage rule for `minRequiredFecPackets` (`percentage = 100 * parity /
  data`, parity forced to the minimum when percentage != 0), no IDR replacements.
- Deviations (Sunshine would crash or send garbage; here a typed error and **no state change**):
  - `FrameTooLarge`: a block of >= 1024 packets (Sunshine only logs "Encoder produced a frame too large to send" and
    sends it; the 10-bit `fecInfo` fields would be corrupt).
  - `FecShardLimit`: `data + parity > 255` after the minimum-parity rule (nanors returns NULL, Sunshine would then
    dereference it).
  - `VideoConfig` validation: `packet_size` must be 17..=65535 (`PACKETSIZE_MAX`, and `packet_size - 16` must be > 0),
    `fec_percentage` 0..=100 (`config.cpp` range).
- The send loop (pacing `ratecontrol_*`, 64 packet / 64 KiB batches, sockets, QoS, RTP timestamp base `video_epoch`,
  dupe-frame timestamp from `ratecontrol_next_frame_start`) belongs to `host/src/session/video.rs`. Helpers with the exact
  formulas are exported: `packets_per_millisecond`, `send_batch_size`, `rtp_timestamp` (90 kHz, round half to even like
  `std::chrono::round`), and `PacketBatch::block_packet_counts()` for per-block batching.
- Measured on the development PC (release, 200 KB frame, packet 1392, 20% FEC, min 2): 0.20 ms per frame, 0.32 ms with AES-GCM
  (single thread, fec-rs runtime SIMD). The `parallel` feature of fec-rs is not enabled.

## Audio

- RTP header `0x80`, payload type 97 (data) / 127 (FEC), `ssrc = 0`, sequence/timestamp big endian, timestamp advances by
  `packetDuration` per packet, FEC block of 4 data + 2 parity, FEC packet = RTP + 12 byte FEC header
  (`shardIndex`, 97, base sequence BE, base timestamp BE, ssrc 0) + parity, parity seqnums `seq + x + 1` (u16 wrap),
  parity matrix replaced by the OpenFEC one `{0x77,0x40,0x38,0x0e,0xc7,0xa7,0x0d,0x6c}` via `fec-rs`
  `set_parity_matrix` (same constant as `RtpAudioQueue.c`).
- Parity is computed over the payload only (not the RTP header), over `bytes` = size of the **last** packet of the block,
  with the six shard buffers persisting between blocks (stale tail bytes when sizes differ, like Sunshine). moonshine
  includes the RTP header in the shard and re-shifts the payload; on the wire the payload parity is identical.
- AES-128-CBC with PKCS#7, key = rikey, IV = `be32(rikeyid + sequence)` + 12 zero bytes, `rikeyid` = first four IV bytes
  big endian. `encrypt` flag = `SS_ENC_AUDIO` in the launch session. Output buffer 2048 bytes (`max_block_size`);
  a larger frame is an `AudioError` and nothing advances (Sunshine would overflow).

## Control stream

- Packet type table (17 entries) and all payload layouts are Sunshine's packed structs; the host->client builders are
  checked against the `queueAsyncCallback` parser of `ControlStream.c` in the tests.
- `ControlCodec::encode` = `encode_control`: `controlProtocolType == 13` -> envelope `0x0001 | len | seq | tag | ciphertext`
  with AES-GCM, IV `seq LE + 'H' 'C'` (12 bytes) when `SS_ENC_CONTROL_V2`, otherwise 16 bytes with `iv[0] = seq`; any other
  protocol type -> plaintext `type | payloadLength | payload` and the sequence is not consumed.
- `ControlCodec::decode` = `control_server_t::call` + the `IDX_ENCRYPTED` / `IDX_INPUT_DATA` handlers, including the drop
  of unencrypted messages on protocol 13, the legacy input path (`BE i32` length, GCM with the rolling 16 byte IV that is
  replaced by the last 16 bytes of the payload when `length >= 32`), and `InputData` extraction with the secondary
  header removed. Added bounds checks (Sunshine reads without them): runt/oversized envelope length, short loss-stats /
  RFI payloads, negative or oversized legacy input length.
- Not handled by Sunshine's host and therefore only surfaced as `ClientMessage::Unknown`: jumbo envelope `0x0002`,
  `SS_FRAME_FEC_PTYPE 0x5502`, `SS_LTR_FRAME_ACK_PTYPE 0x0350`, frame stats `0x0204`. Sunshine does not check client
  sequence numbers for replay; neither does this port.
- `ping::route` / `ping::classify` mirror `recvThread` (4 byte legacy ping routed by address, >= 20 byte `SS_PING` routed by
  its 16 byte payload) and `recv_ping` (payload substring match, legacy `"PING"` only without `ML_FF_SESSION_ID_V1`).

## Input

- All 16 handled `NV_*` / `SS_*` magics are decoded with the endianness Sunshine reads (mouse/scroll big endian,
  everything else little endian, `netfloat` = LE f32), and validated like `validate_input_packet` (declared size, fixed
  struct sizes, unicode <= 32 bytes). Unknown magics are valid and ignored.
- Per-client state kept in `InputHandler`: key press map (`BTreeMap` instead of `unordered_map`, so a disconnect releases
  keys in a deterministic order), side-specific modifier state and shortcut flags, key repeat, `mouse_press[5]`,
  left-button delayed release (`Enabled/Disabled/Pending` = `nullptr`/`0x01`/task id), scroll accumulators, 16 gamepad slots
  with the global slot mask, back-button -> HOME emulation, touch port, input queue with batching.
- Timers (`task_pool.pushDelayed` in Sunshine) are explicit: the host calls `tick(now)` when `next_deadline()` passes. Every
  method that can schedule takes `now: Instant`. Timers: key repeat (`key_repeat_delay`, then `key_repeat_period`), left button
  release 10 ms, HOME emulation (`back_button_timeout`, then 100 ms hold), connect mouse wiggle 100 ms (`client_connected`).
- `InputHandler::handle_packet` = `passthrough(vector)` + the worker task: validate, enqueue, then drain in turns of
  `packets_per_task = 32`. `queue_packet` + `process_queued` expose the two halves for a threaded host. Batching rules are
  `batch()` for every packet type, in the same check order.
- Deviations:
  - `batch(rel mouse / scroll / hscroll)` in Sunshine tests `if (!__builtin_add_overflow(...)) return terminate_batch`, which
    never batches without overflow and wraps on overflow. The comment says "batching is safe as long as the result doesn't
    overflow"; the port batches exactly when the 16-bit sum does not overflow.
  - `button_state_e::DOWN` is never assigned in Sunshine; the variant and its match arm are omitted.
  - The HOME emulation timer skips `gamepad_update` when the slot was freed meanwhile (Sunshine would pass id -1).
  - `Shortcut` actions (Ctrl+Alt+Shift+F1..F13 switch display, +N toggle cursor) are returned as `InputEvent`s through
    `take_events()` because they touch host globals (`mail::switch_display`, `display_cursor`).
  - `config::input` is a plain `InputConfig` with Sunshine's defaults (`key_repeat_delay` 500 ms, `key_repeat_frequency`
    24.9, keybindings `0x10->0xA0, 0x11->0xA2, 0x12->0xA4`, `back_button_timeout` -1 = `None`, `key_rightalt_to_key_win` adds
    `0xA5->0x5B` without overriding). Parsing it from settings is the host's job.
- `StreamTouchPort::from_display` is `video.cpp make_port` (needed to fill the touch port); `client_to_touchport`,
  `monitor_touch_port`, `scale_client_contact_area` follow `input.cpp` operation by operation in f32 (C++ `std::clamp`
  semantics instead of `f32::clamp`, which panics for inverted bounds).
- Retained input (`input.cpp` `retained_input_state`, `alloc`, `rebind_input`, `terminate_gamepads`): `InputStore` owns the one
  platform (`SharedPlatform`, created lazily by the factory like `platf::input()`), the global gamepad slot mask and a map
  `input_session_id -> GamepadSlots`. `InputStore::alloc` = `input::alloc` (a known id rebinds every attached pad to the new
  feedback queue, a pad whose rebind fails loses its slot and global index); `InputHandler::reset` = `reset_gamepads`
  (neutralise, no destroy); a retained handler's drop does not free pads. `terminate_gamepads` / `terminate_gamepads_for(id)`
  = `input::terminate_gamepads()` / `(session_id)`; dropping the store = `deinit_t`. A controller arrival (or multi
  controller packet) on a slot that already has a pad rebinds it instead of allocating (`alloc_gamepad` in `input.cpp`).
  A standalone `InputHandler::new` still owns its pads and frees them on drop.

## Gaps in `crates/platform` (not changed)

- No `supported_gamepads` / `probe_gamepads`, no `refresh_virtual_input` (libvirtualhid): not needed for ViGEmBus.
