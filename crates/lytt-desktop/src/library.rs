//! The library is the listening surface. Discovery is a separate desktop view.
use crate::{
    app::{Lytt, ROW_HEIGHT, Selection},
    icons::{LyttIcon as I, icon},
    row::Picture,
};
use atlify_heim::files::Source;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    notification::{Notification, NotificationType},
    slider::Slider,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lytt_core::{Episode, EpisodeId};
use rand::seq::SliceRandom;
use std::collections::HashMap;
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
        if self.selection == Selection::Queue {
            let mut by_id: HashMap<_, _> = rows.into_iter().map(|e| (e.id, e)).collect();
            return self
                .player
                .queue
                .iter()
                .filter_map(|id| by_id.remove(id))
                .collect();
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
            let matches = match self.filter {
                Filter::All => true,
                Filter::Liked => e.library.liked,
                Filter::Offline => e.local_path.as_ref().is_some_and(|p| p.is_file()),
                Filter::Recent => played(e) > 0,
                Filter::InProgress => e.resume_ms() > 0,
            };
            matches
                && (self.selection != Selection::Search
                    || self.query.is_empty()
                    || [e.title.as_str(), e.by(), e.show.as_str()]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&self.query)))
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
                    this.search.update(cx, |v, cx| v.set_value("", window, cx));
                    this.query.clear();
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

    pub(crate) fn backup_one(
        &mut self,
        id: EpisodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.backing_up.insert(id) {
            return;
        }
        let catalog = self.player.catalog.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let ok = cx
                .background_executor()
                .spawn(async move { catalog.backup_one(id).is_ok() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.backing_up.remove(&id);
                if !ok {
                    window.push_notification(
                        Notification::new()
                            .message(
                                "Couldn’t back up this track. Check Heim storage and connection.",
                            )
                            .with_type(NotificationType::Error),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn play_list(
        &mut self,
        start: Option<EpisodeId>,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        let mut ids: Vec<_> = self
            .episodes
            .iter()
            .filter(|e| e.local_path.is_some() || e.on_device() || e.library.stored)
            .map(|e| e.id)
            .collect();
        if shuffle {
            ids.shuffle(&mut rand::rng())
        }
        let first = start.or_else(|| {
            ids.iter().copied().find(|id| {
                self.engine
                    .episode(*id)
                    .is_some_and(|e| self.player.catalog.availability(&e).preferred().is_some())
            })
        });
        if let Some(id) = first {
            if self.selection == Selection::Queue && !shuffle {
                self.player.start(id)
            } else {
                self.player.replace(ids, id);
            }
            if self.selection == Selection::Queue {
                self.reload_episodes()
            }
        }
        cx.notify()
    }
    pub fn play_all(&self, shuffle: bool, cx: &Context<Self>) -> AnyElement {
        let btn = if shuffle {
            Button::new("shuffle-list")
                .ghost()
                .icon(icon(I::Shuffle))
                .tooltip("Shuffle and play")
        } else {
            Button::new("play-list")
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
            .small()
            .icon(icon(if pause { I::Pause } else { I::Play }))
            .tooltip(title);
        (if current {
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
        }))
        .into_any_element()
    }
    pub fn library_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let queue = self.selection == Selection::Queue;
        let mut actions = vec![];
        if !queue {
            actions.push(
                Button::new("import")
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
        if queue && !self.episodes.is_empty() {
            actions.push(
                Button::new("clear-queue")
                    .ghost()
                    .small()
                    .label("Clear queue")
                    .tooltip("Keep only the current track")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.player.clear_queue();
                        this.reload_episodes();
                        cx.notify()
                    }))
                    .into_any_element(),
            );
        }
        if !self.episodes.is_empty() {
            actions.push(self.play_all(true, cx));
            actions.push(self.play_all(false, cx));
        }
        let title = match self.selection {
            Selection::Audiobooks => "Audiobooks",
            Selection::Podcasts => "Podcasts",
            Selection::Search => "Search",
            Selection::Queue => "Queue",
            _ => "Music",
        };
        let subtitle = if self.episodes.is_empty() {
            if queue {
                "Your listening order".into()
            } else {
                "On this computer and your connected devices".into()
            }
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
        let mut page = v_flex()
            .size_full()
            .child(self.plain_header(title, subtitle, actions, cx));
        if !queue {
            if self.selection == Selection::Search {
                page = page.child(
                    div()
                        .px_5()
                        .pt_3()
                        .child(Input::new(&self.search).cleanable(true)),
                );
            }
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
                let btn = Button::new(name).small().label(name);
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
        }
        if self.episodes.is_empty() {
            let hint = if queue {
                "Play a track or use Add to queue to line up music."
            } else if (self.selection == Selection::Search && !self.query.is_empty())
                || self.filter != Filter::All
            {
                "No matching tracks. Try All or clear your search."
            } else {
                "Import audio files from this computer, connect your player, or download a track from Discover."
            };
            page =
                page.child(self.empty_note(if queue { I::Queue } else { I::Headphones }, hint, cx));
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
        let liked = e.library.liked;
        let queued = self.player.queue.contains(&id);
        let queue = self.selection == Selection::Queue;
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
        let uploading = self.backing_up.contains(&id);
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
            .when(!busy, |r| {
                r.child(
                    h_flex()
                        .id(("source", key))
                        .w_6()
                        .justify_center()
                        .text_color(t.muted_foreground)
                        .child(icon(if uploading { I::Clock } else { symbol }).size_4())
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
            .child(
                div()
                    .w(px(32.))
                    .ml_1()
                    .when(availability.can_download(), |row| {
                        let item = e.clone();
                        row.child(
                            Button::new(("save", key))
                                .small()
                                .ghost()
                                .icon(icon(if busy { I::Clock } else { I::ArrowDownToLine }))
                                .disabled(busy)
                                .tooltip(if busy {
                                    "Downloading for offline"
                                } else {
                                    "Download for offline"
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.save_offline(item.clone(), window, cx)
                                })),
                        )
                    }),
            )
            .child(
                Button::new(("like", key))
                    .small()
                    .ghost()
                    .icon(icon(if liked { I::Liked } else { I::Heart }))
                    .tooltip(if liked {
                        "Remove from Liked"
                    } else {
                        "Like on this device"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.engine.library_store().set_liked(id, !liked).is_ok() {
                            this.reload_episodes();
                            cx.notify()
                        }
                    })),
            )
            .when(queue, |row| {
                let index = self.player.queue.iter().position(|v| *v == id).unwrap_or(0);
                let mut controls = row;
                for (name, direction, picture, hint, disabled) in [
                    ("queue-up", -1, I::Up, "Move up", index == 0),
                    (
                        "queue-down",
                        1,
                        I::Down,
                        "Move down",
                        index + 1 >= self.player.queue.len(),
                    ),
                ] {
                    controls = controls.child(
                        Button::new((name, key))
                            .ghost()
                            .small()
                            .icon(icon(picture))
                            .tooltip(hint)
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.player.move_in_queue(id, direction);
                                this.reload_episodes();
                                cx.notify();
                            })),
                    );
                }
                controls
            })
            .child(
                h_flex()
                    .gap_1()
                    .when(!queue, |group| {
                        group
                            .invisible()
                            .group_hover("track-row", |style| style.visible())
                    })
                    .child(
                        Button::new(("enqueue", key))
                            .small()
                            .ghost()
                            .icon(icon(if queue {
                                I::Minus
                            } else if queued {
                                I::Queue
                            } else {
                                I::AddQueue
                            }))
                            .tooltip(if queue {
                                "Remove from queue"
                            } else if queued {
                                "View queue"
                            } else {
                                "Add to queue"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if queue {
                                    this.player.remove(id);
                                    this.reload_episodes()
                                } else if queued {
                                    this.select(Selection::Queue, cx)
                                } else {
                                    this.player.enqueue(id)
                                }
                                cx.notify()
                            })),
                    )
                    .child(self.row_playlist_controls(e, cx)),
            )
            .child(self.track_actions(e, cx));
        h_flex()
            .id(("track", key))
            .group("track-row")
            .h(px(ROW_HEIGHT))
            .w_full()
            .px_5()
            .gap_2()
            .when(active, |row| row.bg(t.list_active))
            .hover(|s| s.bg(t.list_hover))
            .child(self.play_button(e, cx))
            .children(self.row_picture(e, Picture::Square, cx))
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
                            .text_xs()
                            .truncate()
                            .text_color(t.muted_foreground)
                            .child(line),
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
            .into_any_element()
    }

    fn track_actions(&self, e: &Episode, cx: &Context<Self>) -> AnyElement {
        let id = e.id;
        let current = self.player.id() == Some(id);
        let status = self.player.catalog.availability(e);
        let phone = self.player.catalog.phone_download(e);
        let allowed = self.storage.phone.as_ref().is_some_and(|p| p.manageable);
        let local = e.library.pinned
            && e.library.file_stamp.is_some()
            && status.local
            && !current
            && (e.library.stored || status.peer_online);
        let remote = phone && (e.library.stored || status.local);
        let both = local && remote && e.library.stored;
        let backup = status.local && !e.library.stored && self.player.catalog.home.enabled();
        let weak = cx.entity().downgrade();
        Button::new(("track-menu",id as u64)).small().ghost().icon(icon(I::More)).tooltip("Track options")
        .dropdown_menu_with_anchor(Anchor::TopRight,move|menu,_,_|{
            let action=|name:&'static str,op:fn(&mut Lytt,EpisodeId,&mut Window,&mut Context<Lytt>)|{
                let weak=weak.clone();
                PopupMenuItem::new(name).on_click(move|_,window,cx|{
                    let _=weak.update(cx,|this,cx|op(this,id,window,cx));
                })
            };
            let mut menu=menu.item(action("Play next", |this,id,_,cx|{this.player.play_next(id);this.reload_episodes();cx.notify()})
                .icon(icon(I::NextInQueue)).disabled(current||status.preferred().is_none()))
              .item(action("Play last in queue",|this,id,_,cx|{this.player.enqueue(id);this.reload_episodes();cx.notify()})
                 .disabled(current || status.preferred().is_none()));
            if backup {menu=menu.separator().item(action("Back up to Heim",|this,id,w,cx|this.backup_one(id,w,cx)));}
            if local || remote { menu=menu.separator(); }
            if local {menu=menu.item(action("Remove from this computer",|this,id,w,cx|this.remove_copies(id,true,false,w,cx)));}
            if remote && allowed {
                menu=menu.item(action("Remove from phone",|this,id,w,cx|this.remove_copies(id,false,true,w,cx)));
                if both {menu=menu.item(action("Remove both downloads",|this,id,w,cx|this.remove_copies(id,true,true,w,cx)));}
            } else if remote {
                menu=menu.item(action("Manage phone storage…",|this,_,_,cx|this.preferences(crate::settings::Page::Storage,cx)));
            }
            menu
        }).into_any_element()
    }

    pub fn now_playing(&self, cx: &Context<Self>) -> AnyElement {
        if let Some(player) = self.phone_player(cx) {
            return player;
        }
        let offer = self.offer_button(cx);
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
            .small()
            .icon(icon(I::Repeat))
            .tooltip(if self.player.repeat {
                "Turn off repeat"
            } else {
                "Repeat queue"
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.player.repeat = !this.player.repeat;
                cx.notify()
            }));
        let controls = h_flex()
            .justify_center()
            .gap_2()
            .child(
                Button::new("previous")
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
            .child(
                Button::new("play-pause")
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
            .child(
                Button::new("next")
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
                div().flex_1().min_w_0().child(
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
                    .gap_2()
                    .justify_end()
                    .child(if self.player.repeat {
                        repeat.primary()
                    } else {
                        repeat.ghost()
                    })
                    .child(
                        Button::new("show-queue")
                            .ghost()
                            .small()
                            .icon(icon(I::Queue))
                            .tooltip("View queue")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.select(Selection::Queue, cx)),
                            ),
                    )
                    .child(icon(I::Volume).size_4())
                    .child(
                        div().w(px(96.)).child(
                            Slider::new(&self.volume)
                                .horizontal()
                                .accessibility_label("Volume"),
                        ),
                    ),
            )
            .into_any_element()
    }
}
