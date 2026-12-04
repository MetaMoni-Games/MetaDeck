# Open items

Only what is still open. Per-crate port items are in `crates/*/TODO.md`.

## Not verified in the minimisation pass
- No `serve` was started and no client was connected in this pass (the build PC ran another host on the GameStream
  ports). Check by hand on a free PC: pairing through the PIN window, pairing with `pin`, a stream on NVENC and on AMF,
  `clients disable` ending a running session, `clients remove`, `status`, Ctrl-C shutdown.
- `status` reads `/serverinfo` with a plain TCP GET now (`host/src/status.rs`); only a unit test against a test host
  covers it.
- Three tests were not run because they touch the live desktop session: `snapshot_returns_a_desktop_frame`
  (`crates/capture/src/hardware_tests.rs`, visible test window), `hardware_pipeline` (`crates/video/tests/hardware.rs`,
  visible test window), `injected_text_reaches_the_clipboard_and_comes_back` (`crates/winsys/src/clipboard.rs`,
  replaces the clipboard text).

## Open before recommending the host widely
- Crate licences: `licenses/crates.md` is written by `python -I scripts/crate_licenses.py` (cargo-about, accepted
  licences in `about.toml`, plus the Opus licence carried by `audiopus_sys`). Run it again whenever `Cargo.lock` changes
  and ship the file with every binary.
- Generator scripts: `scripts/gen_nvenc_bindings.sh` (output `crates/nvenc/src/bindings.rs`) and
  `scripts/gen_amf_constants.py` (output `crates/amf/src/constants.rs`) read the upstream headers from `reference/`,
  which is not part of this repository (`.gitignore`); `THIRD-PARTY.md` "Where each `reference/` folder comes from"
  says what to check out. Tried from a fresh clone on 2026-12-04 (see `THIRD-PARTY.md` "Generated from upstream
  headers"): both outputs came out byte for byte the same as the committed files.
- CI (`.github/workflows/ci.yml`, 2026-12-04) runs fmt, clippy, `cargo test --workspace --no-run` and the tests of
  `proto`, `codec`, `amf`, `nvenc` (skip themselves without an NVIDIA GPU) and `gamestream`. Not run there, because a
  hosted runner has no GPU, no audio endpoint, no Steam Streaming Speakers and no interactive desktop. Read from the
  code, these would fail on such a runner: `hardware_pipeline` (video, no hardware encoder),
  `loopback_capture_of_the_default_render_device_encodes_to_opus`, `dropping_the_runner_stops_both_threads`,
  `sink_info_reports_the_default_device_and_the_steam_virtual_sinks`,
  `default_render_device_opens_for_every_supported_channel_count` (winio, no audio endpoint),
  `steam_streaming_speakers_are_found_on_this_pc` (winio), `cursor_position_is_readable_without_moving_it` (winio),
  `snapshot_returns_a_desktop_frame` (capture), `injected_text_reaches_the_clipboard_and_comes_back` (winsys).
  Undecided without a run: the capture converter tests on the Basic Render Driver, the timing tests of `capture` and
  `winsys` on a loaded VM, the hidden PIN dialog tests and USO segmentation in `winsys`, the `stream` loopback tests.
  Widen the CI one crate at a time after a run shows what passes there.
- `crates/gamestream/TODO.md`: no cap on request head/body size (no value exists in the references; HTTPS is behind
  the client certificate and the body is never used). Decide before the host is recommended for internet exposure.

## Product name (`meta-deck`, `MetaDeck`) - places a user or a client can see
MetaDeck is the final name (2026-12-04). The list stays so a later rename knows every place.
- Binary and command name: `meta-deck-host` (`host/Cargo.toml` package name, `host/src/cli.rs` clap `name`).
- Crate names `meta-deck-platform`, `-proto`, `-gamestream`, `-capture`, `-codec`, `-amf`, `-nvenc`, `-winio`,
  `-winsys`, `-stream`, `-video` (`Cargo.toml`, every `crates/*/Cargo.toml`, every `use meta_deck_*`).
- Log file `logs/meta-deck-host.log` and the start line `meta-deck-host starting` (`host/src/cli.rs`).
- Named mutex `Local\meta-deck-host-serve-<hash>` and the message `another meta-deck-host serve is already
  running` (`host/src/machine.rs`).
- Log texts that name the command: `meta-deck-host pin` (`host/src/pin_entry.rs`, two lines).
- Protocol endpoints `GET /metaremote-clipboard` and `GET /metaremote-clipboard-set` (`crates/gamestream/src/nvhttp.rs`,
  `crates/gamestream/src/request_log.rs`, tests in `crates/gamestream/tests/nvhttp.rs`). Clients that use them have to
  change with the host.
- NVIDIA application profile: the fallback executable name `meta-deck-host.exe`
  (`crates/winsys/src/nvprefs/interface.rs`; test constant in `crates/winsys/src/nvprefs/driver_settings.rs`).
- Window class `MetaDeckClipboardWindow` (`crates/winsys/src/clipboard.rs`); test window classes
  `MetaDeckCaptureTestWindow` (`crates/capture/src/test_window.rs`) and `MetaDeckVideoTestWindow`
  (`crates/video/tests/support/test_window.rs`).
- Test environment variables `META_DECK_TEST_SCENARIO`, `META_DECK_TEST_AMD_QUALITY`, `META_DECK_TEST_AMD_VBAQ`,
  `META_DECK_TEST_AMD_ENFORCE_HRD`, `META_DECK_TEST_AMD_RC`, `META_DECK_TEST_AMD_MAX_AU_SIZE`,
  `META_DECK_TEST_NVENC_SPLIT_ENCODE` (`crates/video/tests/hardware.rs`).
- Test marker text `meta-deck clipboard test` (`crates/winsys/src/clipboard.rs`) and the test mutex
  `Local\meta-deck-host-test-<pid>` (`host/src/machine.rs`).
- Type name `MetaHost` (`host/src/gs_host.rs`, `host/src/cli.rs`).
- Docs: `README.md`, `docs/architecture.md`, `docs/deviations.md`, the titles and commands in `crates/*/PORT_NOTES.md`
  and `crates/*/TODO.md`.

Sunshine's own names stay because clients or drivers depend on them: `sunshine_state.json`, the setting key
`sunshine_name`, the fallback host name `Sunshine`, the `SUNSHINE_SERVER_*` states of `serverinfo`, the NVIDIA profile
name `SunshineStream`.

## Candidates for further minimisation
- SYSTEM (service) paths that nothing reaches without a service binary: `crates/winsys/src/user_session.rs`, the
  `CreateProcessAsUserW` branch of `run_command` in `crates/winsys/src/process.rs`, the `override_per_user_predefined_keys` path in
  `crates/winsys/src/command.rs`, `relax_permissions` in
  `crates/winsys/src/nvprefs/undo_file.rs`. They are ports of Sunshine's `misc.cpp`; keep them if a service returns.
- `host/src/settings.rs` `PC_ADAPTER_NAME` / `HostDocument::for_adapters` and `host/src/adapters.rs`: the built-in
  default names one GPU model as `adapter_name` when the PC has it. Sunshine's default is an empty `adapter_name`.
- `host/src/settings.rs` document format `{schema, config, apps}`: it is the format of the removed settings sync.
  Decide whether the host reads Sunshine's `sunshine.conf` and `apps.json` instead. `HostDocument::save` is test-only.
- Clipboard extension (not Sunshine, no Moonlight client uses it): `crates/winsys/src/clipboard.rs`,
  `crates/gamestream/src/clipboard.rs`, the two routes in `crates/gamestream/src/nvhttp.rs`, `ClipboardFeed` /
  `ClipboardInjector` in `host/src/gs_host.rs` and `host/src/cli.rs`.
- `nvprefs` (`crates/winsys/src/nvprefs/`, `crates/winsys/vendor/nvapi/`): NVIDIA driver profile tweaks of Sunshine;
  kept in this pass because removing it changes what an NVIDIA host does while streaming.
- `host/src/pin_entry.rs`: the PIN window opens only after a request was unanswered at two polls in a row. The second
  poll existed to let a relayed PIN win; with `pin.txt` as the only other source one poll may be enough.
- `GameStream::session_count_by_cert` (`crates/gamestream/src/server.rs`): only `host/src/client_control.rs` uses it.
- `crates/amf` and `crates/amf/vendor/`: only needed for AMD GPUs.
- `crates/winsys/examples/pin_prompt.rs`: a manual example that shows the PIN window.
- `host/src/adapters.rs`, `host/src/machine.rs`, `host/src/mdns.rs`, `host/src/net.rs` call Win32 through `unsafe`
  blocks (unchanged from the port). The code rule keeps `unsafe` in the FFI crates: move those calls to
  `crates/winsys`.

## Port items the crate notes point to
- Display device handling (`display_device.cpp`: topology changes, `revert_configuration`) is not ported:
  `crates/stream/TODO.md`, `crates/winsys/TODO.md`, `crates/capture/TODO.md`.
- Internet stream quality on AMF after a capped IDR: `crates/video/TODO.md`.
- Interop with the official Moonlight PC client is a manual run, not an automated test: `crates/proto/TODO.md`.
- `ExternalIP` is absent unless `external_ip` is set; a client outside the LAN needs the address typed in.
