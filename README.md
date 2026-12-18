<p align="center">
  <img src="assets/icon.png" width="112" height="112" alt="StreamFlow icon">
</p>

<h1 align="center">StreamFlow</h1>

<p align="center">Watch Twitch streams in VLC through Streamlink, without opening a browser.</p>

<p align="center">
  <a href="https://github.com/MaskiCoding/StreamFlow/actions/workflows/ci.yml"><img src="https://github.com/MaskiCoding/StreamFlow/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Rust-1.99.1-orange?logo=rust" alt="Rust 1.99.1">
  <img src="https://img.shields.io/badge/UI-Rune-7a5fd0" alt="Rune">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue" alt="MIT licence"></a>
</p>

StreamFlow is a compact native desktop launcher for macOS, Windows, and Linux. Enter any Twitch username or channel URL, choose a quality, and hand playback straight to Streamlink and VLC.

<table>
  <tr>
    <td width="50%"><b>Instant playback</b><br>Accepts usernames or Twitch URLs, validates live, and launches Streamlink into VLC at your chosen quality.</td>
    <td width="50%"><b>Four quick favorites</b><br>Pin up to four channels in a 2x2 grid. Left-click switches streams cleanly; right-click removes a slot.</td>
  </tr>
  <tr>
    <td><b>Batched live status</b><br>Checks all saved favorites in one Twitch GQL request with no account or API token required.</td>
    <td><b>Automatic ad-block support</b><br>Probes <code>streamlink --help</code> at startup and enables the <code>eu.luminous.dev</code> proxy with fallback whenever <code>streamlink-ttvlol</code> is installed.</td>
  </tr>
</table>

## Requirements

- [Streamlink](https://streamlink.github.io/) in your `PATH`
- [VLC](https://www.videolan.org/vlc/) (or another player configured in Streamlink)
- Optional: [streamlink-ttvlol](https://github.com/2bc4/streamlink-ttvlol) plugin for ad blocking through `https://eu.luminous.dev`

## Quick start

```sh
git clone https://github.com/MaskiCoding/StreamFlow.git && cd StreamFlow
just setup
just run
```

To build a release binary:

```sh
just build
```

The binary is written to `target/release/streamflow` (`target/release/streamflow.exe` on Windows).

## Use

1. Type a Twitch username (for example `shroud`) or channel URL and pick a quality (`best`, `1080p`, `720p`, `480p`, `360p`, `160p`, or `worst`).
2. Press Enter or click **Watch Stream**. StreamFlow shows whether ad blocking is active and turns the button into **Stop Stream**.
3. Click an empty **+** slot to save a favorite. Click a saved slot to switch to it, or right-click a slot to remove it.
4. Click **Check Streams** to refresh Online, Offline, and Unknown status for all saved slots. A slot marked Offline requires **Check Streams** before it can start.
5. Close VLC or click **Stop Stream** to end only the stream StreamFlow started and return the window to Idle.

Settings and favorites are stored in your OS app data directory under `StreamFlow-Tauri/settings.json`.

## Develop

The build requires Rust `1.99.1` (pinned in `rust-toolchain.toml`) and [`just`](https://github.com/casey/just).

```sh
just setup   # install toolchain and lint tools
just check   # run all lints and tests
just snap    # render PNG snapshots of all UI scenes to target/snaps/
```

See [AGENTS.md](AGENTS.md) for module layout, conventions, and headless test details.

## Licence

[MIT](LICENSE)
