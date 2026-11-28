# Restreamer for OBS

An OBS Studio dock that controls a [datarhei Restreamer](https://github.com/datarhei/restreamer)
v2 server (datarhei Core v3 API) without leaving OBS.

- **Channels and egresses**: every Restreamer channel with its ingest state, bitrate, fps
  and dropped frames, and below it each egress ("publication") with its state. A failed
  process shows FFmpeg's last log line.
- **Start / Stop / Restart** the selected channel (its ingest and snapshot processes, as the
  Restreamer UI does) or egress.
- **Use for OBS**: points OBS's stream settings (*Settings → Stream*, "Custom" service) at the
  selected channel: server `rtmp://<host>:<port><app>`, stream key
  `<channel id>.stream?token=<token>`, read from the server's RTMP config. Asks first, refuses
  while OBS is streaming, and saves to the current profile.
- **With OBS on/off**: marks the selected egress to be started when OBS starts streaming and
  stopped when it stops. Off for every egress by default.
- **Failure alert**: when an egress fails while OBS is live, the OBS log gets a warning and the
  dock shows the egress as `⚠ FAILED` with a red status line until it recovers.
- **"Restreamer Output" source**: *Sources → + → Restreamer Output* plays a channel inside
  OBS, video and audio. Pick the **Output** (channel) and HLS (what the Restreamer player uses,
  a few seconds behind) or RTMP (lower latency). It wraps a private Media Source and decodes
  only while shown. The playback URL is filled in once the dock has connected and is kept in
  the scene collection, so the source also works before the dock connects; with no output
  selected, the URL field is a free-form override. An RTMP URL contains the server token.
- **Preview**: opens a windowed projector of the selected channel (through a hidden
  "Restreamer Output" source that is not listed or saved). Dockable preview panels are
  planned.

The API client is the separate [`restreamer`](https://github.com/Bluscream/restreamer-rs)
crate (no OBS or UI code, tested against a mock server). The plugin runs it on its own
thread, so a slow or unreachable server never blocks OBS's UI.

## Settings

Open the dock from **Docks → Restreamer**, press **⚙** (or **Tools → Restreamer settings**)
and enter:

| Field | Example |
| :--- | :--- |
| Server URL | `http://restreamer.example:8080` (the address of the Restreamer web UI) |
| Username / Password | the Restreamer login |

**Test connection** logs in without saving; **Save and connect** stores the settings and
connects. The password goes to the operating system's credential store (Windows Credential
Manager, or the Secret Service such as GNOME Keyring or KWallet on Linux) under the service
`obs-restreamer`, as `username@server URL`. Everything else lives in OBS's plugin config
directory as `obs_restreamer/settings.json` (for example
`%APPDATA%\obs-studio\plugin_config\obs_restreamer\settings.json` on Windows). Older versions
kept the password in that file; it is moved to the credential store on the next start. The
password is never logged.

"Use for OBS" uses the host from the server URL, so enter an address OBS can also stream to
(not `localhost` unless Restreamer runs on the same machine).

## Updates

Core's API has no event stream for process state, so the dock polls
`GET /api/v3/process` every 3 seconds, and only while the dock is visible or OBS is
streaming. Each action refreshes at once.

## Build and install

The plugin is built on the [obs-rs](https://github.com/Bluscream/obs-rs) SDK, included as the
git submodule `obs-rs/` (pinned to a tested commit). Fetch it and the OBS headers for your OBS
version only (obs-rs carries several OBS releases as submodules):

```sh
git clone https://github.com/Bluscream/obs-restreamer
cd obs-restreamer
git submodule update --init obs-rs
git -C obs-rs submodule update --init --depth 1 obs-sys-rs/obs-v33
```

Linux needs OBS's development files, Qt 6 and libclang (see the obs-rs README):

```sh
cargo build --release
```

Copy `target/release/libobs_restreamer.so` to
`~/.config/obs-studio/plugins/obs_restreamer/bin/64bit/`. OBS has not published its new Linux
plugin layout yet, so this uses the legacy one. The Linux install has not been tested yet.

Windows: cross-compile on Linux with obs-rs's
[`cross/windows`](https://github.com/Bluscream/obs-rs/tree/master/cross/windows) build, run
from this repository's root inside its Docker image:

```sh
PLUGIN=obs-restreamer OBS_DLL_DIR=/path/to/obs/bin/64bit bash obs-rs/cross/windows/build.sh
```

Copy `target/windows-dist/obs_restreamer` into `%ProgramData%\obs-studio\plugins\`, so the DLL
ends up at `%ProgramData%\obs-studio\plugins\obs_restreamer\obs_restreamer.dll` (OBS 33's flat
layout). Tested with OBS 33.0.0 on Windows.

## Development

`cargo fmt --check`, `cargo clippy --all-targets --all-features`, `cargo test`,
`cargo doc --no-deps` and `cargo build --release` must all pass without warnings. The
`.github/workflows/build.yml` workflow runs them on demand (manual trigger only).

## License

GPL-2.0, like obs-rs.
