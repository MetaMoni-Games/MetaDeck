# PORT_NOTES - meta-deck-gamestream

Port of the GameStream control plane of LizardByte/Sunshine (snapshot in `reference/sunshine`) for a Windows
host. Sunshine is the authority; `reference/moonshine` was used for crates and patterns only.

## Source map
| Sunshine | Rust module | Notes |
|---|---|---|
| `crypto.cpp/.h` `gen_creds`, `x509`, `pkey`, `pem`, `signature`, `sign256`, `verify256`, `hash`, `rand`, `rand_alphabet`, `gen_aes_key` | `crypto` | RSA 2048 key, X.509 v3, serial = 159 random bits, notBefore = now, notAfter = now + 20 * 365 days, subject = issuer = `CN=Sunshine Gamestream Host`, sha256WithRSAEncryption, no extensions, UTF8String CN. |
| `crypto.cpp` `cert_chain_t`, `cipher::ecb_t`, `cipher::gcm_t` | `crypto` (`CertChain`, `EcbCipher`, `GcmCipher`) | ECB without padding (the only mode Sunshine uses for pairing); GCM 128-bit with 12 byte IV and 16 byte tag. CBC is not here (audio stream, `meta-deck-proto`). |
| `httpcommon.cpp` `create_creds`, `init` | `identity` | `credentials/cacert.pem` and `credentials/cakey.pem` under the state dir, created once. |
| `nvhttp.cpp` state (`save_state`, `load_state`, `add_authorized_client`, `unpair_client`, `set_client_enabled`, `verify_client_certificate`, `is_client_enabled`, `get_client_status`) | `clients` | `sunshine_state.json` under the state dir. |
| `nvhttp.cpp` pairing (`getservercert`, `clientchallenge`, `serverchallengeresp`, `clientpairingsecret`, `pin`, `cancel_pairing`, session registry) | `pairing` | Includes the known-answer vectors of `tests/unit/test_http_pairing.cpp`. |
| `nvhttp.cpp` handlers (`serverinfo`, `pair`, `applist`, `appasset`, `launch`, `resume`, `cancel`, `not_found`), `get_codec_mode_flags`, `make_launch_session` | `nvhttp`, `codec`, `session`, `query`, `xml`, `assets` | |
| `nvhttp.cpp` `start`, `SunshineHTTPSServer` | `http_server`, `sws`, `tls` | `sws` = Simple-Web-Server `server_http.hpp`/`utility.hpp` (request parsing, response layout, keep-alive, timeouts) on tokio; rustls 0.23 (ring). |
| `rtsp.cpp` message layer (moonlight-common-c `RtspParser.c`) | `rtsp_message` | Parser and serializer ported statement by statement. |
| `rtsp.cpp` encrypted RTSP | `rtsp_crypto` | |
| `rtsp.cpp` `cmd_describe`, `cmd_announce` | `sdp` | |
| `rtsp.cpp` server, `launch_session_raise/clear`, session set | `rtsp`, `session` (`LaunchSlot`, `SessionRegistry`) | |
| `network.cpp` `map_port`, `from_address`, `encryption_mode_for_address`, `addr_to_url_escaped_string` | `network` | |
| `audio.cpp` `stream_configs`, `map_stream`, `platform/common.h` speaker maps | `stream_config` | Only the data needed for DESCRIBE and the audio configuration handed to the host. |
| `utility.h` `hex_vec`, `from_hex_vec`, `from_view`, `uuid.h` | `hex`, `identity::generate_uuid` | `from_view` is the naive digit parser (garbage in, deterministic garbage out) exactly as in C++; `atoi` saturates like the MSVC runtime. |

Defaults taken from the sources: base port 47989 (HTTP +0, HTTPS -5, RTSP +21, video +9, control +10, audio +11), ping timeout 10 s,
FEC 20 %, LAN encryption `never`, WAN encryption `opportunistic`, packet size limit 0 (off), address family ipv4 (bind `0.0.0.0`),
pairing: 32 pending sessions, 32 character hex pairing id, 128 byte client name, 5 minute session timeout, 4 digit PIN.
RTSP: 2048 byte message buffer, `Session: DEADBEEFCAFE;timeout = 90`, one request per connection.

## Host contract
`GameStreamHost` (object safe, shared as `Arc<dyn GameStreamHost>`) supplies what Sunshine reads from globals:
`ServerInfo` (hostname, external IP, `VideoCapabilities` = `video::active_hevc_mode`, `active_av1_mode`, `last_encoder_probe_*`,
platform capability flags, running app id), the MAC for a local address, the app list, the launch/resume decision (display
configuration, encoder probe, `proc::execute`), cancel (process terminate + display revert) and `start_stream` for the parsed ANNOUNCE
configuration. `GameStream::pin`, `pending_pairings`, `cancel_pairing`, `clients`, `unpair_client`, `set_client_enabled`,
`erase_all_clients`, `clear_launch_session`, `session_count`, `terminate_sessions(_by_cert)` are the calls Sunshine's web UI and
stream layer make into nvhttp/rtsp. Not in Sunshine: `GameStream::session_count_by_cert`, for the host's
`clients disable|remove` (`docs/deviations.md`).

## Differences from Sunshine (deliberate or forced)
1. `/unpair` is not served. This Sunshine snapshot registers only `/serverinfo`, `/pair` (HTTP and HTTPS) and `/applist`, `/appasset`,
   `/launch`, `/resume`, `/cancel` (HTTPS); everything else gets the `not_found` document. Unpairing is `GameStream::unpair_client(uuid)`
   (Sunshine: `confighttp` `/api/clients/unpair`). moonshine serves `/unpair`; that is not ported.
2. `/serverinfo` has no `SupportedDisplayMode` element in this snapshot; none is emitted. Element order: hostname, appversion, GfeVersion,
   uniqueid, HttpsPort, ExternalPort, MaxLumaPixelsHEVC, mac, LocalIP, ServerCodecModeSupport, [ExternalIP], PairStatus, currentgame, state.
3. PIN entry: Sunshine master parks the `getservercert` response until `nvhttp::pin(pairing_id, pin, name)` is called (web UI) or reads the PIN
   from stdin (`--pin`). Here the response is parked the same way, the host is told through `GameStreamHost::pairing_requested`, and the PIN comes
   from `GameStream::pin`. The stdin mode is not ported. A parked request is answered with 408 when its 5 minute session expires (Sunshine only
   notices lazily on the next call).
4. Every Sunshine response is HTTP 200 with the result in the XML `status_code`; the same here. Sunshine's `not_found` additionally appends a stray
   `HTTP/1.1 404 NOT FOUND` text plus a second copy of the document after the first response (a bug in the response stream); reproduced byte for
   byte (`Reply::NotFound`). Responses written through `write_pairing_response` set `close_connection_after_response` before the write, so they carry
   no `Content-Length` (`Reply::PairingXml`); all others carry it. Requests that match no resource (any method but GET) get no response and the
   connection is closed; a handler that throws leaves an empty response and, for HTTP/1.1 without `Connection: close`, the connection open for the
   next request (`Reply::Empty`). Layout, limits and timeouts of `sws.rs` are the Simple-Web-Server defaults Sunshine does not override
   (`timeout_request` 5 s, `timeout_content` 300 s, no size limit).
5. Unauthorized HTTPS clients: the TLS layer accepts any certificate whose handshake signature verifies, then the 401 document
   (`query=""`, because Sunshine answers before it reads the request) is written and the connection closes. A client that sends no certificate fails
   the handshake (`verify_fail_if_no_peer_cert`).
6. Client authorization is "exactly one stored record has the same canonical certificate and it is enabled" (Sunshine: `X509_verify_cert` with
   PARTIAL_CHAIN against the stored certificate itself, then `X509_cmp`, then the duplicate/disabled check). Log texts for verification errors differ
   (`Client certificate identity is not paired` / `... not enabled`). The TLS handshake signature check is implemented for RSA certificates only
   (PKCS#1 v1.5 and PSS with SHA-256/384/512) because rustls' own verifier rejects X.509 v1/v2 client certificates that OpenSSL accepts;
   ECDSA/Ed25519 client certificates are refused.
7. The server unique id is written to the state file when it is first generated; Sunshine writes it only when the first client is added, so a never
   paired Sunshine changes its id on every start.
8. State file: JSON like Sunshine (`root.uniqueid`, `root.named_devices[]` with `name`, `cert`, `uuid`, `enabled`), `enabled` written as the string
   `"true"`/`"false"` (boost writes strings) and read as string or bool, an empty device list is `[]` (boost writes `""`; both are read), other top-level
   keys survive a save, an unreadable file is never overwritten, the old `devices` format is imported. Pretty printing is serde_json's, not boost's.
9. Query strings follow Simple-Web-Server: names case-insensitive and not decoded, values percent decoded (`+` becomes a space), first duplicate wins.
   Missing mandatory arguments end in Sunshine in an exception; the observable result is reproduced: `/pair` and `/launch` answer an empty document
   (XML declaration only), `/appasset` without `appid` closes the connection without a response.
10. `corever >= 1` with a `rikey` that is not 16 bytes cannot build the AES-GCM cipher (undefined behaviour in Sunshine); answered with
    `400 Missing a required launch parameter`.
11. Launch ordering: the mandatory-encryption check runs before `GameStreamHost::launch` (Sunshine configures the display and probes encoders first and
    reverts on rejection); the answers are identical.
12. RTSP: the `\r\n\r\n` search covers the accumulated buffer (Sunshine searches only the newly read bytes and misses a terminator split across reads).
    A stream session is added to the session set after `start_stream` succeeded (Sunshine inserts before starting and removes on failure).
13. Launch session lookup: Sunshine keeps a single pending launch session (`launch_event`), every new RTSP connection is bound to it, a second raise is
    ignored while one is pending, it expires after `ping_timeout` and is cleared by id (`launch_session_clear`). The same here; there is no rikey based lookup.
14. Request logging records method, path and argument names only (Sunshine logs argument values at debug level, including `rikey`).
15. No `SO_REUSEADDR`, and the private key file is not restricted to the owner (tokio default / Windows has no POSIX modes).
16. `x509-cert` 0.2.5 `load_pem_chain` underflows on empty input, so PEM chains are split on the END boundary by our own code (`Certificate::chain_from_pem`).
17. Sunshine's `FRESH_STATE` flag is `StatePersistence::Fresh` (in-memory identity and clients, nothing written).

## State layout under the caller given state dir
```
<state_dir>/sunshine_state.json
<state_dir>/credentials/cacert.pem
<state_dir>/credentials/cakey.pem
```
