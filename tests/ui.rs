use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Mods, Runtime};
use streamflow::app::{NoticeKind, Playback, State, WINDOW_SIZE, build_app_with};
use streamflow::settings::{
    AddFavoriteError, MAX_FAVORITE_NAME_LEN, SavedStream, Settings, StreamStatus,
};
use streamflow::streamlink::{StreamEvent, StreamlinkCaps};
use streamflow::twitch::Channel;

fn temp_dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("streamflow-ui-{tag}-{}", std::process::id()))
}

fn temp_settings_path(tag: &str) -> PathBuf {
    temp_dir(tag).join("settings.json")
}

#[cfg(unix)]
fn write_fake_streamlink(
    dir: &Path,
    name: &str,
    unix_body: &str,
    _win_body: &str,
) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt as _;

    fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{unix_body}\n")).map_err(|err| err.to_string())?;
    let mut perms = fs::metadata(&path)
        .map_err(|err| err.to_string())?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).map_err(|err| err.to_string())?;
    Ok(path)
}

#[cfg(windows)]
fn write_fake_streamlink(
    dir: &Path,
    name: &str,
    _unix_body: &str,
    win_body: &str,
) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let path = dir.join(format!("{name}.cmd"));
    fs::write(&path, format!("@echo off\r\n{win_body}\r\n")).map_err(|err| err.to_string())?;
    Ok(path)
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    rt.key(KeyEvent {
        key: Key::Text(text.to_owned()),
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
}

#[test]
fn renders_controls_and_drives_input_add_duplicate_and_remove() -> Result<(), String> {
    let settings_path = temp_settings_path("flow");
    let app = build_app_with(
        Settings::default(),
        Some(settings_path),
        "streamlink".to_owned(),
        None,
    );
    let mut rt = app.headless_runtime(WINDOW_SIZE, Env::new(false, 1.0));
    rt.frame(0.0);

    for key in [
        "app-title",
        "channel-input",
        "watch-btn",
        "check-streams-btn",
        "slot-0",
        "slot-1",
        "slot-2",
        "slot-3",
        "status-text",
    ] {
        assert!(rt.find(key).is_some(), "missing element key '{key}'");
    }

    let a11y = rt.accessibility_json().to_string();
    assert!(a11y.contains("Watch Stream"));
    assert!(a11y.contains("Stream quality"));
    assert!(a11y.contains("Check Streams"));

    let status_el = rt
        .elements()
        .into_iter()
        .find(|el| el.path.ends_with("/status-text"))
        .ok_or("status-text element")?;
    let bottom_gap = WINDOW_SIZE.1 - (status_el.rect[1] + status_el.rect[3]);
    assert!(
        bottom_gap < 40.0,
        "status bar left {bottom_gap} px empty at bottom"
    );

    rt.click("channel-input");
    type_text(&mut rt, "shroud");
    assert_eq!(rt.state.channel_input.text, "shroud");
    assert!(rt.find("channel-valid-pill").is_some());

    rt.click("slot-0");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.add_dialog_open);

    rt.click("add-name-input");
    type_text(&mut rt, "Shroud");
    rt.click("add-channel-input");
    type_text(&mut rt, "https://twitch.tv/Shroud");
    rt.click("add-confirm-btn");
    rt.frame(1.0 / 60.0);

    assert!(!rt.state.add_dialog_open);
    assert_eq!(rt.state.settings.quick_streams.len(), 1);
    assert_eq!(
        rt.state.settings.quick_streams[0].url,
        "https://www.twitch.tv/shroud"
    );

    rt.frame(rt.double_click_interval + 0.1);
    rt.click("slot-1");
    rt.frame(1.0 / 60.0);
    rt.click("add-name-input");
    type_text(&mut rt, "Shroud Duplicate");
    rt.click("add-channel-input");
    type_text(&mut rt, "shroud");
    rt.click("add-confirm-btn");
    rt.frame(1.0 / 60.0);

    assert!(rt.state.add_dialog_open);
    assert_eq!(rt.state.add_error, Some(AddFavoriteError::Duplicate));
    assert_eq!(rt.state.settings.quick_streams.len(), 1);

    rt.click("add-cancel-btn");
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.add_dialog_open);

    let (slot_x, slot_y) = rt.find("slot-0").ok_or("slot-0 bounds")?;
    rt.secondary_down(slot_x, slot_y);
    rt.secondary_up(slot_x, slot_y);
    rt.frame(1.0 / 60.0);

    assert!(rt.find("remove-slot-0").is_some());
    rt.click("remove-slot-0");
    rt.frame(1.0 / 60.0);

    assert_eq!(rt.state.settings.quick_streams.len(), 0);
    Ok(())
}

#[test]
fn add_dialog_places_name_errors_under_name_field_and_keeps_notice_in_bounds() -> Result<(), String>
{
    let settings_path = temp_settings_path("add-errors");
    let app = build_app_with(
        Settings::default(),
        Some(settings_path),
        "streamlink".to_owned(),
        None,
    );
    let mut rt = app.headless_runtime(WINDOW_SIZE, Env::new(false, 1.0));
    rt.frame(0.0);

    rt.click("slot-0");
    rt.frame(1.0 / 60.0);
    rt.click("add-confirm-btn");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.add_error, Some(AddFavoriteError::EmptyName));

    let els = rt.elements();
    let name_input = els
        .iter()
        .find(|el| el.path.ends_with("/add-name-input"))
        .ok_or("add-name-input")?;
    let channel_input = els
        .iter()
        .find(|el| el.path.ends_with("/add-channel-input"))
        .ok_or("add-channel-input")?;
    let err_el = els
        .iter()
        .find(|el| {
            el.text
                .as_deref()
                .is_some_and(|t| t.contains("Enter a display name"))
        })
        .ok_or("empty name error text")?;
    assert!(
        err_el.rect[1] >= name_input.rect[1] && err_el.rect[1] < channel_input.rect[1],
        "empty-name error should sit between name input and channel input"
    );

    rt.click("add-name-input");
    type_text(&mut rt, &"x".repeat(MAX_FAVORITE_NAME_LEN + 1));
    rt.click("add-channel-input");
    type_text(&mut rt, "shroud");
    rt.click("add-confirm-btn");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.add_error, Some(AddFavoriteError::NameTooLong));

    rt.click("add-cancel-btn");
    rt.frame(rt.double_click_interval + 0.1);
    rt.click("slot-0");
    rt.frame(1.0 / 60.0);

    let max_name = "W".repeat(MAX_FAVORITE_NAME_LEN);
    rt.click("add-name-input");
    type_text(&mut rt, &max_name);
    rt.click("add-channel-input");
    type_text(&mut rt, "shroud");
    rt.click("add-confirm-btn");
    rt.frame(1.0 / 60.0);

    let notice_el = rt
        .elements()
        .into_iter()
        .find(|el| el.path.ends_with("/notice"))
        .ok_or("saved notice element")?;
    assert!(
        notice_el.rect[0] >= 0.0
            && notice_el.rect[0] + notice_el.rect[2] <= WINDOW_SIZE.0
            && notice_el.rect[1] >= 0.0
            && notice_el.rect[1] + notice_el.rect[3] <= WINDOW_SIZE.1,
        "saved notice overflowed window: {:?}",
        notice_el.rect
    );
    Ok(())
}

#[test]
fn startup_probe_reports_missing_streamlink_on_ready() {
    let settings_path = temp_settings_path("probe");
    let app = build_app_with(
        Settings::default(),
        Some(settings_path),
        "/nonexistent/streamflow-missing-streamlink".to_owned(),
        None,
    );
    let mut rt = app.headless_runtime_with_on_ready(WINDOW_SIZE, Env::new(false, 1.0));
    rt.frame(0.0);

    let deadline = Instant::now() + Duration::from_secs(3);
    while rt.state.caps.is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
        rt.frame(1.0 / 60.0);
    }

    assert!(matches!(
        rt.state.caps,
        Some(StreamlinkCaps::Unavailable(_))
    ));
    assert!(rt.state.notice.as_ref().is_some_and(|notice| {
        notice.kind == NoticeKind::Error && notice.text.contains("Streamlink not found")
    }));
    assert!(rt.find("notice").is_some());
}

#[test]
fn stale_session_exit_event_is_ignored() -> Result<(), String> {
    let settings_path = temp_settings_path("stale");
    let app = build_app_with(
        Settings::default(),
        Some(settings_path),
        "streamlink".to_owned(),
        None,
    );
    let handle = app.handle();
    let mut rt = app.headless_runtime(WINDOW_SIZE, Env::new(false, 1.0));
    rt.frame(0.0);

    let channel = Channel::parse("shroud").ok_or("parse shroud")?;
    rt.state.playback = Playback::Playing {
        session_id: 2,
        channel,
        ad_block: true,
        session: None,
    };

    handle.update(|state, tx| state.on_stream_event(1, StreamEvent::Ended, tx));
    rt.frame(1.0 / 60.0);

    assert!(rt.state.playback.is_playing());
    assert_eq!(rt.state.playback.session_id(), Some(2));
    Ok(())
}

#[test]
fn refuses_offline_favorite_and_waits_for_streamlink_playing_evidence() -> Result<(), String> {
    let dir = temp_dir("offline-and-start");
    let fake_bin = write_fake_streamlink(
        &dir,
        "quiet-streamlink",
        "sleep 5",
        "ping -n 6 127.0.0.1 >nul",
    )?;
    let mut settings = Settings::default();
    settings.quick_streams.push(SavedStream {
        name: "Summit1g".to_owned(),
        url: "https://www.twitch.tv/summit1g".to_owned(),
        status: StreamStatus::Offline,
        last_checked: None,
    });
    let app = build_app_with(
        settings,
        Some(dir.join("settings.json")),
        fake_bin.to_str().ok_or("utf8 path")?.to_owned(),
        None,
    );
    let handle = app.handle();
    let mut rt = app.headless_runtime(WINDOW_SIZE, Env::new(false, 1.0));
    rt.frame(0.0);

    handle.update(|state, tx| {
        state.apply_probe(
            StreamlinkCaps::Available {
                supports_proxy: false,
            },
            tx,
        );
    });
    rt.frame(1.0 / 60.0);

    rt.click("slot-0");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.playback.is_idle());
    assert!(
        rt.state
            .notice
            .as_ref()
            .is_some_and(|n| { n.kind == NoticeKind::Error && n.text.contains("offline") })
    );

    let live = Channel::parse("shroud").ok_or("parse shroud")?;
    handle.update(move |state, tx| state.start_channel(live, tx));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.playback.is_starting());

    rt.frame(1.5);
    assert!(rt.state.playback.is_starting());

    let sid = rt.state.playback.session_id().ok_or("session id")?;
    handle.update(move |state, tx| state.on_stream_event(sid, StreamEvent::Playing, tx));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.playback.is_playing());

    handle.update(State::stop_stream);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.playback.is_idle());
    Ok(())
}

#[test]
fn start_before_probe_defers_until_probe_and_enables_proxy() -> Result<(), String> {
    let dir = temp_dir("probe-race");
    let fake_bin = write_fake_streamlink(
        &dir,
        "proxy-streamlink",
        "sleep 5",
        "ping -n 6 127.0.0.1 >nul",
    )?;
    let app = build_app_with(
        Settings::default(),
        Some(dir.join("settings.json")),
        fake_bin.to_str().ok_or("utf8 path")?.to_owned(),
        None,
    );
    let handle = app.handle();
    let mut rt = app.headless_runtime(WINDOW_SIZE, Env::new(false, 1.0));
    rt.frame(0.0);

    let channel = Channel::parse("shroud").ok_or("parse shroud")?;
    handle.update(move |state, tx| state.start_channel(channel, tx));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.playback.is_idle());
    assert_eq!(
        rt.state.pending_start.as_ref().map(Channel::login),
        Some("shroud")
    );

    handle.update(|state, tx| {
        state.apply_probe(
            StreamlinkCaps::Available {
                supports_proxy: true,
            },
            tx,
        );
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.pending_start.is_none());
    assert!(matches!(
        rt.state.playback,
        Playback::Starting { ad_block: true, .. }
    ));

    handle.update(State::stop_stream);
    rt.frame(1.0 / 60.0);
    Ok(())
}

#[test]
fn unreadable_settings_are_preserved_and_startup_notice_arms_wake() -> Result<(), String> {
    let dir = temp_dir("unreadable");
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let settings_path = dir.join("settings.json");
    let broken = "{ not valid json";
    fs::write(&settings_path, broken).map_err(|err| err.to_string())?;

    let app = build_app_with(
        Settings::default(),
        Some(settings_path.clone()),
        "streamlink".to_owned(),
        Some("Failed to parse settings".to_owned()),
    );
    let mut rt = app.headless_runtime(WINDOW_SIZE, Env::new(false, 1.0));
    rt.frame(0.0);

    assert!(rt.state.notice.as_ref().is_some_and(|n| {
        n.kind == NoticeKind::Error && n.text.contains("Failed to parse settings")
    }));
    assert!(rt.next_wake().is_some());

    rt.frame(9.0);
    assert!(rt.state.notice.is_none());

    rt.click("slot-0");
    rt.frame(1.0 / 60.0);
    rt.click("add-name-input");
    type_text(&mut rt, "Shroud");
    rt.click("add-channel-input");
    type_text(&mut rt, "shroud");
    rt.click("add-confirm-btn");
    rt.frame(1.0 / 60.0);

    let on_disk = fs::read_to_string(&settings_path).map_err(|err| err.to_string())?;
    assert_eq!(on_disk, broken);
    assert!(
        rt.state
            .notice
            .as_ref()
            .is_some_and(|n| { n.kind == NoticeKind::Error && n.text.contains("settings.json") })
    );
    Ok(())
}

#[test]
fn double_click_on_add_saves_once_and_keeps_dialog_closed() -> Result<(), String> {
    let settings_path = temp_settings_path("double-click-add");
    let app = build_app_with(
        Settings::default(),
        Some(settings_path),
        "streamlink".to_owned(),
        None,
    );
    let mut rt = app.headless_runtime(WINDOW_SIZE, Env::new(false, 1.0));
    rt.frame(0.0);

    rt.click("slot-0");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.add_dialog_open);

    rt.click("add-name-input");
    type_text(&mut rt, "Shroud");
    rt.click("add-channel-input");
    type_text(&mut rt, "shroud");

    let (add_x, add_y) = rt.find("add-confirm-btn").ok_or("add-confirm-btn bounds")?;
    rt.pointer_down(add_x, add_y);
    rt.pointer_up(add_x, add_y);
    rt.frame(1.0 / 60.0);

    assert!(!rt.state.add_dialog_open);
    assert_eq!(rt.state.settings.quick_streams.len(), 1);

    rt.frame(rt.double_click_interval - 0.05);

    rt.pointer_down(add_x, add_y);
    rt.pointer_up(add_x, add_y);
    rt.frame(1.0 / 60.0);

    assert!(!rt.state.add_dialog_open);
    assert_eq!(rt.state.settings.quick_streams.len(), 1);

    rt.frame(rt.double_click_interval + 0.1);
    rt.click("slot-1");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.add_dialog_open);
    Ok(())
}
