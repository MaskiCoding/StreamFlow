use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;

use crate::twitch::Channel;

pub const DEFAULT_BIN: &str = "streamlink";
pub const PROXY_URL: &str = "https://eu.luminous.dev";
const PROXY_FLAG: &str = "--twitch-proxy-playlist";
const PROXY_FALLBACK_FLAG: &str = "--twitch-proxy-playlist-fallback";
const STOP_GRACE: Duration = Duration::from_millis(500);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamlinkCaps {
    Available { supports_proxy: bool },
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Playing,
    Ended,
    Failed(String),
}

pub fn probe(bin: &str) -> StreamlinkCaps {
    let mut cmd = Command::new(bin);
    cmd.arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    match cmd.output() {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            if output.status.success() {
                let supports_proxy = stdout.contains(PROXY_FLAG) || stderr.contains(PROXY_FLAG);
                StreamlinkCaps::Available { supports_proxy }
            } else {
                let detail = pick_error_from_text(&stdout, &stderr).unwrap_or_else(|| {
                    format!("Streamlink probe exited with status {}", output.status)
                });
                log::warn!("streamlink probe failed for {bin}: {detail}");
                StreamlinkCaps::Unavailable(detail)
            }
        }
        Err(err) => {
            log::warn!("streamlink binary '{bin}' unavailable: {err}");
            StreamlinkCaps::Unavailable(format!(
                "Streamlink not found ({err}). Install Streamlink and VLC to watch streams."
            ))
        }
    }
}

pub fn build_args(channel: &Channel, quality: &str, supports_proxy: bool) -> Vec<String> {
    let mut args = Vec::new();
    if supports_proxy {
        args.push(PROXY_FLAG.to_owned());
        args.push(PROXY_URL.to_owned());
        args.push(PROXY_FALLBACK_FLAG.to_owned());
    }
    args.push(channel.url());
    args.push(quality.to_owned());
    args.push("--player-continuous-http".to_owned());
    args.push("--twitch-low-latency".to_owned());
    args
}

#[derive(Debug)]
struct SessionInner {
    pid: u32,
    stopped: AtomicBool,
    exited: Mutex<bool>,
    exited_cv: Condvar,
}

#[derive(Debug)]
pub struct StreamSession {
    inner: Arc<SessionInner>,
}

impl StreamSession {
    pub fn start(
        bin: &str,
        channel: &Channel,
        quality: &str,
        supports_proxy: bool,
        on_event: impl Fn(StreamEvent) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let args = build_args(channel, quality, supports_proxy);
        let mut cmd = Command::new(bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(unix)]
        cmd.process_group(0);

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd.spawn().map_err(|err| {
            log::warn!("failed to spawn streamlink '{bin}': {err}");
            format!("Failed to start Streamlink ({err}). Ensure Streamlink is installed.")
        })?;

        let pid = child.id();
        let inner = Arc::new(SessionInner {
            pid,
            stopped: AtomicBool::new(false),
            exited: Mutex::new(false),
            exited_cv: Condvar::new(),
        });

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let on_event: Arc<dyn Fn(StreamEvent) + Send + Sync> = Arc::new(on_event);
        let playing_emitted = Arc::new(AtomicBool::new(false));
        let output_lines = Arc::new(Mutex::new(OutputCollector::default()));

        let stdout_thread = stdout.map(|pipe| {
            spawn_pipe_reader(
                pipe,
                false,
                Arc::clone(&output_lines),
                Arc::clone(&playing_emitted),
                Arc::clone(&inner),
                Arc::clone(&on_event),
            )
        });
        let stderr_thread = stderr.map(|pipe| {
            spawn_pipe_reader(
                pipe,
                true,
                Arc::clone(&output_lines),
                Arc::clone(&playing_emitted),
                Arc::clone(&inner),
                Arc::clone(&on_event),
            )
        });

        let watch_inner = Arc::clone(&inner);
        thread::Builder::new()
            .name(format!("streamlink-wait-{pid}"))
            .spawn(move || {
                let wait_result = child.wait();

                if let Some(handle) = stdout_thread
                    && handle.join().is_err()
                {
                    log::warn!("streamlink stdout reader panicked");
                }
                if let Some(handle) = stderr_thread
                    && handle.join().is_err()
                {
                    log::warn!("streamlink stderr reader panicked");
                }

                mark_exited(&watch_inner);

                if watch_inner.stopped.load(Ordering::SeqCst) {
                    return;
                }

                match wait_result {
                    Ok(status) if status.success() => on_event(StreamEvent::Ended),
                    Ok(status) => {
                        let line = output_lines
                            .lock()
                            .ok()
                            .and_then(|collector| collector.best_error())
                            .unwrap_or_else(|| format!("Streamlink exited with status {status}"));
                        log::warn!("streamlink PID {pid} failed: {line}");
                        on_event(StreamEvent::Failed(line));
                    }
                    Err(err) => {
                        log::warn!("failed waiting on streamlink PID {pid}: {err}");
                        on_event(StreamEvent::Failed(format!(
                            "Streamlink process error: {err}"
                        )));
                    }
                }
            })
            .map_err(|err| {
                terminate_process_group(pid, true);
                format!("Failed to watch Streamlink process: {err}")
            })?;

        Ok(Self { inner })
    }

    pub fn pid(&self) -> u32 {
        self.inner.pid
    }

    pub fn has_exited(&self) -> bool {
        is_exited(&self.inner)
    }

    pub fn stop(&self) {
        if self.inner.stopped.swap(true, Ordering::SeqCst) || is_exited(&self.inner) {
            return;
        }
        let inner = Arc::clone(&self.inner);
        if let Err(err) = thread::Builder::new()
            .name(format!("streamlink-stop-{}", inner.pid))
            .spawn(move || terminate_and_wait(&inner))
        {
            log::warn!("failed to spawn streamlink stop thread: {err}");
            terminate_process_group(self.inner.pid, true);
        }
    }

    pub fn stop_blocking(&self) {
        let already_stopped = self.inner.stopped.swap(true, Ordering::SeqCst);
        if is_exited(&self.inner) {
            return;
        }
        if already_stopped {
            let _ = wait_for_exit(&self.inner, STOP_GRACE * 2);
            return;
        }
        terminate_and_wait(&self.inner);
    }
}

impl Drop for StreamSession {
    fn drop(&mut self) {
        self.stop();
    }
}

fn terminate_and_wait(inner: &SessionInner) {
    terminate_process_group(inner.pid, false);

    if wait_for_exit(inner, STOP_GRACE) {
        return;
    }

    terminate_process_group(inner.pid, true);
    let _ = wait_for_exit(inner, STOP_GRACE);
}

#[derive(Default)]
struct OutputCollector {
    error: Option<String>,
    stderr: Option<String>,
    stdout: Option<String>,
}

impl OutputCollector {
    fn push(&mut self, line: &str, is_stderr: bool) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        if is_error_line(trimmed) {
            self.error = Some(trimmed.to_owned());
        }
        if is_stderr {
            self.stderr = Some(trimmed.to_owned());
        } else {
            self.stdout = Some(trimmed.to_owned());
        }
    }

    fn best_error(&self) -> Option<String> {
        self.error
            .clone()
            .or_else(|| self.stderr.clone())
            .or_else(|| self.stdout.clone())
    }
}

fn spawn_pipe_reader<R: Read + Send + 'static>(
    pipe: R,
    is_stderr: bool,
    collector: Arc<Mutex<OutputCollector>>,
    playing_emitted: Arc<AtomicBool>,
    inner: Arc<SessionInner>,
    on_event: Arc<dyn Fn(StreamEvent) + Send + Sync>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let reader = BufReader::new(pipe);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(mut guard) = collector.lock() {
                guard.push(trimmed, is_stderr);
            }
            if is_playback_started_line(trimmed)
                && !inner.stopped.load(Ordering::SeqCst)
                && !playing_emitted.swap(true, Ordering::SeqCst)
            {
                on_event(StreamEvent::Playing);
            }
        }
    })
}

fn is_playback_started_line(line: &str) -> bool {
    line.contains("Starting player:") || line.contains("Opening stream:")
}

fn is_error_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.starts_with("error:")
        || lower.contains(": error:")
        || lower.contains("[error]")
        || lower.contains("unrecognized arguments")
}

fn pick_error_from_text(stdout: &str, stderr: &str) -> Option<String> {
    let mut collector = OutputCollector::default();
    for line in stdout.lines() {
        collector.push(line, false);
    }
    for line in stderr.lines() {
        collector.push(line, true);
    }
    collector.best_error()
}

fn mark_exited(inner: &SessionInner) {
    if let Ok(mut exited) = inner.exited.lock() {
        *exited = true;
        inner.exited_cv.notify_all();
    }
}

fn is_exited(inner: &SessionInner) -> bool {
    inner.exited.lock().map_or(true, |exited| *exited)
}

fn wait_for_exit(inner: &SessionInner, timeout: Duration) -> bool {
    let Ok(guard) = inner.exited.lock() else {
        return true;
    };
    if *guard {
        return true;
    }
    match inner
        .exited_cv
        .wait_timeout_while(guard, timeout, |exited| !*exited)
    {
        Ok((guard, _)) => *guard,
        Err(_) => true,
    }
}

#[cfg(unix)]
fn terminate_process_group(pid: u32, force: bool) {
    let signal = if force { "-KILL" } else { "-TERM" };
    let target = format!("-{pid}");
    if let Err(err) = Command::new("kill")
        .args([signal, "--", &target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        log::warn!("failed sending {signal} to process group {pid}: {err}");
    }
}

#[cfg(windows)]
fn terminate_process_group(pid: u32, _force: bool) {
    if let Err(err) = Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        log::warn!("failed running taskkill for PID {pid}: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_stock_args_without_proxy_flags() -> Result<(), String> {
        let channel = Channel::parse("shroud").ok_or("parse channel")?;
        let args = build_args(&channel, "720p", false);
        assert_eq!(
            args,
            vec![
                "https://www.twitch.tv/shroud",
                "720p",
                "--player-continuous-http",
                "--twitch-low-latency",
            ]
        );
        assert!(!args.iter().any(|arg| arg.contains("proxy-playlist")));
        assert!(!args.iter().any(|arg| arg.contains("disable-ads")));
        assert!(!args.iter().any(|arg| arg.contains("retry-streams")));
        Ok(())
    }

    #[test]
    fn builds_proxy_args_only_when_plugin_is_supported() -> Result<(), String> {
        let channel = Channel::parse("shroud").ok_or("parse channel")?;
        let args = build_args(&channel, "best", true);
        assert_eq!(
            args,
            vec![
                "--twitch-proxy-playlist",
                "https://eu.luminous.dev",
                "--twitch-proxy-playlist-fallback",
                "https://www.twitch.tv/shroud",
                "best",
                "--player-continuous-http",
                "--twitch-low-latency",
            ]
        );
        assert!(!args.iter().any(|arg| arg.contains("disable-ads")));
        Ok(())
    }

    #[test]
    fn probe_reports_missing_binary() {
        let caps = probe("/nonexistent/streamflow-missing-streamlink");
        assert!(matches!(
            caps,
            StreamlinkCaps::Unavailable(msg) if msg.contains("Streamlink not found")
        ));
    }

    #[test]
    fn prefers_streamlink_error_line_over_trailing_info() {
        let stdout = "[cli][info] Found matching plugin twitch\nerror: No playable streams found on this URL: https://www.twitch.tv/shroud\n[cli][info] Done\n";
        assert_eq!(
            pick_error_from_text(stdout, "").as_deref(),
            Some("error: No playable streams found on this URL: https://www.twitch.tv/shroud")
        );
    }
}
