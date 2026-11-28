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
connects. They live in OBS's plugin config directory as `obs_restreamer/settings.json` (for
example `%APPDATA%\obs-studio\plugin_config\obs_restreamer\settings.json` on Windows), with the
password in plain text, the same way OBS stores stream keys; on Linux the file is only
readable by you. The password is never logged.

"Use for OBS" uses the host from the server URL, so enter an address OBS can also stream to
(not `localhost` unless Restreamer runs on the same machine).

## Updates

Core's API has no event stream for process state, so the dock polls
`GET /api/v3/process` every 3 seconds, and only while the dock is visible or OBS is
streaming. Each action refreshes at once.

## Build and install

Linux:

```sh
git submodule update --init obs-sys-rs/obs-v33
cargo build --release -p obs-restreamer
```

Copy `target/release/libobs_restreamer.so` to
`~/.config/obs-studio/plugins/obs_restreamer/bin/64bit/`. OBS has not published its new Linux
plugin layout yet, so this uses the legacy one. The Linux install has not been tested yet.

Windows: cross-compile on Linux with [`cross/windows`](../../cross/windows/README.md)
(`PLUGIN=obs-restreamer`) and copy `target/windows-dist/obs_restreamer` into
`%ProgramData%\obs-studio\plugins\`, so the DLL ends up at
`%ProgramData%\obs-studio\plugins\obs_restreamer\obs_restreamer.dll` (OBS 33's flat layout).

## License

GPL-2.0, like obs-rs.
