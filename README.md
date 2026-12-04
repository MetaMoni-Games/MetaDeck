# MetaDeck server (minimal GameStream host)

A game streaming host for Windows that Moonlight clients can pair with and stream from: desktop video (NVENC on NVIDIA,
AMF on AMD), system audio (Opus) and keyboard, mouse, touch, pen and gamepad input back to the PC.

This is the PC side of MetaDeck, a tool for using the desktop and remote PCs from inside a VR headset. It also works
on its own with any Moonlight client. The binary is `meta-deck-host` and the crates are `meta-deck-*`.

MetaDeck on Steam: https://store.steampowered.com/app/2115740/ (the store page is not public yet; until it is, the
link opens the Steam front page).

## Get it
There are no prebuilt binaries yet. Clone and build (requirements under "Build"):

```
git clone https://github.com/MetaMoni-Games/MetaDeck.git
cd MetaDeck
cargo build --release
target\release\meta-deck-host.exe serve
```

Then add the PC in a Moonlight client and type the PIN it shows into the window that opens on the PC (or run
`meta-deck-host pin <PIN>`). Ship `licenses/crates.md` and the other files under `licenses/` with any binary you pass on.

## Lineage and licence
- Copyright (C) 2026 MetaMoniGames. This program is free software: you can redistribute it and/or modify it under the
  terms of the GNU General Public License, version 3 only, as published by the Free Software Foundation. It is
  distributed WITHOUT ANY WARRANTY; see `LICENSE`.
- [Sunshine](https://github.com/LizardByte/Sunshine) by LizardByte (GPL-3.0) is the upstream host. Every protocol
  constant, default and formula here comes from it.
- This code is a Rust port of Sunshine's Windows host, restricted to NVENC and AMF, without Sunshine's web UI and tray.
- This folder is that port reduced to a host that depends on no private service.
- Licence: GPL-3.0-only (`LICENSE`). `THIRD-PARTY.md` lists every upstream project the port was written from with its
  version and licence; the licence texts are under `licenses/`.

## What it keeps
- GameStream protocol: nvhttp over HTTP (47989) and HTTPS with client certificates (47984), RTSP (48010), video (47998),
  control (47999) and audio (48000) streams.
- Pairing as in Sunshine: PIN + certificate exchange. The PIN is typed in a window on the PC (only for requests from the
  PC or its LAN) or handed over with `pin`.
- Paired clients with Sunshine's `enabled` flag; `clients enable|disable|remove|rename`.
- Request log without query values (`rikey`, `salt`, `clientcert` are never logged).
- Capture (DXGI desktop duplication), NVENC (H.264, HEVC, AV1) and AMF encoders, Opus audio, audio sinks.
- Input: SendInput, synthetic pointer (touch, pen), ViGEmBus X360/DS4 gamepads when ViGEmBus is installed.
- Apps and prep commands (`apps.json` format), NVIDIA driver profile tweaks (`nvprefs`), mDNS (`_nvstream._tcp`).
- Text clipboard endpoints for clients that know them (`docs/architecture.md` "Clipboard").

## What this pass removed
- Everything that talked to a private account and settings server: settings sync, the PIN relay, remote key reads
  (`remote-get`, `remote-list`), the device key and the session file, and the rule that made a newly paired Moonlight
  client wait for an account decision. A client that completes pairing is enabled, as in Sunshine.
- Internet reachability automation: UPnP port mapping, the STUN lookup and the published address record. `ExternalIP`
  is only what the setting `external_ip` says.
- The Windows service wrapper and its staged-build hand-over, and the per-PC `runtime-<id>` / `dist-<id>` folders.
  `--state-dir` stays; its default is `%LOCALAPPDATA%\meta-deck-host`.
- The commands `id`, `state-dir`, `remote-get`, `remote-list` and the options `--server`, `--offline`, `pin --relay`.
- `target-cpu=native` (a build runs on other x64 CPUs).

## Build
Requirements:
- Windows, x64 (built and tested on Windows 11).
- Rust with the MSVC toolchain (edition 2024). This pass was built and tested with rustc 1.100.1.
- CMake and the MSVC C/C++ build tools (the Opus encoder is built from source by `audiopus_sys`;
  `.cargo/config.toml` sets `CMAKE_POLICY_VERSION_MINIMUM` for it).
- At run time: an NVIDIA GPU with NVENC or an AMD GPU with AMF (the driver's own DLLs are loaded, nothing is bundled).
  Optional: ViGEmBus for gamepads, Steam Streaming Speakers as the virtual audio sink.

```
cargo build --release
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Three tests touch the live desktop session: `snapshot_returns_a_desktop_frame` (capture) and `hardware_pipeline`
(video) show a small topmost test window, and `injected_text_reaches_the_clipboard_and_comes_back` (winsys) replaces
the text on the Windows clipboard. Skip them on a PC somebody is using:

```
cargo test --workspace -- --skip snapshot_returns_a_desktop_frame --skip hardware_pipeline --skip injected_text_reaches_the_clipboard_and_comes_back
```

CI (`.github/workflows/ci.yml`, GitHub's `windows-latest`) checks formatting and clippy, builds every test, and runs
the tests of `proto`, `codec`, `amf`, `nvenc` and `gamestream`. The other crates need what a hosted runner does not
have (a GPU, an audio device, Steam Streaming Speakers, an interactive desktop); run their tests on a Windows PC.

## Commands
```
meta-deck-host [--state-dir <DIR>] [--bind-address <IP>] [--port <PORT>] <COMMAND>
```

| Command | What it does |
|---|---|
| `serve` | runs the host until Ctrl-C; one `serve` per state dir |
| `settings` | prints the settings document in use and the parsed configuration |
| `pin <PIN> [--name <NAME>]` | hands the PIN a client shows (and optionally a name for it) to the running host |
| `clients` | lists the paired clients: uuid, `enabled`/`disabled`, name |
| `clients enable\|disable\|remove <CLIENT>` | changes one client; `<CLIENT>` is the uuid, the start of the uuid, or a name only one client has |
| `clients rename <CLIENT> <NAME>` | gives a client another name |
| `apps` | lists the apps: id and name |
| `status` | host running or not, uniqueid, client and app counts, audio devices, the host's own `/serverinfo` answer |

`--state-dir` defaults to `%LOCALAPPDATA%\meta-deck-host` (without `LOCALAPPDATA` the option is required).
`--bind-address` and `--port` (base port, default 47989) override the settings
for one run.

## MetaDeck screen endpoint (optional, experimental)
Besides GameStream the host can serve one desktop stream to a MetaDeck headset client over a plain TCP connection on
the PC's loopback address. The client reaches it through its own SSH login to the PC (an SSH `direct-tcpip` channel),
so nothing new is opened on the network.

- Turn it on with `"deck_port": <1024..=65535>` in `settings.json`. There is no default: without the key nothing
  listens.
- One session at a time, and not while a GameStream session streams (and the other way round).
- The wire format is `docs/deck-protocol.md`; how it shares capture, encoder and input with GameStream is in
  `docs/architecture.md`.
- It has not run against a real capture, encoder or desktop yet: the tests cover the protocol, the session logic and
  the listener.

## State directory
Created by the first `serve`: `sunshine_state.json` (host uniqueid and the paired clients' certificates),
`credentials/cacert.pem` and `credentials/cakey.pem` (the host's certificate and private key), `assets/`, `logs/`.
Optional: `settings.json` (`docs/architecture.md` "Settings"); without it the built-in defaults apply.

Never publish or share a state directory: it holds the host's private key and the certificate of every paired client.

## Docs
- `docs/architecture.md`: port map (Sunshine file -> crate), crate contracts, PIN entry, client control, settings, logs.
- `docs/deck-protocol.md`: the MetaDeck screen protocol (version 1).
- `docs/deviations.md`: every place where the port deliberately differs from Sunshine, and why.
- `docs/todo.md`: open items.
- `crates/*/PORT_NOTES.md`, `crates/*/TODO.md`: per-crate port notes, measurements and open items.
- `THIRD-PARTY.md`, `licenses/`: upstream projects and licence texts.
