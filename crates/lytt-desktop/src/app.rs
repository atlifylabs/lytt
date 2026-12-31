//! The main window: its state, how it reacts to the engine, and the
//! commands the interface can issue.

use std::collections::HashMap;
use std::rc::Rc;

use async_channel::Receiver;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{ActiveTheme as _, VirtualListScrollHandle, WindowExt as _};
use gpui_kit::*;
use lytt_core::{
    DeviceStatus, Engine, Episode, EpisodeId, EpisodeState, Event, Feed, FeedId, NoticeKind, Phase,
    Playlist, PlaylistId, Settings, ToolsActivity, ToolsStatus, TransferState,
};

use crate::add::{AddDialog, DownloadQueued};
use crate::dialogs::confirm;
use crate::player::DesktopPlayer;
use crate::theme;

actions!(
    lytt,
    [
        AddLink,
        RefreshAll,
        ShowLatest,
        ShowPhone,
        ShowSettings,
        SendToPhone,
        TogglePlayback
    ]
);

pub fn bind_keys(cx: &mut App) {
    #[cfg(target_os = "macos")]
    let bindings = [
        KeyBinding::new("cmd-n", AddLink, Some("Lytt")),
        KeyBinding::new("cmd-r", RefreshAll, Some("Lytt")),
        KeyBinding::new("f5", RefreshAll, Some("Lytt")),
        KeyBinding::new("cmd-1", ShowLatest, Some("Lytt")),
        KeyBinding::new("cmd-2", ShowPhone, Some("Lytt")),
        KeyBinding::new("cmd-,", ShowSettings, Some("Lytt")),
        KeyBinding::new("cmd-enter", SendToPhone, Some("Lytt")),
        KeyBinding::new("space", TogglePlayback, Some("Lytt")),
    ];
    #[cfg(not(target_os = "macos"))]
    let bindings = [
        KeyBinding::new("ctrl-n", AddLink, Some("Lytt")),
        KeyBinding::new("ctrl-r", RefreshAll, Some("Lytt")),
        KeyBinding::new("f5", RefreshAll, Some("Lytt")),
        KeyBinding::new("ctrl-1", ShowLatest, Some("Lytt")),
        KeyBinding::new("ctrl-2", ShowPhone, Some("Lytt")),
        KeyBinding::new("ctrl-,", ShowSettings, Some("Lytt")),
        KeyBinding::new("ctrl-enter", SendToPhone, Some("Lytt")),
        KeyBinding::new("space", TogglePlayback, Some("Lytt")),
    ];
    cx.bind_keys(bindings);
}

pub const ROW_HEIGHT: f32 = 68.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Latest,
    /// Everything on the phone or on its way there.
    Phone,
    Playlist(PlaylistId),
    Feed(FeedId),
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKindFilter {
    All,
    Podcasts,
    Music,
}

impl MediaKindFilter {
    pub fn matches(self, episode: &Episode) -> bool {
        match self {
            MediaKindFilter::All => true,
            MediaKindFilter::Podcasts => episode.is_podcast_like(),
            MediaKindFilter::Music => !episode.is_podcast_like(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MediaKindFilter::All => "All",
            MediaKindFilter::Podcasts => "Podcasts",
            MediaKindFilter::Music => "Music",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackFilter {
    Any,
    Listened,
    InProgress,
    Unlistened,
}

impl PlaybackFilter {
    pub fn matches(self, episode: &Episode) -> bool {
        match self {
            PlaybackFilter::Any => true,
            PlaybackFilter::Listened => episode.on_device() && episode.listened,
            PlaybackFilter::InProgress => episode.on_device() && episode.in_progress(),
            PlaybackFilter::Unlistened => {
                episode.on_device() && !episode.listened && !episode.in_progress()
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ProgressInfo {
    pub phase: Phase,
    pub done: u64,
    pub total: Option<u64>,
}

pub struct Lytt {
    pub(crate) engine: Engine,
    pub(crate) feeds: Vec<Feed>,
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) selection: Selection,
    pub(crate) phone_kind: MediaKindFilter,
    pub(crate) phone_status: PlaybackFilter,
    pub(crate) episodes: Vec<Episode>,
    pub(crate) row_sizes: Rc<Vec<Size<Pixels>>>,
    pub(crate) list_scroll: VirtualListScrollHandle,
    pub(crate) progress: HashMap<EpisodeId, ProgressInfo>,
    pub(crate) device: DeviceStatus,
    pub(crate) transfer: TransferState,
    pub(crate) tools: ToolsStatus,
    pub(crate) tools_activity: ToolsActivity,
    pub(crate) refreshing: usize,
    pub(crate) settings: Settings,
    /// Downloaded episodes that are not on the phone yet.
    pub(crate) waiting_for_phone: usize,
    pub(crate) player: DesktopPlayer,
    pub(crate) pending_play: Option<EpisodeId>,
    add: Entity<AddDialog>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _events: Task<()>,
    _player_tick: Task<()>,
}

impl Lytt {
    pub fn new(
        engine: Engine,
        events: Receiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let add = cx.new(|cx| AddDialog::new(engine.clone(), window, cx));
        let subscriptions = vec![
            // A one-off download was queued: show where it went.
            cx.subscribe(&add, |this: &mut Self, _, _: &DownloadQueued, cx| {
                this.select(Selection::Phone, cx);
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                theme::apply(cx, this.settings.theme, Some(window));
            }),
        ];

        // Everything the engine reports arrives here, on the UI thread.
        let events_task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let handled =
                    this.update_in(cx, |this, window, cx| this.handle_event(event, window, cx));
                if handled.is_err() {
                    break;
                }
            }
        });

        // Refresh the bottom player bar smoothly while audio is active.
        let player_tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
                let keep_going = this.update_in(cx, |this, window, cx| {
                    if this.player.current.is_none() {
                        return;
                    }
                    let snap = this.player.snapshot();
                    if let Some(err) = snap.error {
                        this.player.stop();
                        window.push_notification(
                            Notification::new()
                                .message(err)
                                .with_type(NotificationType::Error),
                            cx,
                        );
                    } else if snap.finished {
                        this.play_next_in_list(cx);
                    }
                    cx.notify();
                });
                if keep_going.is_err() {
                    break;
                }
            }
        });

        let focus = cx.focus_handle();
        focus.focus(window, cx);

        let mut this = Lytt {
            settings: engine.settings(),
            device: engine.device_status(),
            transfer: engine.transfer_state(),
            tools: engine.tools_status(),
            tools_activity: ToolsActivity::Idle,
            waiting_for_phone: engine.pending_for_device().len(),
            feeds: engine.feeds(),
            playlists: engine.playlists(),
            engine,
            selection: Selection::Latest,
            phone_kind: MediaKindFilter::All,
            phone_status: PlaybackFilter::Any,
            episodes: Vec::new(),
            row_sizes: Rc::new(Vec::new()),
            list_scroll: VirtualListScrollHandle::new(),
            progress: HashMap::new(),
            refreshing: 0,
            player: DesktopPlayer::new(),
            pending_play: None,
            add,
            focus,
            _subscriptions: subscriptions,
            _events: events_task,
            _player_tick: player_tick,
        };
        this.reload_episodes();
        this
    }

    // ---- engine events --------------------------------------------------

    fn handle_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::FeedsChanged => {
                self.feeds = self.engine.feeds();
                // The selected feed may have been removed.
                if let Selection::Feed(id) = self.selection
                    && !self.feeds.iter().any(|f| f.id == id)
                {
                    self.selection = Selection::Latest;
                    self.reload_episodes();
                }
                self.count_waiting();
            }
            Event::PlaylistsChanged => {
                self.playlists = self.engine.playlists();
                if let Selection::Playlist(id) = self.selection {
                    if !self.playlists.iter().any(|p| p.id == id) {
                        self.selection = Selection::Latest;
                    }
                    self.reload_episodes();
                }
            }
            Event::Subscribed(id) => {
                self.feeds = self.engine.feeds();
                self.select(Selection::Feed(id), cx);
            }
            Event::EpisodesChanged => {
                self.reload_episodes();
                self.count_waiting();
            }
            Event::EpisodeChanged(id) => {
                let fresh = self.engine.episode(id);
                if fresh.as_ref().is_none_or(|e| !e.state.is_busy()) {
                    self.progress.remove(&id);
                }
                if self.pending_play == Some(id)
                    && let Some(ref ep) = fresh
                {
                    if let Some(path) = ep.local_path.clone().filter(|p| p.is_file()) {
                        self.pending_play = None;
                        self.player.play(ep, path);
                    } else if ep.state == EpisodeState::Failed {
                        self.pending_play = None;
                    }
                }
                match (self.episodes.iter().position(|e| e.id == id), fresh) {
                    (Some(index), Some(episode)) => self.episodes[index] = episode,
                    // Appeared or vanished: the list itself is out of date.
                    (Some(_), None) => self.reload_episodes(),
                    (None, _) if self.selection == Selection::Phone => self.reload_episodes(),
                    _ => {}
                }
                self.count_waiting();
            }
            Event::Progress {
                id,
                phase,
                done,
                total,
            } => {
                self.progress
                    .insert(id, ProgressInfo { phase, done, total });
            }
            Event::Refreshing(count) => self.refreshing = count,
            Event::Device(status) => self.device = status,
            Event::Transfer(state) => self.transfer = state,
            Event::Tools { status, activity } => {
                self.tools = status;
                self.tools_activity = activity.clone();
                // The Add dialog shows this while it waits on a first-time
                // tools download.
                self.add
                    .update(cx, |add, cx| add.tools_activity(activity, cx));
            }
            Event::Searched {
                request_id,
                hits,
                done,
            } => {
                self.add
                    .update(cx, |add, cx| add.searched(request_id, hits, done, cx));
            }
            Event::Resolved { request_id, result } => {
                self.add
                    .update(cx, |add, cx| add.resolved(request_id, result, cx));
            }
            Event::Notice { kind, message } => {
                let kind = match kind {
                    NoticeKind::Info => NotificationType::Info,
                    NoticeKind::Success => NotificationType::Success,
                    NoticeKind::Error => NotificationType::Error,
                };
                window.push_notification(Notification::new().message(message).with_type(kind), cx);
            }
        }
        cx.notify();
    }

    fn count_waiting(&mut self) {
        self.waiting_for_phone = self.engine.pending_for_device().len();
    }

    pub(crate) fn reload_episodes(&mut self) {
        self.episodes = match self.selection {
            Selection::Latest => self.engine.latest(200),
            Selection::Phone => self
                .engine
                .taken()
                .into_iter()
                .filter(|e| self.phone_kind.matches(e) && self.phone_status.matches(e))
                .collect(),
            Selection::Playlist(id) => self.engine.playlist_episodes(id),
            Selection::Feed(id) => self.engine.episodes_for_feed(id),
            Selection::Settings => Vec::new(),
        };
        if self.row_sizes.len() != self.episodes.len() {
            self.row_sizes = Rc::new(vec![size(px(100.), px(ROW_HEIGHT)); self.episodes.len()]);
        }
    }

    pub(crate) fn set_phone_kind(&mut self, kind: MediaKindFilter, cx: &mut Context<Self>) {
        if self.phone_kind != kind {
            self.phone_kind = kind;
            self.reload_episodes();
            cx.notify();
        }
    }

    pub(crate) fn toggle_phone_status(&mut self, status: PlaybackFilter, cx: &mut Context<Self>) {
        self.phone_status = if self.phone_status == status {
            PlaybackFilter::Any
        } else {
            status
        };
        self.reload_episodes();
        cx.notify();
    }

    pub(crate) fn selected_playlist(&self) -> Option<&Playlist> {
        match self.selection {
            Selection::Playlist(id) => self.playlists.iter().find(|p| p.id == id),
            _ => None,
        }
    }

    // ---- commands -------------------------------------------------------

    pub(crate) fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        AddDialog::open(&self.add, None, window, cx);
    }

    /// Jump straight to a screen at start-up (see `LYTT_START` in main.rs).
    pub fn start_at(&mut self, start: &str, window: &mut Window, cx: &mut Context<Self>) {
        match start {
            "phone" | "downloads" => self.select(Selection::Phone, cx),
            "settings" => self.select(Selection::Settings, cx),
            "feed" => {
                if let Some(feed) = self.feeds.first() {
                    self.select(Selection::Feed(feed.id), cx);
                }
            }
            "add" => self.open_add(window, cx),
            other => {
                if let Some(link) = other.strip_prefix("add=") {
                    AddDialog::open(&self.add, Some(link.to_string()), window, cx);
                }
            }
        }
    }

    pub(crate) fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if self.selection == selection {
            return;
        }
        // Leaving a feed clears its "new" markers: they have been seen.
        if let Selection::Feed(id) = self.selection {
            self.engine.mark_seen(id);
        }
        self.selection = selection;
        self.list_scroll = VirtualListScrollHandle::new();
        self.reload_episodes();
        cx.notify();
    }

    pub(crate) fn selected_feed(&self) -> Option<&Feed> {
        match self.selection {
            Selection::Feed(id) => self.feeds.iter().find(|f| f.id == id),
            _ => None,
        }
    }

    pub(crate) fn phone_connected(&self) -> bool {
        matches!(self.device, DeviceStatus::Connected(_))
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        match self.selection {
            Selection::Feed(id) => self.engine.refresh_feed(id),
            _ => self.engine.refresh_all(),
        }
        cx.notify();
    }

    /// Put the first few items in view that are not on the phone (or on
    /// their way) onto it. `None` takes them all.
    pub(crate) fn take(&mut self, how_many: Option<usize>, cx: &mut Context<Self>) {
        let wanted: Vec<EpisodeId> = self
            .episodes
            .iter()
            .filter(|e| e.state == EpisodeState::Available && !e.on_device())
            .take(how_many.unwrap_or(usize::MAX))
            .map(|e| e.id)
            .collect();
        for id in wanted {
            self.engine.download(id);
        }
        cx.notify();
    }

    /// How many items in view could still be put on the phone.
    pub(crate) fn takeable(&self) -> usize {
        self.episodes
            .iter()
            .filter(|e| e.state == EpisodeState::Available && !e.on_device())
            .count()
    }

    /// The cover of the show an episode belongs to, for mixed lists.
    pub(crate) fn cover_for(&self, episode: &Episode) -> Option<std::path::PathBuf> {
        let feed = self.feeds.iter().find(|f| Some(f.id) == episode.feed_id)?;
        feed.small_image_path().or_else(|| feed.image_path.clone())
    }

    pub(crate) fn update_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Settings),
    ) {
        let before = self.settings.theme;
        let mut wanted = self.settings.clone();
        change(&mut wanted);
        self.engine.update_settings(wanted);
        // The engine refuses folders it cannot create; show what it kept.
        self.settings = self.engine.settings();
        if self.settings.theme != before {
            theme::apply(cx, self.settings.theme, Some(window));
        }
        cx.notify();
    }

    fn pick_folder(
        &mut self,
        prompt: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, std::path::PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| then(this, folder, window, cx));
        })
        .detach();
    }

    pub(crate) fn choose_library_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder("Use this folder", window, cx, |this, folder, window, cx| {
            this.update_settings(window, cx, |settings| settings.library_dir = folder);
        });
    }

    pub(crate) fn copy_to_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder("Copy here", window, cx, |this, folder, _, _| {
            this.engine.export_to_folder(None, folder);
        });
    }

    /// Open the folder where audio is kept on this computer: the library
    /// when copies are kept, otherwise the outbox of things still to send.
    pub(crate) fn open_library_folder(&self, cx: &mut Context<Self>) {
        let folder = self.engine.work_dir();
        let _ = std::fs::create_dir_all(&folder);
        cx.open_with_system(&folder);
    }

    pub(crate) fn play_or_toggle_episode(
        &mut self,
        episode: &Episode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.player.is_current(episode.id) {
            self.player.toggle_pause();
            cx.notify();
            return;
        }
        if let Some(path) = episode.local_path.clone().filter(|p| p.is_file()) {
            self.pending_play = None;
            self.player.play(episode, path);
            cx.notify();
            return;
        }
        self.pending_play = Some(episode.id);
        self.engine.download(episode.id);
        window.push_notification(
            Notification::new()
                .message("Downloading to play on desktop…")
                .with_type(NotificationType::Info),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn play_next_in_list(&mut self, cx: &mut Context<Self>) {
        let Some(cur_id) = self.player.current.as_ref().map(|c| c.episode_id) else {
            return;
        };
        let Some(idx) = self.episodes.iter().position(|e| e.id == cur_id) else {
            return;
        };
        if let Some(next) = self.episodes[idx + 1..]
            .iter()
            .find(|e| e.local_path.as_ref().is_some_and(|p| p.is_file()))
            .cloned()
            && let Some(path) = next.local_path.clone()
        {
            self.player.play(&next, path);
            cx.notify();
        }
    }

    fn render_player_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use gpui_kit::assets::IconName;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};

        let cur = self.player.current.clone()?;
        let snap = self.player.snapshot();
        let theme = cx.theme();
        let pos_secs = snap.position_secs.max(0.0) as u32;
        let dur_secs = cur.duration_secs.unwrap_or(0);
        let ratio = if dur_secs > 0 {
            (snap.position_secs / dur_secs as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let speed_label = if (self.player.speed - 1.0).abs() < 0.01 {
            "1x".to_string()
        } else {
            format!("{:.2}x", self.player.speed)
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
                + "x"
        };
        let speed_label = speed_label.replace("xx", "x");

        let cover_box = div()
            .w(px(40.))
            .h(px(40.))
            .flex_none()
            .rounded(px(6.))
            .overflow_hidden()
            .bg(theme.secondary)
            .flex()
            .items_center()
            .justify_center()
            .child(match cur.image_path.filter(|p| p.is_file()) {
                Some(path) => img(path)
                    .w(px(40.))
                    .h(px(40.))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => Icon::new(IconName::Headphones)
                    .size_4()
                    .text_color(theme.muted_foreground)
                    .into_any_element(),
            });

        let bar = h_flex()
            .h(px(68.))
            .w_full()
            .flex_none()
            .px_6()
            .gap_5()
            .items_center()
            .bg(theme.popover)
            .border_t_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .w(px(280.))
                    .min_w_0()
                    .gap_3()
                    .items_center()
                    .child(cover_box)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(cur.title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(cur.subtitle),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("player-back10")
                                    .ghost()
                                    .xsmall()
                                    .label("-10s")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.player.seek_by(-10);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("player-toggle")
                                    .primary()
                                    .small()
                                    .rounded_full()
                                    .label(if snap.is_playing { "Pause" } else { "Play" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.player.toggle_pause();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("player-fwd10")
                                    .ghost()
                                    .xsmall()
                                    .label("+10s")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.player.seek_by(10);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("player-next")
                                    .ghost()
                                    .xsmall()
                                    .label("Next")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_next_in_list(cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .max_w(px(460.))
                            .gap_2p5()
                            .items_center()
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT_FAMILY)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(crate::format::clock(pos_secs)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(theme.secondary)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(ratio))
                                            .rounded_full()
                                            .bg(theme.foreground),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT_FAMILY)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(if dur_secs > 0 {
                                        crate::format::clock(dur_secs)
                                    } else {
                                        "--:--".to_string()
                                    }),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("player-speed")
                            .ghost()
                            .xsmall()
                            .label(speed_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.player.cycle_speed();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("player-stop")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::X))
                            .tooltip("Stop playback")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.player.stop();
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element();

        Some(bar)
    }

    pub(crate) fn confirm_unsubscribe(
        &mut self,
        id: FeedId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(feed) = self.feeds.iter().find(|f| f.id == id) else {
            return;
        };
        let note = if feed.downloaded_count > 0 {
            "Episodes that are already on the Kompakt stay there, and stay listed."
        } else {
            "You can subscribe again at any time."
        };
        let engine = self.engine.clone();
        confirm(
            window,
            cx,
            "Unsubscribe?",
            feed.title.clone(),
            note,
            "Unsubscribe",
            move |_, _| engine.remove_feed(id),
        );
    }
}

impl Render for Lytt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keyboard shortcuts need the focus to be somewhere inside the view.
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let theme = cx.theme();
        let (background, foreground) = (theme.background, theme.foreground);
        div()
            .id("lytt")
            .key_context("Lytt")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &AddLink, window, cx| this.open_add(window, cx)))
            .on_action(cx.listener(|this, _: &RefreshAll, _, cx| {
                this.engine.refresh_all();
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &ShowLatest, _, cx| this.select(Selection::Latest, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowPhone, _, cx| this.select(Selection::Phone, cx)))
            .on_action(
                cx.listener(|this, _: &ShowSettings, _, cx| this.select(Selection::Settings, cx)),
            )
            .on_action(cx.listener(|this, _: &SendToPhone, _, _| this.engine.send_to_device(None)))
            .on_action(cx.listener(|this, _: &TogglePlayback, _, cx| {
                this.player.toggle_pause();
                cx.notify();
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .child(self.render_title_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_sidebar(cx))
                    .child(self.render_content(window, cx)),
            )
            .children(self.render_player_bar(cx))
    }
}
