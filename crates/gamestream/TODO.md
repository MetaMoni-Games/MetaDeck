# TODO - meta-deck-gamestream

Open items only. Every line is a value or behaviour the references did not settle; nothing was guessed in code.

- TODO[port] Duplicate query names: Simple-Web-Server returns the query as an `unordered_multimap` and `get_arg` takes `find(name)`, so which of two equal names wins
  depends on the C++ standard library Sunshine is built with (not in `reference/`). `QueryArgs::find` returns the first occurrence. Confirm with a real Sunshine
  build if a client ever sends a repeated name.
- TODO[port] No limit on the request head or body size (Simple-Web-Server `max_request_streambuf_size` defaults to the architecture maximum and Sunshine does not set it);
  only the 5 s head timeout and the 300 s content timeout bound a connection. Open decision whether a safety cap (a value that exists in no reference) is wanted.
- TODO[port] `UUID` text: `uuid.h` documents lowercase but `util::hex` emits uppercase digits; the port follows the code (uppercase, dashed 8-4-4-4-12).
  Confirm with a real `sunshine_state.json` / `/serverinfo` capture.
- TODO[port] ECDSA / Ed25519 client certificates are refused at the TLS layer (RSA only). Add if a Moonlight client that uses them shows up.
- TODO[port] `pin_stdin` mode (`sunshine --pin`) is not ported; the host CLI uses `GameStream::pin`.
- TODO[port] `/unpair` for Moonlight clients: Sunshine master does not serve it (see PORT_NOTES.md item 1). Open decision whether a
  Moonlight compatible `/unpair` is needed; if yes, add it as a documented deviation in `nvhttp::Shared::route`.
- TODO[port] Dual stack: only `bind_address` is configurable (default `0.0.0.0`, Sunshine default address family ipv4). `address_family = both` and
  `bind_address` strings are not ported.
- TODO[port] Host side values this crate only passes through: `platf::get_capabilities()` bits for `a=x-ss-general.featureFlags`, `platf::get_mac_address`,
  `video::active_*_mode` and probe flags, display configuration/revert, `proc::execute` result codes, `config::nvhttp.external_ip`.
- TODO[port] mDNS (`_nvstream._tcp`) is outside this crate (`host/`); UPnP and the web UI client list are not ported.
