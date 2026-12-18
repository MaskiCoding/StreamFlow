use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use streamflow::streamlink::{StreamEvent, StreamSession, StreamlinkCaps, probe};
use streamflow::twitch::Channel;

fn test_script_dir(tag: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("streamflow-proc-{tag}-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    Ok(dir)
}

#[cfg(unix)]
fn write_fake_bin(
    dir: &Path,
    name: &str,
    unix_body: &str,
    _win_body: &str,
) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt as _;

    let path = dir.join(name);
    let content = format!("#!/bin/sh\n{unix_body}\n");
    fs::write(&path, content).map_err(|err| err.to_string())?;
    let mut perms = fs::metadata(&path)
        .map_err(|err| err.to_string())?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).map_err(|err| err.to_string())?;
    Ok(path)
}

#[cfg(windows)]
fn write_fake_bin(
    dir: &Path,
    name: &str,
    _unix_body: &str,
    win_body: &str,
) -> Result<PathBuf, String> {
    let path = dir.join(format!("{name}.cmd"));
    let content = format!("@echo off\r\n{win_body}\r\n");
    fs::write(&path, content).map_err(|err| err.to_string())?;
    Ok(path)
}

#[test]
fn probe_detects_stock_and_proxy_plugin_capabilities() -> Result<(), String> {
    let dir = test_script_dir("probe")?;
    let stock = write_fake_bin(
        &dir,
        "stock-streamlink",
        "echo 'usage: streamlink [OPTIONS] [URL] [STREAM]'",
        "echo usage: streamlink [OPTIONS] [URL] [STREAM]",
    )?;
    let with_proxy = write_fake_bin(
        &dir,
        "proxy-streamlink",
        "echo '  --twitch-proxy-playlist URL'",
        "echo   --twitch-proxy-playlist URL",
    )?;

    let stock_caps = probe(stock.to_str().ok_or("utf8 path")?);
    assert_eq!(
        stock_caps,
        StreamlinkCaps::Available {
            supports_proxy: false
        }
    );

    let proxy_caps = probe(with_proxy.to_str().ok_or("utf8 path")?);
    assert_eq!(
        proxy_caps,
        StreamlinkCaps::Available {
            supports_proxy: true
        }
    );
    Ok(())
}

#[test]
fn failing_streamlink_emits_last_error_line() -> Result<(), String> {
    let dir = test_script_dir("fail")?;
    let script = write_fake_bin(
        &dir,
        "fail-streamlink",
        "echo '[cli][info] Found matching plugin twitch'\necho 'error: No playable streams found on this URL: https://www.twitch.tv/shroud' >&2\nexit 1",
        "echo [cli][info] Found matching plugin twitch\r\necho error: No playable streams found on this URL: https://www.twitch.tv/shroud 1>&2\r\nexit /b 1",
    )?;

    let channel = Channel::parse("shroud").ok_or("parse channel")?;
    let (tx, rx) = mpsc::channel();
    let _session = StreamSession::start(
        script.to_str().ok_or("utf8 path")?,
        &channel,
        "best",
        false,
        move |event| {
            drop(tx.send(event));
        },
    )?;

    let event = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|err| format!("timed out waiting for failure event: {err}"))?;
    assert_eq!(
        event,
        StreamEvent::Failed(
            "error: No playable streams found on this URL: https://www.twitch.tv/shroud".to_owned()
        )
    );
    Ok(())
}

#[test]
fn exiting_streamlink_emits_playing_then_ended() -> Result<(), String> {
    let dir = test_script_dir("end")?;
    let script = write_fake_bin(
        &dir,
        "end-streamlink",
        "echo '[cli][info] Starting player: vlc'\nsleep 0.1\nexit 0",
        "echo [cli][info] Starting player: vlc\r\nexit /b 0",
    )?;

    let channel = Channel::parse("shroud").ok_or("parse channel")?;
    let (tx, rx) = mpsc::channel();
    let _session = StreamSession::start(
        script.to_str().ok_or("utf8 path")?,
        &channel,
        "best",
        false,
        move |event| {
            drop(tx.send(event));
        },
    )?;

    let mut events = Vec::new();
    while let Ok(event) = rx.recv_timeout(Duration::from_secs(5)) {
        let done = matches!(event, StreamEvent::Ended | StreamEvent::Failed(_));
        events.push(event);
        if done {
            break;
        }
    }

    assert!(events.contains(&StreamEvent::Playing));
    assert_eq!(events.last(), Some(&StreamEvent::Ended));
    Ok(())
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    use std::process::{Command, Stdio};

    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(unix)]
#[test]
fn stop_kills_only_child_process_group_and_leaves_control_process_alive() -> Result<(), String> {
    use std::process::{Command, Stdio};
    use std::thread;

    let dir = test_script_dir("group-stop")?;
    let grandchild_pid_file = dir.join("grandchild.pid");
    let pid_file_str = grandchild_pid_file.to_str().ok_or("utf8 path")?;

    let script = write_fake_bin(
        &dir,
        "long-streamlink",
        &format!(
            "trap '' TERM\nsleep 60 &\necho $! > '{pid_file_str}'\necho '[cli][info] Starting player: fake-vlc'\nwait"
        ),
        "",
    )?;

    let mut control = Command::new("sleep")
        .arg("60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| err.to_string())?;

    let channel = Channel::parse("shroud").ok_or("parse channel")?;
    let (tx, rx) = mpsc::channel();
    let session = StreamSession::start(
        script.to_str().ok_or("utf8 path")?,
        &channel,
        "best",
        false,
        move |event| {
            drop(tx.send(event));
        },
    )?;

    let started = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|err| format!("timed out waiting for start: {err}"))?;
    assert_eq!(started, StreamEvent::Playing);

    let mut grandchild_pid = None;
    for _ in 0..50 {
        if let Ok(text) = fs::read_to_string(&grandchild_pid_file)
            && let Ok(parsed) = text.trim().parse::<u32>()
        {
            grandchild_pid = Some(parsed);
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let grandchild_pid = grandchild_pid.ok_or("grandchild PID was not written")?;
    let child_pid = session.pid();

    let stop_started = Instant::now();
    session.stop();
    let stop_elapsed = stop_started.elapsed();
    assert!(
        stop_elapsed < Duration::from_millis(300),
        "stop() blocked caller thread for {stop_elapsed:?}"
    );

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut child_alive = true;
    let mut grandchild_alive = true;
    while Instant::now() < deadline {
        child_alive = pid_alive(child_pid);
        grandchild_alive = pid_alive(grandchild_pid);
        if !child_alive && !grandchild_alive {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    let control_exited = control.try_wait().map_err(|err| err.to_string())?;

    drop(control.kill());
    drop(control.wait());

    assert!(!child_alive, "streamlink child {child_pid} stayed alive");
    assert!(
        !grandchild_alive,
        "player grandchild {grandchild_pid} stayed alive"
    );
    assert!(
        control_exited.is_none(),
        "unrelated control process was killed"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn quit_after_stop_waits_for_stopped_process_group_to_exit() -> Result<(), String> {
    use std::thread;

    use rune::{Env, QuitReason, QuitResponse};
    use streamflow::app::{State, WINDOW_SIZE, build_app_with};
    use streamflow::settings::Settings;

    let dir = test_script_dir("quit-after-stop")?;
    let child_pid_file = dir.join("child.pid");
    let grandchild_pid_file = dir.join("grandchild.pid");
    let child_pid_str = child_pid_file.to_str().ok_or("utf8 path")?;
    let grandchild_pid_str = grandchild_pid_file.to_str().ok_or("utf8 path")?;

    let script = write_fake_bin(
        &dir,
        "stubborn-streamlink",
        &format!(
            "trap '' TERM\necho $$ > '{child_pid_str}'\nsleep 60 &\necho $! > '{grandchild_pid_str}'\necho '[cli][info] Starting player: fake-vlc'\nwait"
        ),
        "",
    )?;

    let app = build_app_with(
        Settings::default(),
        Some(dir.join("settings.json")),
        script.to_str().ok_or("utf8 path")?.to_owned(),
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

    let channel = Channel::parse("shroud").ok_or("parse channel")?;
    handle.update(move |state, tx| state.start_channel(channel, tx));
    rt.frame(1.0 / 60.0);

    let deadline = Instant::now() + Duration::from_secs(5);
    while !rt.state.playback.is_playing() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.playback.is_playing());

    let child_pid = fs::read_to_string(&child_pid_file)
        .map_err(|err| err.to_string())?
        .trim()
        .parse::<u32>()
        .map_err(|err| err.to_string())?;
    let grandchild_pid = fs::read_to_string(&grandchild_pid_file)
        .map_err(|err| err.to_string())?
        .trim()
        .parse::<u32>()
        .map_err(|err| err.to_string())?;

    handle.update(State::stop_stream);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.playback.is_idle());

    assert_eq!(rt.request_quit(QuitReason::User), QuitResponse::Quit);

    let child_alive = pid_alive(child_pid);
    let reap_deadline = Instant::now() + Duration::from_secs(1);
    let mut grandchild_alive = true;
    while Instant::now() < reap_deadline {
        grandchild_alive = pid_alive(grandchild_pid);
        if !grandchild_alive {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }

    assert!(
        !child_alive,
        "stopped child {child_pid} was still alive when quit returned"
    );
    assert!(
        !grandchild_alive,
        "stopped grandchild {grandchild_pid} was still alive when quit returned"
    );
    Ok(())
}
