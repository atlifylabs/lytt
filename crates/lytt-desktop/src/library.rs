//! The library is the listening surface. Discovery is a separate desktop view.
use crate::{
    app::{Lytt, ROW_HEIGHT, Selection},
    icons::{LyttIcon as I, icon},
    row::Picture,
};
use atlify_heim::files::Source;
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    notification::{Notification, NotificationType},
    slider::Slider,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lytt_core::{Episode, EpisodeId};
use rand::seq::SliceRandom;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Filter {
    All,
    Offline,
    Liked,
    Recent,
    InProgress,
}

pub(crate) fn time(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds < 3600 {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}

impl Lytt {
    pub fn library_items(&self) -> Vec<Episode> {
        let mut rows = self.engine.library_store().library().unwrap_or_default();
        use lytt_core::library::artist_key;
        match self.selection {
            Selection::Artists => {
                let mut artists = std::collections::BTreeMap::new();
                for e in rows {
                    let key = artist_key(e.by());
                    if !key.is_empty() {
                        artists.entry(key).or_insert(e);
                    }
                }
                return artists.into_values().collect();
            }
            Selection::Artist(id) => {
                let Some(artist) = self.engine.episode(id).map(|e| artist_key(e.by())) else {
                    return Vec::new();
                };
                rows.retain(|e| !artist.is_empty() && artist_key(e.by()) == artist);
            }
            _ => {}
        }
        let played = |e: &Episode| e.library.played_ms.max(e.library.phone_update_ms);
        rows.retain(|e| {
            if self
                .selection
                .category()
                .is_some_and(|kind| e.audio_category() != kind)
            {
                return false;
            }
            match self.filter {
                Filter::All => true,
                Filter::Liked => e.library.liked,
                Filter::Offline => e.local_path.as_ref().is_some_and(|p| p.is_file()),
                Filter::Recent => played(e) > 0,
                Filter::InProgress => e.resume_ms() > 0,
            }
        });
        if self.filter == Filter::Recent {
            rows.sort_by_key(|e| std::cmp::Reverse(played(e)));
        }
        rows
    }

    fn import_audio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import audio".into()),
        });
        let engine = self.engine.clone();
        self.imports = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let paths = paths
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .unwrap_or_default();
            let total = paths.len();
            let count = cx
                .background_executor()
                .spawn(async move {
                    let root = engine.settings().library_dir;
                    paths
                        .iter()
                        .filter_map(|path| engine.library_store().import_track(&root, path).ok())
                        .inspect(|id| {
                            let _ = engine.library_store().cache_cover(engine.data_dir(), *id);
                        })
                        .count()
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.imports = false;
                if total > 0 {
                    this.filter = Filter::All;
                    this.reload_episodes();
                    let (title, kind) = if total == count {
                        (
                            format!("Added to Library · {count}"),
                            NotificationType::Success,
                        )
                    } else {
                        (
                            format!("Added {count} of {total}. Check file formats and free space."),
                            NotificationType::Warning,
                        )
                    };
                    window
                        .push_notification(Notification::new().message(title).with_type(kind), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn save_offline(&mut self, e: Episode, window: &mut Window, cx: &mut Context<Self>) {
        self.start_download(e, None, window, cx);
    }

    pub(crate) fn start_download(
        &mut self,
        e: Episode,
        automatic_revision: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = e.id;
        if self.downloading.contains_key(&id) {
            return;
        }
        let progress = Arc::new(AtomicUsize::new(0));
        self.downloading.insert(id, progress.clone());
        cx.notify();
        let catalog = self.player.catalog.clone();
        let node = self.sync_node.clone();
        cx.spawn_in(window, async move |this, cx| {
            let success = cx.background_executor().spawn(async move {
                // A settings change on either player invalidates pending automatic work.
                if let Some(revision) = automatic_revision
                    && !node.storage_plan(false).is_ok_and(|p| p.automatic && p.revision == revision)
                {
                    return true;
                }
                catalog.download(&e, |pct| progress.store(pct, Ordering::Relaxed)).is_ok()
            }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.downloading.remove(&id);
                if !success {
                    this.storage.retry = Some(std::time::Instant::now());
                    let note = Notification::new()
                        .message("Couldn’t save the track. Check the source and free space, then try again.")
                        .with_type(NotificationType::Error);
                    window.push_notification(note, cx);
                }
                cx.notify();
            });
        }).detach();
    }

    pub(crate) fn play_list(
        &mut self,
        start: Option<EpisodeId>,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<_> = self
            .episodes
            .iter()
            .filter(|e| e.local_path.is_some() || e.on_device() || e.library.stored)
            .map(|e| e.id)
            .collect();
        let shuffle = shuffle || (start.is_some() && self.player.shuffle);
        let mut candidates = ids.clone();
        if shuffle && start.is_none() {
            candidates.shuffle(&mut rand::rng())
        }
        let first = start.or_else(|| {
            candidates.iter().copied().find(|id| {
                self.engine
                    .episode(*id)
                    .is_some_and(|e| self.player.catalog.availability(&e).preferred().is_some())
            })
        });
        if let Some(id) = first {
            let name = match self.selection {
                Selection::Music => "Music",
                Selection::Artist(_) => self.episodes.first().map_or("Artist", |e| e.by()),
                Selection::Podcasts => "Podcasts",
                Selection::Audiobooks => "Audiobooks",
                Selection::Playlist(pid) => self
                    .playlists
                    .iter()
                    .find(|p| p.id == pid)
                    .map_or("Playlist", |p| p.name.as_str()),
                Selection::Feed(_) => self
                    .selected_feed()
                    .map_or("Discover", |f| f.title.as_str()),
                Selection::Latest => "Discover",
                _ => "Library",
            };
            let name = name.to_owned();
            self.player.replace(ids, id, shuffle, &name);
            self.panel.play_started();
        }
        cx.notify()
    }
    pub fn play_all(&self, shuffle: bool, cx: &Context<Self>) -> AnyElement {
        let btn = if shuffle {
            Button::new("shuffle-list")
                .cursor_pointer()
                .ghost()
                .icon(icon(I::Shuffle))
                .tooltip("Shuffle and play")
        } else {
            Button::new("play-list")
                .cursor_pointer()
                .primary()
                .icon(icon(I::Play))
                .label("Play")
        };
        btn.small()
            .disabled(self.episodes.is_empty())
            .on_click(cx.listener(move |this, _, _, cx| this.play_list(None, shuffle, cx)))
            .into_any_element()
    }
    pub fn play_button(&self, e: &Episode, cx: &Context<Self>) -> AnyElement {
        let id = e.id;
        let current = self.player.id() == Some(id);
        let pause = current && !self.player.view.paused && !self.player.view.error;
        let ready = current || self.player.catalog.availability(e).preferred().is_some();
        let title = if !ready {
            "Reconnect the source to play"
        } else if pause {
            "Pause"
        } else {
            "Play"
        };
        let button = Button::new(("play-track", id as u64))
            .cursor_pointer()
            .small()
            .icon(icon(if pause { I::Pause } else { I::Play }))
            .tooltip(title);
        let button = (if current {
            button.primary()
        } else {
            button.ghost()
        })
        .disabled(!ready)
        .on_click(cx.listener(move |this, _, _, cx| {
            if current {
                this.player.toggle();
                cx.notify()
            } else {
                this.play_list(Some(id), false, cx)
            }
        }));
        div()
            .when(!pause, |d| {
                d.opacity(0.).group_hover("play-row", |d| d.opacity(1.))
            })
            .when(ready, |d| d.cursor_pointer())
            .child(button)
            .into_any_element()
    }
    pub fn library_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.selection == Selection::Artists {
            let count = crate::format::count(self.episodes.len(), "artist", "artists");
            let mut page =
                v_flex()
                    .size_full()
                    .child(self.plain_header("Artists", count, vec![], cx));
            if self.episodes.is_empty() {
                page = page.child(self.empty_note(
                    I::Music,
                    "Artists appear here when you add tracks to your library.",
                    cx,
                ));
            } else {
                page = page.child(self.episode_list(cx));
            }
            return page.into_any_element();
        }
        let mut actions = vec![];
        if !matches!(self.selection, Selection::Artist(_)) {
            actions.push(
                Button::new("import")
                    .cursor_pointer()
                    .small()
                    .ghost()
                    .disabled(self.imports)
                    .icon(icon(I::FolderOpen))
                    .label(if self.imports {
                        "Importing…"
                    } else {
                        "Import files"
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.import_audio(window, cx)))
                    .into_any_element(),
            );
        }
        if !self.episodes.is_empty() {
            actions.push(self.play_all(true, cx));
            actions.push(self.play_all(false, cx));
        }
        let artist = match self.selection {
            Selection::Artist(id) => self.engine.episode(id).map(|e| e.by().to_string()),
            _ => None,
        };
        let title = match self.selection {
            Selection::Artist(_) => artist.as_deref().unwrap_or("Artist"),
            Selection::Audiobooks => "Audiobooks",
            Selection::Podcasts => "Podcasts",
            _ => "Music",
        };
        let subtitle = if self.episodes.is_empty() {
            "Across your devices".into()
        } else {
            let secs: u64 = self
                .episodes
                .iter()
                .filter_map(|e| e.duration_secs.map(u64::from))
                .sum();
            let mut s = crate::format::count(self.episodes.len(), "track", "tracks");
            if secs >= 60 {
                s.push_str(&format!("  ·  {} min", secs / 60))
            }
            s
        };
        let mut page =
            v_flex()
                .size_full()
                .child(self.plain_header(title.to_owned(), subtitle, actions, cx));
        let mut filters = h_flex().px_5().py_2().gap_1();
        for (name, filter) in [
            ("All", Filter::All),
            ("Offline", Filter::Offline),
            ("Liked", Filter::Liked),
            ("Recent", Filter::Recent),
            ("In progress", Filter::InProgress),
        ] {
            if filter == Filter::InProgress && self.selection == Selection::Music {
                continue;
            }
            let btn = Button::new(name).cursor_pointer().small().label(name);
            filters = filters.child(
                (if self.filter == filter {
                    btn.primary()
                } else {
                    btn.ghost()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.filter = filter;
                    this.list_scroll = gpui_kit::component::VirtualListScrollHandle::new();
                    this.reload_episodes();
                    cx.notify()
                })),
            );
        }
        page = page.child(filters);
        if self.episodes.is_empty() {
            let hint = if self.filter != Filter::All {
                "No matching tracks. Try All."
            } else {
                "Import audio files from this computer, connect your player, or download a track from Discover."
            };
            page = page.child(self.empty_note(I::Headphones, hint, cx));
        } else {
            page = page.child(self.episode_list(cx));
        }
        page.into_any_element()
    }

    pub fn track_row(&self, e: &Episode, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let id = e.id;
        let key = id as u64;
        let active = self.player.id() == Some(id);
        let availability = self.player.catalog.availability(e);
        let (symbol, source) = match availability.preferred() {
            Some(Source::Local) if e.library.stored => (I::Computer, "Here + Heim"),
            Some(Source::Local) if e.on_device() => (I::Computer, "Here + phone"),
            Some(Source::Local) => (I::Computer, "On this device"),
            Some(Source::Peer) => (I::Smartphone, "From phone"),
            Some(Source::Home) => (I::Home, "From Heim"),
            None if e.library.stored => (I::Home, "Heim offline"),
            None if e.on_device() => (I::Smartphone, "Phone offline"),
            None => (I::CircleAlert, "Missing file"),
        };
        let progress = self.downloading.get(&id).map(|p| p.load(Ordering::Relaxed));
        let busy = progress.is_some();
        let duration = e
            .duration_secs
            .map(|v| time(v as u64 * 1000))
            .unwrap_or_default();
        let by = if e.by().is_empty() {
            "Unknown artist"
        } else {
            e.by()
        };
        let line = if e.resume_ms() > 0 && !active {
            format!("{}  ·  Resume at {}", by, time(e.resume_ms()))
        } else {
            by.to_string()
        };
        let right = h_flex()
            .flex_none()
            .gap_1()
            .when_some(progress, |row, percent| {
                row.child(
                    h_flex()
                        .w(px(116.))
                        .gap_1p5()
                        .text_xs()
                        .child(
                            Progress::new(("save-progress", key))
                                .w(px(70.))
                                .small()
                                .value(percent as f32),
                        )
                        .child(format!("{percent}%")),
                )
            })
            .when(e.library.liked, |row| {
                row.child(icon(I::Liked).size_3p5().text_color(t.muted_foreground))
            })
            .when(!busy, |r| {
                r.child(
                    h_flex()
                        .id(("source", key))
                        .w_6()
                        .justify_center()
                        .text_color(t.muted_foreground)
                        .child(icon(symbol).size_4())
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(source).build(window, cx)
                        }),
                )
            })
            .child(
                div()
                    .w(px(48.))
                    .text_right()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(duration),
            )
            .child(self.track_button(id, false, cx));
        h_flex()
            .id(("track", key))
            .group("play-row")
            .h(px(ROW_HEIGHT))
            .w_full()
            .px_5()
            .gap_2()
            .when(active, |row| row.bg(t.list_active))
            .hover(|s| s.bg(t.list_hover))
            .child(self.play_button(e, cx))
            .child(
                div()
                    .id(("track-art", key))
                    .cursor_pointer()
                    .children(self.row_picture(e, Picture::Square, cx))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Track details").build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(track) = this.engine.episode(id) {
                            this.details(track, w, cx);
                        }
                    })),
            )
            .child(
                v_flex()
                    .id(("title", key))
                    .gap_0p5()
                    .ml_1()
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(e.title.clone()),
                    )
                    .child(
                        div()
                            .id(("by", key))
                            .text_xs()
                            .truncate()
                            .text_color(t.muted_foreground)
                            .child(line)
                            .when(!lytt_core::library::artist_key(e.by()).is_empty(), |row| {
                                row.hover(|s| s.underline()).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.select(Selection::Artist(id), cx);
                                    },
                                ))
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if active {
                            this.player.toggle();
                            cx.notify()
                        } else if availability.preferred().is_some() {
                            this.play_list(Some(id), false, cx)
                        }
                    })),
            )
            .child(right)
            .context_menu(self.track_menu(id, false, cx))
            .into_any_element()
    }

    pub fn now_playing(&self, cx: &Context<Self>) -> AnyElement {
        let remote = self.player.remote.is_some();
        let offer = remote.then(|| {
            Button::new("take")
                .cursor_pointer()
                .ghost()
                .small()
                .icon(crate::icons::icon(I::Smartphone))
                .label(if self.player.view.paused {
                    "Paused on phone"
                } else {
                    "Playing on phone"
                })
                .disabled(
                    self.handoff.taking
                        || self.player.settled_sequence().is_none()
                        || self.player.current.as_ref().is_none_or(|track| {
                            self.player
                                .catalog
                                .availability(track)
                                .preferred()
                                .is_none()
                        }),
                )
                .tooltip("Move playback from phone to this computer")
                .on_click(cx.listener(|this, _, w, cx| this.take_from_phone(w, cx)))
                .into_any_element()
        });
        let t = cx.theme();
        let current = self.player.current.as_ref();
        let view = &self.player.view;
        let pause = current.is_some() && !view.paused && !view.error;
        let ready = current.is_some() || !self.player.queue.is_empty();
        let status = if view.error {
            "Playback stopped · Retry"
        } else if current.is_none() {
            "Choose a track"
        } else if view.paused {
            "Paused"
        } else if view.buffering {
            "Loading…"
        } else {
            match view.source {
                Some(Source::Home) => "Streaming from Heim",
                Some(Source::Peer) => "Streaming from phone",
                _ => "Playing offline",
            }
        };
        let title = current
            .map(|e| e.title.clone())
            .unwrap_or_else(|| "Lytt".to_string());
        let repeat = Button::new("repeat")
            .cursor_pointer()
            .small()
            .icon(icon(I::Repeat))
            .when(self.player.repeat == 2, |btn| btn.label("1"))
            .tooltip(match self.player.repeat {
                1 => "Repeat one track",
                2 => "Turn off repeat",
                _ => "Repeat queue",
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.player.cycle_repeat();
                cx.notify()
            }));
        let skip = |forward: bool| {
            let (id, glyph, tip) = if forward {
                ("forward-ten", I::ForwardTen, "Forward 10 seconds · →")
            } else {
                ("back-ten", I::RewindTen, "Back 10 seconds · ←")
            };
            Button::new(id)
                .cursor_pointer()
                .ghost()
                .icon(icon(glyph).size_5())
                .tooltip(tip)
                .disabled(current.is_none() || view.total == 0 || view.error)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.player.skip_ten(forward);
                    cx.notify()
                }))
        };
        let scan = |forward: bool| {
            let (id, glyph, tip) = if forward {
                (
                    "fast-forward",
                    I::FastForward,
                    "Fast forward 30 seconds · Shift+→",
                )
            } else {
                ("rewind", I::Rewind, "Rewind 30 seconds · Shift+←")
            };
            Button::new(id)
                .cursor_pointer()
                .ghost()
                .small()
                .icon(icon(glyph))
                .tooltip(tip)
                .disabled(current.is_none() || view.total == 0 || view.error)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.player.jump(forward, 30_000);
                    cx.notify()
                }))
        };
        let controls = h_flex()
            .justify_center()
            .gap_2()
            .child(
                Button::new("previous")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(icon(I::Previous))
                    .tooltip("Previous track · Ctrl+←")
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.player.view.pos > 3000
                            || this.player.id() == this.player.queue.first().copied()
                        {
                            this.player.seek(0)
                        } else {
                            this.player.step(-1, false)
                        }
                        cx.notify()
                    })),
            )
            .child(scan(false))
            .child(skip(false))
            .child(
                Button::new("play-pause")
                    .cursor_pointer()
                    .primary()
                    .rounded_full()
                    .disabled(!ready)
                    .icon(icon(if pause { I::Pause } else { I::Play }))
                    .tooltip(if pause { "Pause" } else { "Play" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.player.toggle();
                        cx.notify()
                    })),
            )
            .child(skip(true))
            .child(scan(true))
            .child(
                Button::new("next")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(icon(I::Next))
                    .tooltip("Next track · Ctrl+→")
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.player.step(1, false);
                        cx.notify()
                    })),
            );
        let seek = h_flex()
            .gap_2()
            .w_full()
            .text_xs()
            .text_color(t.muted_foreground)
            .child(time(view.pos))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .children(view.buffered.iter().map(|&(start, end)| {
                        div()
                            .absolute()
                            .h_1p5()
                            .rounded_full()
                            .left(relative(start as f32 / 1e6))
                            .right(relative(1. - end as f32 / 1e6))
                            .bg(t.muted_foreground.opacity(0.70))
                    }))
                    .child(
                        Slider::new(&self.seek)
                            .horizontal()
                            .accessibility_label("Playback position")
                            .disabled(view.total == 0 || view.error),
                    ),
            )
            .child(time(view.total));
        h_flex()
            .flex_none()
            .px_5()
            .gap_5()
            .h(px(84.))
            .border_t_1()
            .border_color(t.border)
            .bg(t.popover)
            .child(
                h_flex()
                    .w(px(222.))
                    .gap_3()
                    .children(current.and_then(|e| self.row_picture(e, Picture::Square, cx)))
                    .when(current.is_none(), |r| r.child(icon(I::Headphones).size_6()))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(title),
                            )
                            .child(offer.unwrap_or_else(|| {
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .truncate()
                                    .child(status)
                                    .into_any_element()
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(controls)
                    .child(seek),
            )
            .child(
                h_flex()
                    .w(px(222.))
                    .gap_1()
                    .justify_end()
                    .child({
                        let toggle = Button::new("shuffle")
                            .cursor_pointer()
                            .small()
                            .icon(icon(I::Shuffle))
                            .tooltip(if self.player.shuffle {
                                "Turn off shuffle"
                            } else {
                                "Shuffle"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.player.toggle_shuffle();
                                cx.notify()
                            }));
                        if self.player.shuffle {
                            toggle.primary()
                        } else {
                            toggle.ghost()
                        }
                    })
                    .child(if self.player.repeat != 0 {
                        repeat.primary()
                    } else {
                        repeat.ghost()
                    })
                    .child(self.queue_toggle(cx))
                    .when(!remote, |row| {
                        row.child(icon(I::Volume).size_4()).child(
                            div().w(px(72.)).child(
                                Slider::new(&self.volume)
                                    .horizontal()
                                    .accessibility_label("Volume"),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }
}
