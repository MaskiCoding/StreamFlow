# StreamFlow

StreamFlow is a native cross-platform Twitch launcher built on Rune (`anomalyco/rune`). It validates Twitch usernames and URLs and launches playback through Streamlink and VLC at a chosen quality. It stores up to four favorites and checks their live status through Twitch GQL. When `streamlink-ttvlol` is installed, it enables the `luminous.dev` ad-blocking proxy.

## Layout

- `src/main.rs`: process entrypoint, logger, GPU prewarm, app icon, and `App::run`.
- `src/lib.rs`: library root exporting modules for integration tests.
- `src/app.rs`: `State`, lifecycle hooks (`init`, `setup`, `poll`, `on_ready`, `on_quit`), Rune UI, and snapshot scenes.
- `src/theme.rs`: light Meihua `rune_kit::Kit` palette.
- `src/twitch.rs`: `Channel` parser and batched Twitch GQL status query (`ureq`).
- `src/streamlink.rs`: startup `streamlink --help` capability probe, pure argument builder, and process-group session lifecycle.
- `src/settings.rs`: persisted `settings.json` schema (`StreamFlow-Tauri` data dir), favorite cap, and atomic saves.
- `tests/common/mod.rs`: shared serialized fake-executable helper for process and UI tests.
- `tests/ui.rs`: headless Rune runtime UI and `on_ready` probe tests.
- `tests/process.rs`: fake-Streamlink subprocess error, exit, and process-group stop tests.
- `tests/repo.rs`: repository contract tests (`CLAUDE.md` symlink and `just` recipes named here).
- `scripts/check-comments.sh`: rejects code comments in Rust files.
- `assets/icon.svg`: source SVG for the app icon.
- `assets/icon.png`: 512x512 app icon rendered from `assets/icon.svg` and embedded at build time.

## Commands

- `just setup`: install the pinned Rust toolchain (`1.99.1`) and lint tools (`cargo-machete`, `typos`, `taplo`); prints how to install `actionlint` if absent.
- `just build`: release build (`cargo build --release --locked`).
- `just test`: run all unit and headless integration tests (`cargo test --locked`).
- `just lint`: run `typos`, `cargo fmt --check`, `taplo fmt --check`, `actionlint`, `scripts/check-comments.sh`, `cargo machete`, and `cargo clippy --all-targets --locked -- -D warnings`.
- `just check`: run `just lint` and `just test`.
- `just run`: launch StreamFlow locally (`cargo run --locked`).
- `just icon`: render `assets/icon.png` (512x512) from `assets/icon.svg` with `rsvg-convert`.
- `just snap`: render PNG snapshots of all five UI scenes into `target/snaps/` using a debug build with the dev-only `snap` feature (`rune/devtools`).

## Conventions

- Toolchain is pinned to `1.99.1` (edition 2024) in `rust-toolchain.toml`. Keep `rune` and `rune-kit` pinned to the exact same git URL and rev.
- `unsafe_code = "forbid"` in `Cargo.toml`.
- No code comments anywhere in `src/` or `tests/`. Enforced by `scripts/check-comments.sh`.
- Clippy pedantic warnings and `unwrap_used`, `expect_used`, `panic`, `print_stdout`, `print_stderr`, `dbg_macro`, `todo`, and `allow_attributes` are denied in `Cargo.toml`.
- Keep persisted settings compatible with `dirs::data_dir()/StreamFlow-Tauri/settings.json` (`default_quality` and `quick_streams`).
- Run `streamlink` and HTTP work off the UI thread; stage startup probes and initial GQL refreshes in `App::on_ready` so `App::headless_runtime` tests stay offline and deterministic.
- Guard background `StreamSession` callbacks with the monotonically increasing `session_id` in `State` so stopping a previous stream never clears a newly started one.
- Keep `snap` as a dev-only feature; never enable `rune/devtools` or `rune/tooling` in default or release builds.

## Never do

- Never add code comments or `#[allow(...)]` attributes.
- Never commit secrets, tokens, or generated snapshots.
- Never kill unrelated player processes (`pkill vlc`, `taskkill /IM vlc.exe`); stop only the child's process group.
- Never pass `--twitch-proxy-playlist` without verifying `streamlink --help` supports it.
- Never add CI jobs that push commits, tag releases, or request write permissions.
- Never update `AGENTS.md` without verifying `CLAUDE.md` still points to it and every `just` recipe named above exists in `justfile`.
