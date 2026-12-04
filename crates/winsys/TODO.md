# winsys TODO

Port of Sunshine `process.cpp`, `platform/windows/misc.cpp` (non-capture/encode/audio/input parts) and
`platform/windows/nvprefs/*`, for a host that runs in a normal user session. Sunshine's SYSTEM (service) paths are ported as well, but this repository
has no service binary (`docs/todo.md`).

## Open (unverifiable until the missing sources are available)

- `split_winmain` (used by `command::split_winmain`, `resolve_command_string`, `find_working_directory`) is
  `boost::program_options::split_winmain`. Boost is not in `reference/`, so the algorithm is the documented Windows
  command line rule (even backslashes before a quote halve, odd backslashes escape the quote, quotes toggle grouping,
  whitespace outside quotes separates, an empty quoted token is kept). Diff against the Boost sources once available.
- `command::search_path` replaces `boost::process::v1::search_path` (PATH entries x PATHEXT, plus the name as given when
  it already has an extension). Boost's `SHGetFileInfo` executable-type check is not reproduced. Only affects the
  working directory guess for commands that are not absolute paths.
- Job object created by `process::Job::new` is `CreateJobObjectW(null, null)` with no limit flags. Boost's
  `group_handle` may set extra limit flags (e.g. `JOB_OBJECT_LIMIT_BREAKAWAY_OK`); unknown, not guessed.
- `CREATE_BREAKAWAY_FROM_JOB` (Sunshine always sets it) is denied with `ERROR_ACCESS_DENIED` when the host itself runs
  in a job that does not allow breakaway (Task Scheduler or a terminal may do this; `cargo test` here does). `run_command`
  retries once without the flag. Sunshine has no such fallback because it normally runs as a service.
- `WSA_CMSG_*` helpers in `net.rs` are reimplemented from the Windows SDK `ws2def.h` rules (x64 layout: header 16 bytes,
  8-byte alignment); the SDK header is not in `reference/`. Tests pin the values for IN_PKTINFO / IN6_PKTINFO.
- `NtQueryTimerResolution` / `NtSetTimerResolution` are resolved from `ntdll.dll` with the documented native signatures
  (`PULONG x3` / `ULONG, BOOLEAN, PULONG`); Sunshine takes them from `winternl.h`/MinGW, which is not in `reference/`.
- Boost `native_environment` mutates the real process environment while parsing `apps.json` env values; here
  `AppList` keeps its own `Environment` copy and only the launcher temporarily prepends the working dir to the process
  `PATH` (as `run_command` does) so the process environment is not permanently changed.
- Property-tree scalar conversions (`get_optional<bool>/<int>/<string>`) are mirrored for JSON bool/number/string/null;
  the original keeps number text as written (e.g. `1.0`), `serde_json` re-prints floats.
- `serde_json` is built with `preserve_order` (Cargo feature unification applies workspace wide) because `apps.json` env
  entries are evaluated in file order and may reference earlier ones. The host depends on this crate, so the feature is on.
- `display_device::revert_configuration()` and the tray "stopped" notification at the end of `proc_t::terminate` are
  not ported (display topology handling and the tray are not part of this port; `docs/todo.md` `display_device`).

## Service-only paths (ported in `user_session`, `process::run_command`, `command::resolve_command_string`, `nvprefs::undo_file`)

- `is_running_as_system`, `retrieve_users_token` (WTSQueryUserToken, elevation type, linked token), `IsUserAdmin`,
  `impersonate_current_user`, `override_per_user_predefined_keys`, `run_command` SYSTEM branch (`CreateProcessAsUserW` with
  the user's environment block merged and the command resolved while impersonating), `elevated` flags of apps and prep
  commands (`Elevation`), nvprefs `relax_permissions` on a newly created undo file (only when SYSTEM; the undo file lives
  in the state directory), `rotate_log_file` (`log_rotation`).
- Not testable without SYSTEM here: the SYSTEM branch of `run_command` (the pure parts `plan_token`, `Elevation::from` are
  unit tested; `relax_permissions` is tested on an own file).
- `IsUserAdmin` passes the primary user token to `CheckTokenMembership` as Sunshine does; that call needs an impersonation
  token, so it logs the failure and answers false (Sunshine behaviour, affects only the not-administrator warning).
- Still not ported: `prepare_command` (Flatpak prefix), `restart`, `restart_on_exit`, `open_url` (tray only),
  `get_permission_statuses`, `request_permission`, `appdata`, `get_xdg_restore_token_path`.

## Notes: misc.cpp helpers skipped (not stream/system related or covered by std)

- `qpc_counter`, `qpc_time_difference` (capture backends; ported in `crates/capture/src/qpc.rs`, see `crates/capture/TODO.md`).
- `from_sockaddr`, `from_sockaddr_ex`, `to_sockaddr` (std `IpAddr`/`SocketAddr`, a private copy exists in `qos.rs`).
- `print_status` (capture/input; `syncThreadDesktop` lives in `crates/capture` `process_state` and `crates/winio` `desktop_retry`), `getFileVersionInfo` (system tray/driver checks),
  `resolve_render_device` (returns an empty string on Windows).
- `set_thread_name`, `get_host_name`, `get_mac_address`, `send`, `send_batch` ARE ported (`priority`, `net`).

## Verification notes (development PC, 2026-11-04)

- Live tests never modify the NVIDIA driver profile: the nvapi test only loads `nvapi64.dll`, opens a DRS session and
  reads `OGL_CPL_PREFER_DXPRESENT` / `PREFERRED_PSTATE` from the base profile and looks up `SunshineStream`.
  The modify/restore logic is tested against an in-memory `Drs` mock and real undo files in temp directories.
- `streaming::streaming_will_start` is not called by tests (it would switch DWM MMCSS and the process priority class
  and, when no mouse is present, Mouse Keys); its building blocks (timer resolution, priority class, wlanapi loading,
  Mouse Keys state read) are tested individually.
- Tests never start Steam or open URLs; the URL test only resolves `steam://open/bigpicture` through
  `AssocQueryStringW` and checks the resulting command text.

## Cleared

- `ProcessRunner::set_terminate_hook` registered with `InputStore::terminate_gamepads`: `host/src/cli.rs:229`.
- `apps::install_default_assets(dir)` called by the host with its assets directory: `host/src/apps.rs:34`.
- `streaming::streaming_will_start/stop` wired into the stream runtime: `host/src/stream_host.rs`; `priority`, `qos`, `timer` wired in the same file.
- `rotate_log_file` called at host start: `host/src/cli.rs:354`.
