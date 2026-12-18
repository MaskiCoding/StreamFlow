use std::path::PathBuf;
use std::thread;

use chrono::Utc;
use rune::{
    App, AppHandle, AppSpec, ColorScheme, Cursor, Cx, El, Latest, PointerPress, TextEdit, Tx,
    WakeKey, Waker, WindowOptions, col, el, row, text,
};
use rune_kit::{
    Button, ButtonVariant, Callout, ControlSize, Dialog, Field, Kit, MenuItem, Select,
    SelectAppearance, SelectState, TextInput, context_menu, root,
};

use crate::settings::{AddFavoriteError, QUALITIES, SavedStream, Settings, StreamStatus};
use crate::streamlink::{self, DEFAULT_BIN, StreamEvent, StreamSession, StreamlinkCaps};
use crate::theme::streamflow_kit;
use crate::twitch::{self, Channel};

pub const WINDOW_SIZE: (f32, f32) = (500.0, 358.0);

const WAKE_NOTICE: WakeKey = WakeKey::new(1);
const NOTICE_INFO_SECS: f64 = 3.0;
const NOTICE_ERROR_SECS: f64 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub text: String,
    pub kind: NoticeKind,
    pub due: f64,
}

pub enum Playback {
    Idle,
    Starting {
        session_id: u64,
        channel: Channel,
        ad_block: bool,
        session: StreamSession,
    },
    Playing {
        session_id: u64,
        channel: Channel,
        ad_block: bool,
        session: Option<StreamSession>,
    },
}

impl Playback {
    pub fn session_id(&self) -> Option<u64> {
        match self {
            Self::Idle => None,
            Self::Starting { session_id, .. } | Self::Playing { session_id, .. } => {
                Some(*session_id)
            }
        }
    }

    pub fn active_channel(&self) -> Option<&Channel> {
        match self {
            Self::Idle => None,
            Self::Starting { channel, .. } | Self::Playing { channel, .. } => Some(channel),
        }
    }

    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    pub fn is_starting(&self) -> bool {
        matches!(self, Self::Starting { .. })
    }

    pub fn is_playing(&self) -> bool {
        matches!(self, Self::Playing { .. })
    }

    fn take_session(&mut self) -> Option<StreamSession> {
        match std::mem::replace(self, Self::Idle) {
            Self::Starting { session, .. }
            | Self::Playing {
                session: Some(session),
                ..
            } => Some(session),
            Self::Idle | Self::Playing { session: None, .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusRefresh {
    Idle,
    Background,
    Manual,
}

impl StatusRefresh {
    const fn is_active(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

type SceneEntry = (&'static str, fn(&mut State));

pub struct State {
    handle: AppHandle<State>,
    kit: Kit,
    settings_path: Option<PathBuf>,
    settings_unreadable: bool,
    settings_error: Option<String>,
    streamlink_bin: String,
    pub settings: Settings,
    pub caps: Option<StreamlinkCaps>,
    pub pending_start: Option<Channel>,
    pub channel_input: TextEdit,
    quality_select: SelectState,
    pub playback: Playback,
    stopping: Vec<StreamSession>,
    next_session_id: u64,
    status_check: Latest<Result<Vec<(Channel, StreamStatus)>, String>>,
    status_refresh: StatusRefresh,
    pub notice: Option<Notice>,
    pub add_dialog_open: bool,
    add_dialog_closed_at: Option<f64>,
    pub add_name: TextEdit,
    pub add_channel: TextEdit,
    pub add_error: Option<AddFavoriteError>,
    context_menu: Option<(usize, PointerPress)>,
}

impl State {
    fn new(
        handle: AppHandle<State>,
        settings: Settings,
        settings_path: Option<PathBuf>,
        streamlink_bin: String,
        settings_error: Option<String>,
    ) -> Self {
        Self {
            handle,
            kit: streamflow_kit(),
            settings_path,
            settings_unreadable: settings_error.is_some(),
            settings_error,
            streamlink_bin,
            settings,
            caps: None,
            pending_start: None,
            channel_input: TextEdit::default(),
            quality_select: SelectState::default(),
            playback: Playback::Idle,
            stopping: Vec::new(),
            next_session_id: 0,
            status_check: Latest::default(),
            status_refresh: StatusRefresh::Idle,
            notice: None,
            add_dialog_open: false,
            add_dialog_closed_at: None,
            add_name: TextEdit::default(),
            add_channel: TextEdit::default(),
            add_error: None,
            context_menu: None,
        }
    }

    fn persist_settings(&self) -> Result<(), String> {
        if self.settings_unreadable {
            return Err(
                "Settings file could not be read on startup; fix or remove settings.json to save."
                    .to_owned(),
            );
        }
        match &self.settings_path {
            Some(path) => self.settings.save_to_path(path),
            None => self.settings.save(),
        }
    }

    fn show_notice(&mut self, text: impl Into<String>, kind: NoticeKind, tx: &mut Tx) {
        let delay = match kind {
            NoticeKind::Error => NOTICE_ERROR_SECS,
            NoticeKind::Info | NoticeKind::Success => NOTICE_INFO_SECS,
        };
        let due = tx.clock() + delay;
        self.notice = Some(Notice {
            text: text.into(),
            kind,
            due,
        });
        tx.wake_at_key(WAKE_NOTICE, due);
    }

    fn clear_notice(&mut self, tx: &mut Tx) {
        self.notice = None;
        tx.cancel_wake(WAKE_NOTICE);
    }

    pub fn apply_probe(&mut self, caps: StreamlinkCaps, tx: &mut Tx) {
        let pending = self.pending_start.take();
        let unavailable = match &caps {
            StreamlinkCaps::Unavailable(err) => Some(err.clone()),
            StreamlinkCaps::Available { .. } => None,
        };
        self.caps = Some(caps);
        if let Some(err) = unavailable {
            self.show_notice(err, NoticeKind::Error, tx);
        } else if let Some(channel) = pending {
            self.start_channel(channel, tx);
        }
    }

    fn choose_quality(&mut self, quality: &str, tx: &mut Tx) {
        if self.settings.set_default_quality(quality)
            && let Err(err) = self.persist_settings()
        {
            self.show_notice(err, NoticeKind::Error, tx);
        }
    }

    fn main_action(&mut self, tx: &mut Tx) {
        if self.playback.is_idle() && self.pending_start.is_none() {
            self.watch_from_input(tx);
        } else {
            self.stop_stream(tx);
        }
    }

    fn watch_from_input(&mut self, tx: &mut Tx) {
        let raw = self.channel_input.text.trim().to_owned();
        if raw.is_empty() {
            self.show_notice(
                "Enter a Twitch username or channel URL.",
                NoticeKind::Error,
                tx,
            );
            return;
        }
        let Some(channel) = Channel::parse(&raw) else {
            self.show_notice(
                "Invalid Twitch username or channel URL.",
                NoticeKind::Error,
                tx,
            );
            return;
        };
        self.start_channel(channel, tx);
    }

    fn retire_playback(&mut self) {
        if let Some(session) = self.playback.take_session() {
            session.stop();
            if !session.has_exited() {
                self.stopping.push(session);
            }
        }
    }

    pub fn start_channel(&mut self, channel: Channel, tx: &mut Tx) {
        if self.settings.is_offline(&channel) {
            self.show_notice(
                format!("{} is offline.", channel.display_name()),
                NoticeKind::Error,
                tx,
            );
            return;
        }

        let ad_block = match &self.caps {
            None => {
                self.pending_start = Some(channel);
                return;
            }
            Some(StreamlinkCaps::Unavailable(msg)) => {
                self.show_notice(msg.clone(), NoticeKind::Error, tx);
                return;
            }
            Some(StreamlinkCaps::Available { supports_proxy }) => *supports_proxy,
        };

        self.pending_start = None;
        self.retire_playback();

        self.next_session_id = self.next_session_id.wrapping_add(1);
        let session_id = self.next_session_id;
        let quality = self.settings.effective_quality().to_owned();
        let handle = self.handle.clone();

        match StreamSession::start(
            &self.streamlink_bin,
            &channel,
            &quality,
            ad_block,
            move |event| {
                handle.update(move |state, tx| state.on_stream_event(session_id, event, tx));
            },
        ) {
            Ok(session) => {
                self.playback = Playback::Starting {
                    session_id,
                    channel,
                    ad_block,
                    session,
                };
            }
            Err(err) => {
                self.playback = Playback::Idle;
                self.show_notice(err, NoticeKind::Error, tx);
            }
        }
    }

    pub fn stop_stream(&mut self, tx: &mut Tx) {
        if self.pending_start.take().is_some() {
            self.show_notice("Stream stopped.", NoticeKind::Info, tx);
            return;
        }
        if self.playback.is_idle() {
            return;
        }
        self.retire_playback();
        self.show_notice("Stream stopped.", NoticeKind::Info, tx);
    }

    pub fn on_stream_event(&mut self, session_id: u64, event: StreamEvent, tx: &mut Tx) {
        if self.playback.session_id() != Some(session_id) {
            return;
        }

        match event {
            StreamEvent::Playing => self.promote_to_playing(tx),
            StreamEvent::Ended => {
                self.retire_playback();
                self.show_notice("Stream ended.", NoticeKind::Info, tx);
            }
            StreamEvent::Failed(line) => {
                self.retire_playback();
                self.show_notice(line, NoticeKind::Error, tx);
            }
        }
    }

    fn promote_to_playing(&mut self, tx: &mut Tx) {
        if !self.playback.is_starting() {
            return;
        }
        let previous = std::mem::replace(&mut self.playback, Playback::Idle);
        if let Playback::Starting {
            session_id,
            channel,
            ad_block,
            session,
        } = previous
        {
            let name = channel.display_name();
            self.playback = Playback::Playing {
                session_id,
                channel,
                ad_block,
                session: Some(session),
            };
            let mode = if ad_block {
                "ad block on"
            } else {
                "ad block off"
            };
            self.show_notice(
                format!("Watching {name} ({mode})."),
                NoticeKind::Success,
                tx,
            );
        }
    }

    fn slot_press_suppressed(&self, tx: &Tx) -> bool {
        self.add_dialog_closed_at
            .is_some_and(|closed_at| tx.clock() - closed_at <= tx.double_click_interval())
    }

    fn click_favorite(&mut self, index: usize, tx: &mut Tx) {
        if self.slot_press_suppressed(tx) {
            return;
        }
        let Some(stream) = self.settings.quick_streams.get(index).cloned() else {
            self.open_add_dialog(tx);
            return;
        };
        let Some(channel) = stream.channel() else {
            self.show_notice(
                "Saved favorite has an invalid Twitch URL.",
                NoticeKind::Error,
                tx,
            );
            return;
        };
        self.channel_input = TextEdit::new(channel.login());
        self.start_channel(channel, tx);
    }

    fn open_add_dialog(&mut self, tx: &Tx) {
        if self.slot_press_suppressed(tx) {
            return;
        }
        self.add_dialog_open = true;
        self.add_name = TextEdit::default();
        self.add_channel = TextEdit::default();
        self.add_error = None;
    }

    fn close_add_dialog(&mut self, tx: &Tx) {
        self.add_dialog_open = false;
        self.add_error = None;
        self.add_dialog_closed_at = Some(tx.clock());
    }

    fn confirm_add_favorite(&mut self, tx: &mut Tx) {
        let name = self.add_name.text.clone();
        let input = self.add_channel.text.clone();
        match self.settings.add_favorite(&name, &input) {
            Ok(saved) => {
                self.close_add_dialog(tx);
                if let Err(err) = self.persist_settings() {
                    self.show_notice(err, NoticeKind::Error, tx);
                } else {
                    self.show_notice(format!("Saved {}.", saved.name), NoticeKind::Success, tx);
                }
            }
            Err(err) => {
                self.add_error = Some(err);
            }
        }
    }

    fn remove_favorite(&mut self, index: usize, tx: &mut Tx) {
        self.context_menu = None;
        if let Some(removed) = self.settings.remove_favorite(index) {
            if let Err(err) = self.persist_settings() {
                self.show_notice(err, NoticeKind::Error, tx);
            } else {
                self.show_notice(format!("Removed {}.", removed.name), NoticeKind::Info, tx);
            }
        }
    }

    fn start_status_refresh(&mut self, manual: bool, tx: &mut Tx) {
        let channels = self.settings.favorite_channels();
        if channels.is_empty() {
            if manual {
                self.show_notice(
                    "Add a favorite stream to check status.",
                    NoticeKind::Info,
                    tx,
                );
            }
            return;
        }
        self.status_refresh = if manual {
            StatusRefresh::Manual
        } else {
            StatusRefresh::Background
        };
        self.status_check
            .request(channels, |list| twitch::fetch_statuses(&list));
    }

    fn apply_status_result(
        &mut self,
        result: Result<Vec<(Channel, StreamStatus)>, String>,
        tx: &mut Tx,
    ) {
        let manual = matches!(self.status_refresh, StatusRefresh::Manual);
        self.status_refresh = StatusRefresh::Idle;
        let checked_at = Utc::now();

        match result {
            Ok(updates) => {
                self.settings.apply_statuses(&updates, checked_at);
                if let Err(err) = self.persist_settings() {
                    log::warn!("failed to persist refreshed stream statuses: {err}");
                }
                if manual {
                    self.show_notice("Stream statuses updated.", NoticeKind::Success, tx);
                }
            }
            Err(err) => {
                self.settings.mark_all_unknown(checked_at);
                if manual {
                    self.show_notice(err, NoticeKind::Error, tx);
                }
            }
        }
    }
}

const SCENES: &[SceneEntry] = &[
    ("idle", scene_idle),
    ("favorites", scene_favorites),
    ("playing", scene_playing),
    ("add-modal", scene_add_modal),
    ("error", scene_error),
];

fn demo_favorites() -> Vec<SavedStream> {
    vec![
        SavedStream {
            name: "Shroud".to_owned(),
            url: "https://www.twitch.tv/shroud".to_owned(),
            status: StreamStatus::Online,
            last_checked: None,
        },
        SavedStream {
            name: "Summit1g".to_owned(),
            url: "https://www.twitch.tv/summit1g".to_owned(),
            status: StreamStatus::Offline,
            last_checked: None,
        },
        SavedStream {
            name: "Monstercat".to_owned(),
            url: "https://www.twitch.tv/monstercat".to_owned(),
            status: StreamStatus::Online,
            last_checked: None,
        },
        SavedStream {
            name: "Games Done Quick".to_owned(),
            url: "https://www.twitch.tv/gamesdonequick".to_owned(),
            status: StreamStatus::Unknown,
            last_checked: None,
        },
    ]
}

fn scene_idle(state: &mut State) {
    state.settings = Settings::default();
    state.retire_playback();
    state.pending_start = None;
    state.caps = Some(StreamlinkCaps::Available {
        supports_proxy: true,
    });
    state.settings_error = None;
    state.notice = None;
    state.add_dialog_open = false;
    state.add_dialog_closed_at = None;
}

fn scene_favorites(state: &mut State) {
    scene_idle(state);
    state.settings.quick_streams = demo_favorites();
}

fn scene_playing(state: &mut State) {
    scene_favorites(state);
    if let Some(channel) = Channel::parse("shroud") {
        state.channel_input = TextEdit::new(channel.login());
        state.playback = Playback::Playing {
            session_id: 1,
            channel,
            ad_block: true,
            session: None,
        };
    }
}

fn scene_add_modal(state: &mut State) {
    scene_idle(state);
    state.settings.quick_streams = demo_favorites().into_iter().take(2).collect();
    state.add_dialog_open = true;
    state.add_name = TextEdit::new("Lirik");
    state.add_channel = TextEdit::new("lirik");
}

fn scene_error(state: &mut State) {
    scene_favorites(state);
    state.notice = Some(Notice {
        text: "error: No playable streams found on this URL: https://www.twitch.tv/summit1g"
            .to_owned(),
        kind: NoticeKind::Error,
        due: 999.0,
    });
}

fn setup(state: &mut State, waker: Waker) {
    state.status_check.set_waker(waker);
}

fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;

    state.stopping.retain(|session| !session.has_exited());

    if let Some(err) = state.settings_error.take() {
        state.show_notice(err, NoticeKind::Error, tx);
        changed = true;
    }

    if let Some(notice) = &state.notice
        && now >= notice.due
    {
        state.notice = None;
        changed = true;
    }

    if let Some(result) = state.status_check.take() {
        state.apply_status_result(result, tx);
        changed = true;
    }

    changed
}

fn on_quit(state: &mut State, _tx: &mut Tx) {
    if let Some(session) = state.playback.take_session() {
        session.stop_blocking();
    }
    for session in state.stopping.drain(..) {
        session.stop_blocking();
    }
}

pub fn build_app() -> App<State> {
    let (settings, settings_error) = match Settings::load() {
        Ok(settings) => (settings, None),
        Err(err) => (Settings::default(), Some(err)),
    };
    build_app_with(settings, None, DEFAULT_BIN.to_owned(), settings_error)
}

pub fn build_app_with(
    settings: Settings,
    settings_path: Option<PathBuf>,
    streamlink_bin: String,
    settings_error: Option<String>,
) -> App<State> {
    let mut spec = AppSpec::without_init("StreamFlow", WINDOW_SIZE, view);
    spec.scenes = SCENES;
    spec.setup = Some(setup);
    spec.poll = Some(poll);

    let app = App::new(spec);
    let init_handle = app.handle();
    let ready_handle = app.handle();
    let ready_bin = streamlink_bin.clone();

    app.init(move || {
        State::new(
            init_handle,
            settings,
            settings_path,
            streamlink_bin,
            settings_error,
        )
    })
    .window_options(
        WindowOptions::default()
            .resizable(false)
            .min_size(WINDOW_SIZE)
            .max_size(WINDOW_SIZE),
    )
    .centered()
    .color_scheme(ColorScheme::Light)
    .on_ready(move |_| {
        let probe_handle = ready_handle.clone();
        let fallback_handle = ready_handle.clone();
        let bin = ready_bin.clone();
        if let Err(err) = thread::Builder::new()
            .name("streamlink-probe".into())
            .spawn(move || {
                let caps = streamlink::probe(&bin);
                probe_handle.update(move |state, tx| state.apply_probe(caps, tx));
            })
        {
            log::warn!("failed to spawn streamlink probe thread: {err}");
            let msg = format!("Failed to probe Streamlink: {err}");
            fallback_handle
                .update(move |state, tx| state.apply_probe(StreamlinkCaps::Unavailable(msg), tx));
        }

        ready_handle.update(|state, tx| state.start_status_refresh(false, tx));
    })
    .on_quit(on_quit)
}

fn view(state: &State, _cx: &mut Cx<State>) -> El {
    let k = &state.kit;
    let mut layer = Vec::new();

    let header = view_header(state, k);
    let input_row = view_input_row(state, k, &mut layer);
    let action_btn = view_action_button(state, k);
    let favorites = view_favorites(state, k, &mut layer);
    let status = view_status_bar(state, k);

    let body = col()
        .w_full()
        .h_full()
        .padding(18.0)
        .gap(12.0)
        .fill(k.c.page)
        .child(header)
        .child(input_row)
        .child(action_btn)
        .child(favorites)
        .child(status);

    if let Some(notice) = &state.notice {
        layer.push(
            el().pin(Some(18.0), None, Some(18.0), Some(12.0))
                .child(view_notice(notice, k)),
        );
    }

    build_add_dialog(state, k, &mut layer);

    root(body, layer)
}

fn view_header(state: &State, k: &Kit) -> El {
    let title = text("StreamFlow")
        .font(rune::tok::type_::TITLE)
        .color(k.c.text_strong)
        .key("app-title");

    let mut bar = row().w_full().center_y().child(title).child(el().grow(1.0));

    if let Some(caps) = &state.caps {
        let (badge_label, bg, fg) = match caps {
            StreamlinkCaps::Unavailable(_) => ("Streamlink missing", k.c.danger.bg, k.c.danger.fg),
            StreamlinkCaps::Available {
                supports_proxy: true,
            } => ("Ad block ready", k.c.info.bg, k.c.text_accent),
            StreamlinkCaps::Available {
                supports_proxy: false,
            } => ("Stock Streamlink", k.c.layer_01, k.c.text_muted),
        };
        bar = bar.child(
            el().key("caps-badge")
                .px(8.0)
                .py(3.0)
                .radius(999.0)
                .fill(bg)
                .child(text(badge_label).font(k.ty.small).color(fg)),
        );
    }

    bar
}

fn view_input_row(state: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let trimmed = state.channel_input.text.trim();
    let parsed = Channel::parse(trimmed);
    let invalid = !trimmed.is_empty() && parsed.is_none();

    let mut input_builder = TextInput::new(&state.channel_input)
        .placeholder("Twitch username or URL")
        .label("Twitch username or URL")
        .width(None)
        .invalid(invalid)
        .on_edit(|s: &mut State| &mut s.channel_input)
        .on_submit(|s: &mut State, tx: &mut Tx| s.watch_from_input(tx));

    if let Some(channel) = parsed {
        input_builder = input_builder.trailing(
            el().key("channel-valid-pill")
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(k.c.info.bg)
                .child(
                    text(channel.login())
                        .font(k.ty.small)
                        .color(k.c.text_accent),
                ),
        );
    }

    let input = input_builder
        .build(k)
        .key("channel-input")
        .grow(1.0)
        .shrink()
        .min_w(0.0);

    let quality = Select::new("quality-select", &QUALITIES)
        .appearance(SelectAppearance::Field)
        .control_size(ControlSize::Large)
        .width(102.0)
        .label("Stream quality")
        .current(Some(state.settings.effective_quality()))
        .open_state(&state.quality_select, |s: &mut State| &mut s.quality_select)
        .on_choose(|s: &mut State, value, tx| s.choose_quality(value, tx))
        .build(k, layer);

    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(input)
        .child(quality)
}

fn view_action_button(state: &State, k: &Kit) -> El {
    let (label, variant) = match &state.playback {
        Playback::Idle if state.pending_start.is_none() => {
            ("Watch Stream", ButtonVariant::Contrast)
        }
        Playback::Idle | Playback::Starting { .. } => ("Cancel", ButtonVariant::Danger),
        Playback::Playing { .. } => ("Stop Stream", ButtonVariant::Danger),
    };

    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Large)
        .on_press(|s: &mut State, tx: &mut Tx| s.main_action(tx))
        .build(k)
        .key("watch-btn")
        .w_full()
}

fn view_favorites(state: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let heading = text("Saved Streams")
        .font(k.ty.body_medium)
        .color(k.c.text_base);

    let checking = state.status_refresh.is_active();
    let check_label = if checking {
        "Checking..."
    } else {
        "Check Streams"
    };
    let check_btn = Button::new(check_label)
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .disabled(checking)
        .on_press(|s: &mut State, tx: &mut Tx| s.start_status_refresh(true, tx))
        .build(k)
        .key("check-streams-btn");

    let section_header = row()
        .w_full()
        .center_y()
        .child(heading)
        .child(el().grow(1.0))
        .child(check_btn);

    let top_row = row()
        .w_full()
        .gap(10.0)
        .child(view_favorite_slot(state, 0, k, layer))
        .child(view_favorite_slot(state, 1, k, layer));

    let bottom_row = row()
        .w_full()
        .gap(10.0)
        .child(view_favorite_slot(state, 2, k, layer))
        .child(view_favorite_slot(state, 3, k, layer));

    col()
        .w_full()
        .gap(8.0)
        .child(section_header)
        .child(top_row)
        .child(bottom_row)
}

fn view_empty_favorite_slot(index: usize, k: &Kit) -> El {
    col()
        .key(format!("slot-{index}"))
        .role("button")
        .label(format!("Add favorite {}", index + 1))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(64.0)
        .radius(8.0)
        .center()
        .gap(2.0)
        .fill(k.c.layer_01)
        .hover_fill(k.c.surface_hover)
        .border(1.0, k.c.border_base)
        .on_press(|s: &mut State, tx: &mut Tx| s.open_add_dialog(tx))
        .child(text("+").font(k.ty.body_medium).color(k.c.text_muted))
        .child(text("Add stream").font(k.ty.small).color(k.c.text_muted))
}

fn view_favorite_slot(state: &State, index: usize, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(saved) = state.settings.quick_streams.get(index) else {
        return view_empty_favorite_slot(index, k);
    };
    let slot_key = format!("slot-{index}");

    let channel = saved.channel();
    let is_active = channel
        .as_ref()
        .is_some_and(|ch| state.playback.active_channel() == Some(ch));

    let dot_color = match saved.status {
        StreamStatus::Online => k.c.success.fg,
        StreamStatus::Offline => k.c.text_muted,
        StreamStatus::Unknown => k.c.warning.fg,
    };

    let fill = if is_active { k.c.info.bg } else { k.c.layer_01 };
    let border_color = if is_active {
        k.c.border_active
    } else {
        k.c.border_base
    };

    let title_row = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(el().size(8.0, 8.0).radius(4.0).fill(dot_color))
        .child(
            text(&saved.name)
                .font(k.ty.body_medium)
                .color(k.c.text_strong)
                .truncate()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        );

    let sub_text = channel.as_ref().map_or_else(
        || saved.status.label().to_owned(),
        |ch| format!("{} · {}", saved.status.label(), ch.login()),
    );

    let card = col()
        .key(slot_key)
        .role("button")
        .label(format!("{} ({})", saved.name, saved.status.label()))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(64.0)
        .px(12.0)
        .py(10.0)
        .radius(8.0)
        .gap(4.0)
        .justify_center()
        .fill(fill)
        .hover_fill(if is_active {
            k.c.info.bg
        } else {
            k.c.surface_hover
        })
        .border(1.0, border_color)
        .on_press(move |s: &mut State, tx: &mut Tx| s.click_favorite(index, tx))
        .on_secondary_press(move |s: &mut State, press: PointerPress, _| {
            s.context_menu = Some((index, press));
        })
        .child(title_row)
        .child(
            text(sub_text)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .truncate(),
        );

    let menu_point = state
        .context_menu
        .and_then(|(slot, point)| (slot == index).then_some(point));

    context_menu(format!("slot-menu-{index}"), card, menu_point)
        .label(format!("Actions for {}", saved.name))
        .item(
            MenuItem::new("Remove")
                .key(format!("remove-slot-{index}"))
                .danger(true)
                .on_select_tx(move |s: &mut State, tx: &mut Tx| s.remove_favorite(index, tx)),
        )
        .on_close(|s: &mut State| s.context_menu = None)
        .build(k, layer)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
}

fn view_status_bar(state: &State, k: &Kit) -> El {
    let (dot_color, status_text) = match &state.playback {
        Playback::Idle => {
            if let Some(channel) = &state.pending_start {
                (
                    k.c.warning.fg,
                    format!("Starting {}...", channel.display_name()),
                )
            } else {
                let label = if matches!(state.caps, Some(StreamlinkCaps::Unavailable(_))) {
                    "Idle · Streamlink unavailable".to_owned()
                } else {
                    "Idle".to_owned()
                };
                (k.c.text_muted, label)
            }
        }
        Playback::Starting { channel, .. } => (
            k.c.warning.fg,
            format!("Starting {}...", channel.display_name()),
        ),
        Playback::Playing {
            channel, ad_block, ..
        } => {
            let mode = if *ad_block {
                "Ad block on"
            } else {
                "Ad block off"
            };
            (
                k.c.success.fg,
                format!("Watching {} · {mode}", channel.display_name()),
            )
        }
    };

    row()
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .radius(8.0)
        .center_y()
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .child(el().size(8.0, 8.0).radius(4.0).fill(dot_color))
        .child(
            text(status_text)
                .key("status-text")
                .font(k.ty.small)
                .color(k.c.text_base)
                .truncate()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
}

fn view_notice(notice: &Notice, k: &Kit) -> El {
    let base = match notice.kind {
        NoticeKind::Error => Callout::danger().role("alert"),
        NoticeKind::Success => Callout::success().role("status"),
        NoticeKind::Info => Callout::info().role("status"),
    };

    k.elevate(
        base.description(&notice.text)
            .wrap_anywhere()
            .on_close_tx(|s: &mut State, tx: &mut Tx| s.clear_notice(tx))
            .build(k)
            .key("notice"),
        &k.elevation.floating,
    )
}

fn build_add_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let (name_error, channel_error) = match state.add_error {
        Some(err @ (AddFavoriteError::EmptyName | AddFavoriteError::NameTooLong)) => {
            (Some(err.to_string()), None)
        }
        Some(err) => (None, Some(err.to_string())),
        None => (None, None),
    };

    let name_field = Field::new()
        .label("Display Name")
        .error_opt(name_error.as_deref())
        .control(
            TextInput::new(&state.add_name)
                .placeholder("e.g. Shroud")
                .label("Display Name")
                .width(None)
                .invalid(name_error.is_some())
                .on_edit(|s: &mut State| &mut s.add_name)
                .on_submit(|s: &mut State, tx: &mut Tx| s.confirm_add_favorite(tx))
                .build(k)
                .key("add-name-input"),
        )
        .build(k);

    let channel_field = Field::new()
        .label("Twitch Username or URL")
        .error_opt(channel_error.as_deref())
        .control(
            TextInput::new(&state.add_channel)
                .placeholder("e.g. shroud")
                .label("Twitch Username or URL")
                .width(None)
                .invalid(channel_error.is_some())
                .on_edit(|s: &mut State| &mut s.add_channel)
                .on_submit(|s: &mut State, tx: &mut Tx| s.confirm_add_favorite(tx))
                .build(k)
                .key("add-channel-input"),
        )
        .build(k);

    let form = col()
        .w_full()
        .gap(12.0)
        .child(name_field)
        .child(channel_field);

    let footer = row()
        .gap(8.0)
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut State, tx: &mut Tx| s.close_add_dialog(tx))
                .build(k)
                .key("add-cancel-btn"),
        )
        .child(
            Button::new("Add")
                .variant(ButtonVariant::Submit)
                .on_press(|s: &mut State, tx: &mut Tx| s.confirm_add_favorite(tx))
                .build(k)
                .key("add-confirm-btn"),
        );

    Dialog::new("add-stream", "Add Favorite")
        .open(state.add_dialog_open)
        .modal(true)
        .width(380.0)
        .fit()
        .body_padded(true)
        .child(form)
        .footer(footer)
        .on_close_tx(|s: &mut State, tx: &mut Tx| s.close_add_dialog(tx))
        .build(k, layer);
}
