//! The main window: its state, how it reacts to the engine, and the
//! commands the interface can issue.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use async_channel::Receiver;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{ActiveTheme as _, VirtualListScrollHandle, WindowExt as _};
use gpui_kit::*;
use lytt_core::{
    DeviceStatus, Engine, Episode, EpisodeId, EpisodeState, Event, Feed, FeedId, NoticeKind, Phase,
    Playlist, PlaylistId, Settings, ToolsActivity, ToolsStatus,
};
use lytt_sync::{LyttSyncNode, PairedPeer, SyncStatus};

use crate::add::{AddDialog, DownloadQueued};
use crate::dialogs::confirm;
use crate::iroh_peer;
use crate::theme;
use crate::{catalog::Catalog, library::Filter, player::Player};
use gpui_kit::component::{
    input::{InputEvent, InputState},
    slider::{SliderEvent, SliderState},
};

actions!(
    lytt,
    [AddLink, RefreshAll, ShowLatest, ShowPhone, ShowSettings,]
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
    ];
    #[cfg(not(target_os = "macos"))]
    let bindings = [
        KeyBinding::new("ctrl-n", AddLink, Some("Lytt")),
        KeyBinding::new("ctrl-r", RefreshAll, Some("Lytt")),
        KeyBinding::new("f5", RefreshAll, Some("Lytt")),
        KeyBinding::new("ctrl-1", ShowLatest, Some("Lytt")),
        KeyBinding::new("ctrl-2", ShowPhone, Some("Lytt")),
        KeyBinding::new("ctrl-,", ShowSettings, Some("Lytt")),
    ];
    cx.bind_keys(bindings);
}

pub const ROW_HEIGHT: f32 = 68.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Library,
    Queue,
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
    pub(crate) player: Player,
    pub(crate) filter: Filter,
    pub(crate) query: String,
    pub(crate) search: Entity<InputState>,
    pub(crate) seek: Entity<SliderState>,
    pub(crate) volume: Entity<SliderState>,
    pub(crate) imports: bool,
    pub(crate) downloading: std::collections::HashSet<EpisodeId>,
    pub(crate) audio_panel: Entity<atlify_gpui::home::HomePanel>,
    dragging: bool,
    _player_tick: Task<()>,
    pub(crate) home_panel: Entity<atlify_gpui::home::HomePanel>,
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
    pub(crate) tools: ToolsStatus,
    pub(crate) tools_activity: ToolsActivity,
    pub(crate) refreshing: usize,
    pub(crate) settings: Settings,
    /// Downloaded episodes that are not on the phone yet.
    pub(crate) download_counts: (usize, usize),
    pub(crate) sync_node: LyttSyncNode,
    pub(crate) sync_rt: Arc<tokio::runtime::Runtime>,
    pub(crate) data_dir: PathBuf,
    pub(crate) updater: Entity<atlify_updater::Updater>,
    pub(crate) sync_status: SyncStatus,
    pub(crate) paired_peers: Vec<PairedPeer>,
    pub(crate) pairing_qr_path: Option<PathBuf>,
    pub(crate) pairing_ticket: Option<String>,
    pub(crate) pairing_expires_at_ms: u64,
    pub(crate) copied_key: Option<&'static str>,
    add: Entity<AddDialog>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _events: Task<()>,
    _sync_tick: Task<()>,
}

fn apply_home_positions(engine: &Engine, home: &atlify_heim::Home) -> anyhow::Result<()> {
    if !home.enabled() {
        return Ok(());
    }
    let edits = lytt_sync::heim::cached_positions(home, engine.playback_paths()?)?;
    let states = edits
        .into_iter()
        .map(|(path, p)| {
            (
                path,
                lytt_core::PlaybackCheckpoint {
                    position_ms: p.position_ms,
                    listened: p.listened,
                    last_played_at: p.last_played_at,
                    modified_at: p.modified_at,
                },
            )
        })
        .collect();
    engine.import_checkpoints(&states)
}

impl Lytt {
    pub fn new(
        engine: Engine,
        events: Receiver<Event>,
        sync_node: LyttSyncNode,
        sync_rt: Arc<tokio::runtime::Runtime>,
        data_dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let add = cx.new(|cx| AddDialog::new(engine.clone(), window, cx));
        let updater = atlify_updater::build_updater(&crate::update_config(), data_dir.clone(), cx);
        let catalog = Catalog::new(
            engine.clone(),
            &data_dir,
            sync_node.clone(),
            sync_rt.clone(),
        );
        catalog.follow_library();
        let player = Player::new(catalog.clone());
        let progress = atlify_heim::Home::new(&data_dir, atlify_heim::App::Lytt);
        let audio_engine = engine.clone();
        let audio_panel = cx.new(|cx| {
            atlify_gpui::home::HomePanel::new(
                catalog.home.clone(),
                "Back up all downloaded and imported tracks to Heim. Other approved devices can play them or keep a copy. Uses home storage.",
                move || {
                    let report = catalog.sync()?;
                    // A progress failure must leave audio available.
                    if report.received > 0 && apply_home_positions(&audio_engine, &progress).is_err() {
                        log::warn!("New bookmarks will be retried on the next progress sync");
                    }
                    Ok(report)
                },
                cx,
            )
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search your library"));
        let seek = cx.new(|_| SliderState::new().max(10000.).step(1.));
        let volume = cx.new(|_| {
            SliderState::new()
                .max(100.)
                .step(1.)
                .default_value(player.volume * 100.)
        });
        let subscriptions = vec![
            cx.subscribe(&search, |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = input.read(cx).value().trim().to_lowercase();
                    this.list_scroll = VirtualListScrollHandle::new();
                    this.reload_episodes();
                    cx.notify();
                }
            }),
            cx.subscribe(
                &seek,
                |this: &mut Self, _, event: &SliderEvent, cx| match event {
                    SliderEvent::Change(_) => this.dragging = true,
                    SliderEvent::Release(v) => {
                        this.dragging = false;
                        let total = this.player.view.total;
                        if total > 0 {
                            this.player.seek(
                                (total * v.start() as u64 / 10000).min(total.saturating_sub(100)),
                            );
                        }
                        cx.notify();
                    }
                },
            ),
            cx.subscribe(&volume, |this: &mut Self, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(v) = event {
                    this.player.set_volume(v.start() / 100.);
                    cx.notify();
                } else {
                    this.player.save_volume()
                }
            }),
            cx.observe(&updater, |_, _, cx| cx.notify()),
            // A one-off download was queued: show where it went.
            cx.subscribe(&add, |this: &mut Self, _, _: &DownloadQueued, cx| {
                this.select(Selection::Library, cx);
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

        // Poll Iroh P2P connection status & QR expiry smoothly once per second.
        let sync_tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let keep_going = this.update_in(cx, |this, window, cx| {
                    let prev_peers = this.paired_peers.len();
                    let next_status = this.sync_node.status();
                    let next_peers = this.sync_node.list_paired_peers();
                    let changed =
                        next_status != this.sync_status || next_peers != this.paired_peers;
                    this.sync_status = next_status;
                    this.paired_peers = next_peers;

                    if this.pairing_ticket.is_some() {
                        let expired = atlify_identity::now_epoch_ms() >= this.pairing_expires_at_ms;
                        let paired_now = this.paired_peers.len() > prev_peers
                            || !this.sync_status.pairing_active;
                        if paired_now || expired {
                            this.pairing_ticket = None;
                            this.pairing_qr_path = None;
                            this.pairing_expires_at_ms = 0;
                            if this.paired_peers.len() > prev_peers {
                                window.push_notification(
                                    Notification::new()
                                        .message("Phone paired over Iroh P2P")
                                        .with_type(NotificationType::Success),
                                    cx,
                                );
                            }
                            cx.notify();
                            return;
                        }
                        cx.notify();
                        return;
                    }
                    if changed {
                        cx.notify();
                    }
                });
                if keep_going.is_err() {
                    break;
                }
            }
        });

        let player_tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| {
                        let id = this.player.id();
                        if this.player.tick()
                            || (id.is_none() && this.seek.read(cx).value().start() > 0.)
                        {
                            if !this.dragging {
                                let v = &this.player.view;
                                let pct =
                                    (v.pos as f32 * 10000. / v.total.max(1) as f32).min(10000.);
                                this.seek
                                    .update(cx, |slider, cx| slider.set_value(pct, window, cx));
                            }
                            if id != this.player.id() {
                                this.reload_episodes();
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);

        let sync_status = sync_node.status();
        let paired_peers = sync_node.list_paired_peers();

        let home = atlify_heim::Home::new(&data_dir, atlify_heim::App::Lytt);
        let checkpoints = engine.clone();
        let runtime = sync_rt.clone();
        let home_panel = cx.new(|cx| {
            atlify_gpui::home::HomePanel::new(
                home.clone(),
                "Resume phone playback for shared tracks and matching media paths. This permission covers progress only.",
                move || {
                    let (report, _) = runtime.block_on(lytt_sync::heim::sync(&home, &Default::default(), false))?;
                    apply_home_positions(&checkpoints, &home)?;
                    Ok(report)
                },
                cx,
            )
        });
        let mut this = Lytt {
            home_panel,
            audio_panel,
            player,
            search,
            seek,
            volume,
            filter: Filter::All,
            query: String::new(),
            dragging: false,
            imports: false,
            downloading: Default::default(),
            _player_tick: player_tick,
            settings: engine.settings(),
            device: engine.device_status(),
            tools: engine.tools_status(),
            tools_activity: ToolsActivity::Idle,
            download_counts: engine.library_store().download_counts().unwrap_or_default(),
            feeds: engine.feeds(),
            playlists: engine.playlists(),
            engine,
            selection: Selection::Library,
            phone_kind: MediaKindFilter::All,
            phone_status: PlaybackFilter::Any,
            episodes: Vec::new(),
            row_sizes: Rc::new(Vec::new()),
            list_scroll: VirtualListScrollHandle::new(),
            progress: HashMap::new(),
            refreshing: 0,
            sync_node,
            sync_rt,
            data_dir,
            updater,
            sync_status,
            paired_peers,
            pairing_qr_path: None,
            pairing_ticket: None,
            pairing_expires_at_ms: 0,
            copied_key: None,
            add,
            focus,
            _subscriptions: subscriptions,
            _events: events_task,
            _sync_tick: sync_tick,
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
                match (self.episodes.iter().position(|e| e.id == id), fresh) {
                    (Some(index), Some(episode)) => self.episodes[index] = episode,
                    // Appeared or vanished: the list itself is out of date.
                    (Some(_), None) => self.reload_episodes(),
                    (None, _)
                        if matches!(
                            self.selection,
                            Selection::Phone | Selection::Library | Selection::Queue
                        ) =>
                    {
                        self.reload_episodes()
                    }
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
            Event::Transfer(_) => {}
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
        self.download_counts = self
            .engine
            .library_store()
            .download_counts()
            .unwrap_or_default();
    }

    pub(crate) fn reload_episodes(&mut self) {
        self.episodes = match self.selection {
            Selection::Library | Selection::Queue => self.library_items(),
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
            "queue" => self.select(Selection::Queue, cx),
            "discover" => self.select(Selection::Latest, cx),
            "feed" => {
                if let Some(feed) = self.feeds.first() {
                    self.select(Selection::Feed(feed.id), cx);
                }
            }
            "playlist" => {
                if let Some(playlist) = self.playlists.first() {
                    self.select(Selection::Playlist(playlist.id), cx);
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
            .filter(|e| {
                e.state == EpisodeState::Available
                    && !e.on_device()
                    && e.local_path.is_none()
                    && !e.library.stored
            })
            .take(how_many.unwrap_or(usize::MAX))
            .map(|e| e.id)
            .collect();
        for id in wanted {
            self.engine.download(id);
        }
        cx.notify();
    }

    /// How many items in view can be downloaded.
    pub(crate) fn takeable(&self) -> usize {
        self.episodes
            .iter()
            .filter(|e| {
                e.state == EpisodeState::Available
                    && !e.on_device()
                    && e.local_path.is_none()
                    && !e.library.stored
            })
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

    pub(crate) fn open_library_folder(&self, cx: &mut Context<Self>) {
        let folder = self.engine.work_dir();
        let _ = std::fs::create_dir_all(&folder);
        cx.open_with_system(&folder);
    }

    pub(crate) fn start_pairing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selection = Selection::Settings;
        match self.sync_node.begin_pairing(180) {
            Ok(session) => match iroh_peer::render_qr_png(&session.ticket, &self.data_dir) {
                Ok(path) => {
                    self.pairing_ticket = Some(session.ticket);
                    self.pairing_qr_path = Some(path);
                    self.pairing_expires_at_ms = session.expires_at_ms;
                    self.sync_status = self.sync_node.status();
                }
                Err(err) => {
                    window.push_notification(
                        Notification::new()
                            .message(format!("Could not render pairing QR: {err}"))
                            .with_type(NotificationType::Error),
                        cx,
                    );
                }
            },
            Err(err) => {
                window.push_notification(
                    Notification::new()
                        .message(format!("Could not start pairing: {err}"))
                        .with_type(NotificationType::Error),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub(crate) fn cancel_pairing(&mut self, cx: &mut Context<Self>) {
        self.sync_node.cancel_pairing();
        self.pairing_ticket = None;
        self.pairing_qr_path = None;
        self.pairing_expires_at_ms = 0;
        self.sync_status = self.sync_node.status();
        cx.notify();
    }

    pub(crate) fn pair_with_pasted_ticket(
        &mut self,
        ticket: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let node = self.sync_node.clone();
        let rt = Arc::clone(&self.sync_rt);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { rt.block_on(node.pair_with_ticket(&ticket)) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(_) => {
                        this.paired_peers = this.sync_node.list_paired_peers();
                        this.sync_status = this.sync_node.status();
                        window.push_notification(
                            Notification::new()
                                .message("Phone paired")
                                .with_type(NotificationType::Success),
                            cx,
                        );
                    }
                    Err(err) => {
                        window.push_notification(
                            Notification::new()
                                .message(format!("Pairing failed: {err}"))
                                .with_type(NotificationType::Error),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn revoke_peer(
        &mut self,
        endpoint_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sync_node.revoke_peer(&endpoint_id) {
            self.paired_peers = self.sync_node.list_paired_peers();
            self.sync_status = self.sync_node.status();
            window.push_notification(
                Notification::new()
                    .message("Device unlinked")
                    .with_type(NotificationType::Info),
                cx,
            );
            cx.notify();
        }
    }

    pub(crate) fn toggle_direct_only(
        &mut self,
        direct_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = std::fs::write(
            self.data_dir.join("iroh").join("direct_only"),
            if direct_only { "1" } else { "0" },
        );
        let node = self.sync_node.clone();
        let rt = Arc::clone(&self.sync_rt);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { rt.block_on(node.set_direct_only(direct_only)) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(st) => this.sync_status = st,
                    Err(err) => {
                        window.push_notification(
                            Notification::new()
                                .message(format!("Could not update relay mode: {err}"))
                                .with_type(NotificationType::Error),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn copy_with_feedback(
        &mut self,
        key: &'static str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied_key = Some(key);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1600))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_key == Some(key) {
                    this.copied_key = None;
                    cx.notify();
                }
            });
        })
        .detach();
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
            "Episodes that are already on the phone stay there, and stay listed."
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
        #[cfg(windows)]
        atlify_gpui::apply_window_icon(window, cx.theme().is_dark());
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
                cx.listener(|this, _: &ShowLatest, _, cx| this.select(Selection::Library, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowPhone, _, cx| this.select(Selection::Phone, cx)))
            .on_action(
                cx.listener(|this, _: &ShowSettings, _, cx| this.select(Selection::Settings, cx)),
            )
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
            .child(self.now_playing(cx))
    }
}
