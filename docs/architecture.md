# Architecture

## Goal
One Rust binary `meta-deck-host` on a Windows PC that a Moonlight client can pair with and stream from: desktop
video (NVENC on NVIDIA, AMF on AMD), system audio (Opus), keyboard/mouse/touch/pen/gamepad input back. It is a port of
LizardByte/Sunshine restricted to Windows and to those two encoders.

Paths that start with `reference/<project>/` in this file, in `docs/deviations.md` and in the crate notes name files of
the upstream snapshots listed in `THIRD-PARTY.md`. The snapshots are not part of this repository; the few upstream files
the build and the tests read are under `crates/*/vendor/`, `crates/winsys/assets/` and `crates/capture/shaders/`.

## Ports (Sunshine `config.cpp`, `nvhttp.h`, `rtsp.h`, `stream.h`; base port 47989)
| Port | Offset | Use | Sunshine |
|---|---|---|---|
| 47984/tcp | -5 | nvhttp HTTPS (paired clients, client certificate) | `nvhttp::PORT_HTTPS` |
| 47989/tcp | 0 | nvhttp HTTP (serverinfo, pair) | `nvhttp::PORT_HTTP` |
| 47998/udp | +9 | video stream | `stream::VIDEO_STREAM_PORT` |
| 47999/udp | +10 | control stream (ENet) | `stream::CONTROL_PORT` |
| 48000/udp | +11 | audio stream | `stream::AUDIO_STREAM_PORT` |
| 48010/tcp | +21 | RTSP | `rtsp_stream::RTSP_SETUP_PORT` |
| 47990/tcp | +1 | web UI in Sunshine - **not ported** (no web pages) | `confighttp` |

## Port map
| Sunshine | Here |
|---|---|
| `platform/common.h` input structs and functions | `crates/platform` (`InputPlatform` trait) |
| `stream.cpp` (packetization, FEC, encryption, control messages) | `crates/proto` (`video`, `audio`, `control`) |
| `stream.cpp` (session, broadcast threads, ENet loop, ping handshake) | `crates/stream` |
| `input.cpp` | `crates/proto` (`input`: packet decoding + logic, calls `InputPlatform`) |
| `nvhttp.cpp`, `crypto.cpp`, `httpcommon.cpp` | `crates/gamestream` (`nvhttp`, `pairing`, `identity`) |
| `rtsp.cpp` | `crates/gamestream` (`rtsp`) |
| `platform/windows/display_base.cpp`, `display_vram.cpp`, shaders `src_assets/windows/assets/shaders/directx` | `crates/capture` |
| `nvenc/*` (d3d11 native path, `nvenc_d3d11_on_cuda.cpp` for 10-bit 4:4:4: `crates/nvenc/src/cuda.rs`), the nvenc part of `video.cpp` | `crates/nvenc` |
| encoder `amdvce` of `video.cpp` (avcodec session, `encode_avcodec`) + FFmpeg 9.0.2 `amfenc*.c`, `hwcontext_amf.c` + AMF SDK 1.5.3 C interface | `crates/amf` (`crates/amf/PORT_NOTES.md`) |
| `video::config_t` fields, `video_colorspace.h` `sunshine_colorspace_t`, `video::framerate_to_rational` | `crates/codec` (shared by `nvenc` and `amf`) |
| `cbs.cpp` `validate_sps` | `crates/video` (`sps.rs`) |
| `audio.cpp`, `platform/windows/audio.cpp` | `crates/winio` (`audio`) |
| `platform/windows/input.cpp` (SendInput, ViGEm) | `crates/winio` (`input`) |
| `video.cpp` capture/encode loop | `crates/video` (host `video_bridge.rs` feeds it into `crates/stream`) |
| `process.cpp` (apps, launch, prep commands), `nvprefs`, `misc.cpp` streaming hooks | `crates/winsys` (host `apps.rs`, `gs_host.rs`, `stream_host.rs`) |
| `config.cpp` | `host/src/settings.rs` (`HostConfig`: Sunshine's keys and defaults), `host/src/config_map.rs` |
| `platform/windows/publish.cpp` (mDNS) | `host/src/mdns.rs` (`mdns-sd`) |
| `confighttp.cpp` `updateClient`, `unpair` (web UI `Clients`) | `host/src/client_control.rs` (`clients enable|disable|remove`, `clients rename`) |
| web UI `Pin.vue` + `confighttp.cpp` `/api/pin`, tray notification | `host/src/pin_entry.rs`, `crates/winsys/src/pin_prompt.rs` |
| `upnp.cpp`, the rest of `confighttp.cpp`, `system_tray.cpp`, Linux/macOS, QSV/Media Foundation/VAAPI/software, `cbs` SPS rewrite | not ported |

## Crate contracts
Each crate is owned by one module of work and talks to the others only through these surfaces.

- `meta-deck-platform`: plain data types and `trait InputPlatform` (Sunshine `platf::` input functions). No OS code.
- `meta-deck-proto` (pure, no OS calls, fully unit tested):
  - `video`: packetizer = encoded frame bytes + frame metadata -> UDP payloads (RTP + NV video header, Reed-Solomon FEC
    blocks via `fec-rs`, optional AES-GCM video encryption) exactly as `stream.cpp` `videoBroadcastThread`.
  - `audio`: Opus frame -> RTP payloads + FEC (RS 4+2) + AES-CBC as `audioBroadcastThread`.
  - `control`: message type ids, encrypted control v2 (AES-GCM) framing, builders for host -> client messages
    (rumble, HDR, termination, ...) and parsers for client -> host messages (IDR request, ref frame invalidation, loss
    stats, input).
  - `input`: `InputHandler` over `Box<dyn InputPlatform>` = `input.cpp` logic (key mapping, gamepad slots, touch port);
    `InputStore` keeps one `ClientInput` per paired client across pause/resume like Sunshine's retained `input_t`
    (gamepads, shortcut flags, modifier keys, left-button delay, scroll accumulators, touch port).
- `meta-deck-gamestream` (tokio): server identity (uniqueid + RSA cert/key), paired client store, nvhttp HTTP/HTTPS
  with client certificates, the PIN pairing state machine, RTSP. It calls the host through a trait it defines
  (`GameStreamHost`: server info, app list, launch/resume/cancel, start/stop stream session, PIN source).
- `meta-deck-capture` (Windows): D3D11 device on the adapter that owns the output, DXGI output duplication, cursor,
  colour conversion and scaling into a caller-provided texture (the encoder input texture).
- `meta-deck-nvenc` (Windows): NVENC session on the same `ID3D11Device`; owns its input texture; `encode` returns the
  bitstream + frame index + IDR flag; reference frame invalidation; HDR/colour metadata.
- `meta-deck-amf` (Windows): AMF encoder on the same `ID3D11Device` (`amfrt64.dll` from the AMD driver, loaded at run
  time); owns its NV12/P010 input texture; `encode_frame` returns every packet of one submitted frame (index = PTS);
  no reference frame invalidation (an IDR is requested instead) and no 4:4:4, like Sunshine's `amdvce`.
- `meta-deck-codec`: plain types shared by both encoders (`VideoConfig`, `Colorspace`, `PixelFormat`, `EncodedFrame`,
  `framerate_to_rational`); `meta-deck-nvenc` re-exports them.
- `meta-deck-winio` (Windows): WASAPI loopback -> Opus (multistream) frames; audio sinks like Sunshine's
  `audio_control_t` (`audio_sink`, `audio_context`: when the client does not want host audio the first stream makes
  Steam Streaming Speakers the default render device in the stream's layout, captures it directly and the last stream
  restores the previous default; start-up moves the default off Steam Streaming Speakers if a crash left it there);
  `WinInput: InputPlatform` (SendInput, ViGEmBus X360/DS4 with feedback).
- `meta-deck-winsys` (Windows): apps and prep commands (`process.cpp`), `nvprefs`, streaming hooks of `misc.cpp`,
  the PIN window, the clipboard watcher, log rotation, batched UDP send, QoS.
- `meta-deck-video`: the capture/encode loop of `video.cpp` and the encoder probe.
- `meta-deck-stream`: stream sessions, the broadcast threads, the ENet control loop.
- `meta-deck-host` (host): settings, state dir, sessions, mDNS, CLI.

## Clipboard (not Sunshine)
- `meta-deck-winsys::clipboard::spawn_watcher` ports Chrome Remote Desktop's host clipboard (`remoting/host/clipboard_win.cc`,
  Chromium 100.0.4896.127): a message-only window + `AddClipboardFormatListener`; on `WM_CLIPBOARDUPDATE` it reads
  `CF_UNICODETEXT` (`OpenClipboard` up to 5 attempts 5 ms apart, `CloseClipboard` under `ImpersonateAnonymousToken`) and
  turns CRLF into LF (`ReplaceCrLfByLf`). Text only, like CRD.
- `meta-deck-gamestream::ClipboardFeed` (a `tokio::watch` of sequence number + text) is offered by `GameStreamHost::clipboard`;
  `GET /metaremote-clipboard?seq=N` on nvhttp HTTPS only (paired client certificate): seq 0 or a number above the host's ->
  `<seq>` of the host with `<changed>0` (baseline, the copy made before the stream is not sent, like CRD); a newer copy ->
  `<changed>1` + `<text>` = upper-case hex of the UTF-8 text; otherwise the request waits up to 5000 ms (`CLIPBOARD_WAIT`)
  for the next copy. Requests of this path are logged at debug level.
- A client that knows the endpoint long-polls it while a stream is connected and puts each copy on its own clipboard.
  The official Moonlight clients do not use it.
- Client to PC (CRD `ClipboardWin::InjectClipboardEvent`): `GET /metaremote-clipboard-set?text=<hex of the UTF-8
  text>` on nvhttp HTTPS only (paired client certificate). The host hands the text to the watcher's window thread
  (`ClipboardInjector`, `PostMessageW(WM_APP)`), which turns LF into CRLF (`ReplaceLfByCrLf`: every `\n`, so `\r\n` becomes
  `\r\r\n` like CRD), opens the clipboard (5 attempts 5 ms apart), empties it and sets `CF_UNICODETEXT`. Answers: `200`,
  `400` (no `text`, not hex - odd length or a non-hex digit -, not UTF-8: logged as CRD's `ClipboardEvent: data is not
  UTF-8 encoded.`), `503` (no watcher), `500` (the window did not take the message). The PC then sees its own
  `WM_CLIPBOARDUPDATE` and the long poll sends the text back, as CRD's host does. The text value is never logged.
  Sources: `reference/chromium-remoting/` (Chromium 100.0.4896.127, BSD-3-Clause: `remoting/host/clipboard_win.cc`,
  `remoting/base/util.cc`).

## MetaDeck screen endpoint (not Sunshine)
A second way in for the MetaDeck headset client, next to GameStream and sharing its capture, encoder and input code.
The protocol is `docs/deck-protocol.md`; nothing in it is GameStream. Built in steps; what exists so far:
- `host/src/deck_wire.rs`: reads client messages and writes host messages. Tested against the byte examples of the
  protocol text. It is written from that text only - the MetaDeck client has its own implementation and no code is
  shared in either direction.
- `host/src/deck_input.rs`: turns a pointer, button, wheel, key or text message into the bytes of the GameStream input
  packet that `InputHandler` already understands (magic and size constants from `crates/proto/src/input/packet.rs`; the
  field offsets are the ones `InputPacket::parse` reads, and every test parses the built packet back with it). So
  releasing held keys on disconnect, coordinate mapping and the scroll settings stay in one place. Pointer positions
  are clamped inside the stream size. `InputHandler` keeps only the low byte of a key code, so a `key` above `0xFF` is
  not forwarded; a stream wider or taller than 32767 cannot be described by the absolute mouse packet and is refused.
- `host/src/deck_session.rs`: one session over any byte stream. It reads `hello`, answers `config` or `refuse`
  (checks in this order: version, then a request that cannot be served - a zero field, a size above 32767 or a host
  with no working encoder, which is asked for only after a `hello` of the right version - then
  the codec; HEVC is chosen when both sides have it because it needs fewer bits for the same picture, H.264
  otherwise), then forwards frames and input until either side ends. It knows nothing about capture, the encoder or
  `SendInput`: the caller hands it a frame channel, a "make a keyframe" callback and an input sink, so the tests run
  on `tokio::io::duplex` with fakes. A send gate keeps the promise of the protocol text: a frame goes out only when
  it is a keyframe or directly follows the last frame sent; after a gap, or a frame larger than one second of the
  requested bitrate, nothing goes out until the next keyframe and the callback is called once. A keyframe that is
  itself too large ends the session with `bye`: with an infinite GOP asking again would only repeat it. The stream is
  split in two halves and every write runs next to the reader, so input, `bye` and a closed connection are handled
  while a frame write is stuck. Release is a drop guard, so an aborted session task releases too. Whatever ends the
  session, the input sink is told to release everything.
- `host/src/deck_endpoint.rs`: the listener. `bind` takes only a port and always binds `127.0.0.1`; a peer that is
  not loopback is dropped. Each connection gets its own session task. "One session at a time" is not enforced here
  but by the backend's `start`, which runs only after a valid `hello`: a connection that never says `hello` holds a
  socket and nothing else, so there is no handshake timeout to choose. Tests bind port 0 and use a fake backend.
- `host/src/deck_live.rs` and `impl Backend for MetaHost` (`gs_host.rs`): the real stream behind a session.
  - Video: a `deck::video` thread starts `VideoPipeline::run` on its own thread (as `video_bridge.rs` does) and moves
    packets from `VideoContext.packets` into the session's channel with `try_send`; when the channel is full the
    packet is dropped and the session's send gate asks for a keyframe. Stream parameters a MetaDeck client does not
    send are the ones `VideoConfig::new` in `crates/codec/src/config.rs` uses (one slice, default reference frames,
    CSC mode 0, SDR, 4:2:0, no intra refresh); a test compares them. The requested bitrate goes to the encoder as is.
  - Input: a `deck::input` thread owns an `InputHandler` from the shared `InputStore` (same loop as
    `crates/stream/src/input.rs`: queue, touch port, tick, deadlines). When the session's sink is dropped, or says
    release, the handler's `reset` releases what is held; a test checks this with a recording platform. `release_all`
    waits for the thread to say it is done, so host shutdown does not outrun it.
  - One stream at a time, in both directions: `start` answers `refuse` busy while a GameStream session is not stopped
    or another MetaDeck session holds the slot, and `launch`, `resume` and `start_stream` fail while a MetaDeck
    session holds it. Both start paths take one lock (`MetaHost::starting`) from their check to the end of their
    start, so neither can pass the other's check halfway. The slot (`deck_live::Turn`) is freed only after the
    pipeline thread has ended; a `start` that arrives while the previous session is only tearing down waits for that
    instead of answering busy. GameStream sessions are remembered as weak references, pruned when they are gone.
  - HEVC is offered unless `active_hevc_mode` is 1. A failed pipeline asks for a new encoder probe, done at the next
    `start`. When the startup probe found no encoder and nothing is streaming, a `hello` wakes the display and probes
    once more, as a GameStream launch does.
  - `streaming_will_start` / `streaming_will_stop` (timer resolution, MMCSS, nvprefs, WLAN mode) are not called: they
    are tied to the GameStream session count.
- Setting: `deck_port` in `settings.json` (1024..=65535). There is no default: without the key nothing listens.
- None of the above has run against a real capture, encoder or desktop yet; the tests cover the protocol, the
  session logic, the listener on an ephemeral loopback port, and the input thread on a recording platform.

## PIN entry (Sunshine: tray notification `Incoming Pairing Request` + web UI `/pin`, `Pin.vue`)
A `/pair?phrase=getservercert` request waits (up to `PAIRING_SESSION_TIMEOUT`) for the PIN the client shows. The host has
no web UI and no tray icon, so `host/src/pin_entry.rs` asks two places on every poll (1 s) while a request waits, in this
order:
1. `<state>\pin.txt` written by `meta-deck-host pin <PIN> [--name <NAME>]` (first line PIN, second line the name).
2. The operator at the PC: a request that is still unanswered at a second poll in a row, coming from the PC itself or its
   LAN (`network::classify_address` not `Wan`), opens `meta-deck-winsys::pin_prompt` - one window at a time, once per
   request. It is Sunshine's PIN form as a Win32 dialog: the waiting device (`name - address`), the PIN (digits only,
   `PAIRING_PIN_SIZE`), the device name (starts as the name the client sent; limited to
   `MAX_PAIRING_CLIENT_NAME_SIZE / 3` UTF-16 units so it always fits in UTF-8), `Send`, `Cancel selected pairing
   request` (`GameStream::cancel_pairing`, the client gets status 400) and the warning text. Closing the window leaves
   the request waiting for `pin`; a PIN from `pin` or the end of the request closes the window.
   Labels are Sunshine's `en.json` / `ko.json` strings, picked by `GetUserDefaultUILanguage`; the font is the system
   message font; sizes are dialog units from the Windows layout guidelines (7 margin, 14 high fields and buttons, 8
   high labels, 4 between related controls).
   The dialog is modeless, created without `WS_VISIBLE`, answers `WM_INITDIALOG` with FALSE and is shown with
   `SW_SHOWNOACTIVATE` (topmost): it never takes the foreground. Measured on the RTX 4090 desktop 2026-11-24 while a
   full-screen game ran in the foreground of a gamepad-only session: a dialog whose `WM_INITDIALOG` returned TRUE became
   the foreground window even when hidden (the default focus activates it and the foreground lock had run out without
   keyboard or mouse input); with FALSE the game kept the foreground.

A request from the internet never opens the window; it is answered by `pin` only.

## Who gets in after pairing (Sunshine: web UI `Clients`, `confighttp.cpp` `/api/clients/update`, `/api/clients/unpair`)
A paired client carries Sunshine's `enabled` flag (`sunshine_state.json`); a pairing that completes creates the client
enabled, like Sunshine. The certificate of a disabled client is not in the chain, so its HTTPS requests get the
unauthorized answer: no app list, launch, resume or stream.

`meta-deck-host clients enable|disable|remove <client>` (`host/src/client_control.rs`) moves the flag. `<client>` is
the uuid, the start of the uuid, or a name only one client has. While the host runs, the command writes
`<state>\clients.txt` (one `<action> <uuid>` line, `rename <uuid> <name>` for a new name); the host polls it every
second, applies it (`GameStream::set_client_enabled`, `unpair_client`, `rename_client`) and removes the file; the command
waits up to 5 s for that and prints the client's new state (a request nobody took stays queued for the next host start).
Without a running host the command changes the state file itself. Disabling or removing a client ends its sessions
(`terminate_sessions_by_cert`) and, when that left no session, the app. `clients rename <client> <name>` changes only the
name in the state file (1 to 128 bytes, the pairing name rule of `pin --name`); the uuid, certificate and enabled state
stay. `clients` without an action lists `uuid  state  name`.

## Settings
`<state>\settings.json`, when it is there and parses, is the settings document: `{"schema": 1, "config": {<Sunshine
config keys>}, "apps": <Sunshine apps.json>}` (`host/src/settings.rs`). The host only reads it. Without the file the
built-in defaults apply: Sunshine's `config.cpp` defaults and Sunshine's default `apps.json` (Desktop, Steam Big
Picture); `adapter_name` is preset to `NVIDIA GeForce RTX 4090` only when that adapter exists on the PC
(`HostDocument::for_adapters`), otherwise the adapter that owns the output is used, like Sunshine with an empty
`adapter_name`. `meta-deck-host settings` prints the document in use and the parsed `HostConfig`.
`--bind-address` and `--port` override the document for one run.

`ExternalIP` in `serverinfo` is the setting `external_ip` when set and absent otherwise (Sunshine). Nothing opens router
ports or looks the external address up.

## Diagnostics
- Request log (`crates/gamestream/src/request_log.rs`, written by `http_server::dispatch`, the one place that sees every
  request and its answer on 47989 and 47984): one `info` line per request,
  `GameStream request transport=<http|https> peer=<ip:port> method=<GET> path=<path> query=<names,comma separated|-> [uniqueid=<value>] status=<xml status_code|empty|dropped|no-status-code|200 for images> elapsed_ms=<handler time>`.
  Query values are never logged except `uniqueid` (an id, not a secret); values with control characters or spaces are
  printed Rust-escaped in quotes so a client cannot forge log lines. `status` is the `status_code` attribute of the XML
  answer (the HTTP status line is always 200), `elapsed_ms` is the time from the parsed request to the built answer
  (a `/pair?phrase=getservercert` waits for the PIN).
- Connection log (`sws::serve` returns a `ConnectionEnd`, `http_server::serve_connection` logs it): `warn` for a peer that
  closed or timed out before a full request was read (`reason=peer-closed|head-timeout buffered_bytes=<n>`, also when
  the connection never sent a request), `warn` for aborted exchanges (`reason=malformed-request|invalid-content-length|incomplete-content|write-failed|content-timeout`),
  `debug` for an idle keep-alive connection that ended after served requests and for a dropped non-GET request.
  TLS handshake failures, handshake timeouts and refused client certificates on 47984 are `warn` lines with `peer=`.
  The 5 s head timeout and the 300 s content timeout are Sunshine's (`config.rs`), nothing new.
- `meta-deck-host status` prints whether a `serve` of this state dir runs in this session, the host uniqueid, the
  number of paired and enabled clients, the number of apps, the default audio device, the virtual sink and the answer
  of the host's own `/serverinfo` (state, current game, uniqueid, `ExternalIP`).

## Runtime state (`--state-dir`, default `%LOCALAPPDATA%\meta-deck-host`)
`sunshine_state.json` (uniqueid + paired client certificates, Sunshine's format), `credentials/cacert.pem` +
`credentials/cakey.pem` (server identity, created by the first `serve`), `settings.json` (optional, read only),
`assets/` (app images), `logs/meta-deck-host.log` (rotated at start), `nvprefs_undo.json` (held open by the running
host), `pin.txt` (transient, written by `pin`: the PIN and optionally the client's name on a second line), `clients.txt`
(transient, written by `clients enable|disable|remove|rename`). The state dir holds the server's private key and the
certificates of every paired client: it must never be published.

## Host start order (Sunshine `main.cpp`)
settings -> audio `reset_default_device` (`platf::init`) -> nvprefs `apply_profiles` (restore undo file, modify
application + global profile) -> apps (`AppList`, default images under `<state>/assets`) -> `StreamHost` + `Broadcast`
-> encoder probe (serverinfo capabilities) -> GameStream serve -> PIN entry and client request tasks -> mDNS (not when
the host only listens on loopback). Ctrl-C: serve stops, sessions terminated, running app terminated (undo commands),
nvprefs `restore_on_exit`, mDNS deregistered. Retained input (`InputStore`) outlives sessions: the `ProcessRunner`
terminate hook calls `terminate_gamepads` when the app ends, and shutdown destroys the retained virtual pads.
One `serve` per state dir: a named mutex derived from the state dir path refuses a second one.

## SYSTEM paths (Sunshine `misc.cpp`)
This repository has no service binary; `serve` runs in the session of the user who starts it. The ports of Sunshine's
SYSTEM paths are still in `crates/winsys` and unused in that mode (`docs/todo.md` lists them as candidates to remove):
- `user_session`: `is_running_as_system`, `retrieve_users_token` (WTSQueryUserToken, linked token for elevated
  entries), `impersonate_current_user`, `override_per_user_predefined_keys`; `process::run_command` launches apps/prep
  commands through `CreateProcessAsUserW` with the user's environment block when SYSTEM and keeps `CreateProcessW`
  otherwise; `nvprefs` relaxes the undo file ACL when SYSTEM.
- Capture and input follow the input desktop (`syncThreadDesktop` ports in `crates/capture` and `crates/winio`
  `desktop_retry`), so the secure desktop is captured after a switch when the host has the rights to open it.
