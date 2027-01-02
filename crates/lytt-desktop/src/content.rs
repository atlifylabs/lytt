//! The main area: a subscription, the latest episodes, or what is on the phone.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lytt_core::{EpisodeState, Feed, Playlist};

use crate::app::{Lytt, MediaKindFilter, PlaybackFilter, Selection};
use crate::format;
use crate::sidebar::cover;

impl Lytt {
    pub(crate) fn render_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = match self.selection {
            Selection::Library | Selection::Queue => self.library_page(cx),
            Selection::Settings => self.render_settings(window, cx).into_any_element(),
            Selection::Feed(_) => match self.selected_feed().cloned() {
                Some(feed) => v_flex()
                    .size_full()
                    .child(self.feed_header(&feed, cx))
                    .child(self.episode_list(cx))
                    .into_any_element(),
                None => div().into_any_element(),
            },
            Selection::Latest if self.feeds.is_empty() => self.welcome(cx).into_any_element(),
            Selection::Latest => v_flex()
                .size_full()
                .child(self.plain_header(
                    "Discover",
                    "The newest episodes from the shows you follow.".to_string(),
                    Vec::new(),
                    cx,
                ))
                .child(self.episode_list(cx))
                .into_any_element(),
            Selection::Phone => {
                let all_taken = self.engine.taken();
                let actions = self.phone_actions(&all_taken, cx);
                let title: SharedString = "Downloads".into();
                let summary = self.phone_summary(&all_taken);
                let filters = self.phone_filter_bar(&all_taken, cx);
                v_flex()
                    .size_full()
                    .child(self.plain_header(title, summary, actions, cx))
                    .when(!all_taken.is_empty(), |col| col.child(filters))
                    .child(self.episode_list(cx))
                    .into_any_element()
            }
            Selection::Playlist(_) => match self.selected_playlist().cloned() {
                Some(pl) => {
                    let actions = self.playlist_actions(&pl, cx);
                    let phone = format::device_name(&self.device);
                    let summary = if pl.track_count == 0 {
                        "Empty playlist. Use the + button on any track to add it here.".to_string()
                    } else {
                        format!(
                            "{}  ·  {} on {phone}",
                            format::count(pl.track_count as usize, "track", "tracks"),
                            pl.on_device_count
                        )
                    };
                    v_flex()
                        .size_full()
                        .child(self.plain_header(pl.name.clone(), summary, actions, cx))
                        .child(self.episode_list(cx))
                        .into_any_element()
                }
                None => div().into_any_element(),
            },
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(body)
            .into_any_element()
    }

    fn phone_filter_bar(
        &self,
        all_taken: &[lytt_core::Episode],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let kind_count =
            |k: MediaKindFilter| -> usize { all_taken.iter().filter(|e| k.matches(e)).count() };
        let status_count = |s: PlaybackFilter| -> usize {
            all_taken
                .iter()
                .filter(|e| self.phone_kind.matches(e) && s.matches(e))
                .count()
        };

        let kind_options = [
            MediaKindFilter::All,
            MediaKindFilter::Podcasts,
            MediaKindFilter::Music,
        ];
        let status_options = [
            (PlaybackFilter::Listened, "Listened"),
            (PlaybackFilter::InProgress, "In progress"),
            (PlaybackFilter::Unlistened, "Unlistened"),
        ];

        let mut bar = h_flex()
            .px_8()
            .py_2p5()
            .gap_1p5()
            .items_center()
            .bg(theme.popover)
            .border_b_1()
            .border_color(theme.border);

        for kind in kind_options {
            let n = kind_count(kind);
            let active = self.phone_kind == kind;
            let text = if kind == MediaKindFilter::All || n == 0 {
                kind.label().to_string()
            } else {
                format!("{} ({n})", kind.label())
            };
            let btn = Button::new(("phone-kind", kind as usize))
                .xsmall()
                .rounded_full()
                .label(text)
                .map(|b| if active { b.primary() } else { b.ghost() })
                .on_click(cx.listener(move |this, _, _, cx| this.set_phone_kind(kind, cx)));
            bar = bar.child(btn);
        }

        bar = bar.child(div().w(px(1.)).h_4().mx_1().bg(theme.border));

        for (status, label) in status_options {
            let n = status_count(status);
            let active = self.phone_status == status;
            let text = if n == 0 {
                label.to_string()
            } else {
                format!("{label} ({n})")
            };
            let btn = Button::new(("phone-status", status as usize))
                .xsmall()
                .rounded_full()
                .label(text)
                .map(|b| if active { b.primary() } else { b.ghost() })
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_phone_status(status, cx)));
            bar = bar.child(btn);
        }

        bar.into_any_element()
    }

    fn phone_summary(&self, all_taken: &[lytt_core::Episode]) -> String {
        let local = all_taken.iter().filter(|e| e.local_path.is_some()).count();
        format!(
            "{} on this computer",
            format::count(local, "download", "downloads")
        )
    }

    fn phone_actions(
        &mut self,
        all_taken: &[lytt_core::Episode],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut actions = Vec::new();
        let has_failed = all_taken.iter().any(|e| e.state == EpisodeState::Failed);
        if has_failed {
            actions.push(
                Button::new("clear-failed")
                    .ghost()
                    .small()
                    .icon(crate::icons::icon(crate::icons::LyttIcon::Trash))
                    .label("Clear failed")
                    .tooltip("Delete all failed downloads from this list")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.engine.clear_failed();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if self.settings.keep_local_copy {
            actions.push(
                Button::new("open-folder")
                    .ghost()
                    .small()
                    .icon(crate::icons::icon(crate::icons::LyttIcon::FolderOpen))
                    .label("Open folder")
                    .on_click(cx.listener(|this, _, _, cx| this.open_library_folder(cx)))
                    .into_any_element(),
            );
        }
        actions
    }

    fn playlist_actions(&mut self, pl: &Playlist, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut actions = Vec::new();
        if self
            .episodes
            .iter()
            .any(|e| e.local_path.is_some() || e.on_device() || e.library.stored)
        {
            actions.push(self.play_all(false, cx));
        }
        let pid = pl.id;
        let name = pl.name.clone();
        let missing = self
            .episodes
            .iter()
            .filter(|e| {
                !e.on_device() && e.local_path.is_none() && !e.library.stored && !e.state.is_busy()
            })
            .count();
        if missing > 0 {
            actions.push(
                Button::new("playlist-download-all")
                    .primary()
                    .small()
                    .icon(crate::icons::icon(crate::icons::LyttIcon::ArrowDownToLine))
                    .label(format!("Download {missing}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.engine.download_playlist(pid);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let rename_name = name.clone();
        actions.push(
            Button::new("playlist-rename")
                .ghost()
                .small()
                .label("Rename")
                .on_click(cx.listener(move |this, _, window, cx| {
                    let engine = this.engine.clone();
                    crate::dialogs::prompt_text(
                        window,
                        cx,
                        "Rename playlist",
                        "Playlist name",
                        &rename_name,
                        "Save",
                        move |new_name, _, _| {
                            engine.rename_playlist(pid, new_name);
                        },
                    );
                }))
                .into_any_element(),
        );
        actions.push(
            Button::new("playlist-delete")
                .ghost()
                .small()
                .icon(crate::icons::icon(crate::icons::LyttIcon::Trash))
                .label("Delete")
                .on_click(cx.listener(move |this, _, window, cx| {
                    let engine = this.engine.clone();
                    crate::dialogs::confirm(
                        window,
                        cx,
                        "Delete playlist?",
                        name.clone(),
                        "This removes the playlist. Your audio files stay in your library.",
                        "Delete",
                        move |_, _| {
                            engine.delete_playlist(pid);
                        },
                    );
                }))
                .into_any_element(),
        );
        actions
    }

    pub(crate) fn plain_header(
        &self,
        title: impl Into<SharedString>,
        subtitle: String,
        actions: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .px_8()
            .pt_7()
            .pb_5()
            .gap_4()
            .items_end()
            .bg(theme.popover)
            .border_b_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.into()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(subtitle),
                    ),
            )
            .child(h_flex().gap_1().children(actions))
    }

    fn feed_header(&mut self, feed: &Feed, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let id = feed.id;
        let refreshing = self.refreshing > 0;
        let takeable = self.takeable();
        // A playlist is usually wanted whole; a show, a few at a time.
        let take = if feed.kind.is_collection() {
            Button::new("take-all")
                .small()
                .icon(crate::icons::icon(crate::icons::LyttIcon::ArrowDownToLine))
                .label(if takeable == feed.episode_count as usize {
                    format!("Download all {takeable}")
                } else {
                    format!("Download {takeable} more")
                })
                .disabled(takeable == 0)
                .on_click(cx.listener(|this, _, _, cx| this.take(None, cx)))
        } else {
            Button::new("take-latest")
                .small()
                .icon(crate::icons::icon(crate::icons::LyttIcon::ArrowDownToLine))
                .label("Download latest 3")
                .disabled(takeable == 0)
                .on_click(cx.listener(|this, _, _, cx| this.take(Some(3), cx)))
        };

        v_flex()
            .px_8()
            .pt_7()
            .pb_5()
            .gap_4()
            .bg(theme.popover)
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_5()
                    .items_start()
                    .child(cover(feed.image_path.as_deref(), &feed.title, 88.0, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_height(relative(1.2))
                                    .line_clamp(2)
                                    .child(feed.title.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format::feed_meta(feed)),
                            )
                            .when(!feed.description.is_empty(), |column| {
                                column.child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .line_clamp(2)
                                        .child(feed.description.replace('\n', " ")),
                                )
                            })
                            .when_some(feed.last_error.clone(), |column, error| {
                                column.child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .text_xs()
                                        .text_color(theme.warning)
                                        .child(
                                            crate::icons::icon(crate::icons::LyttIcon::CircleAlert)
                                                .size_3p5(),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .child(format!("Couldn't refresh: {error}")),
                                        ),
                                )
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(take)
                    .when(feed.kind.is_collection(), |row| {
                        row.child(
                            Button::new("save-as-playlist")
                                .ghost()
                                .small()
                                .icon(crate::icons::icon(crate::icons::LyttIcon::Music))
                                .label("Save as playlist")
                                .tooltip("Create a playlist from these tracks")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(pid) = this.engine.create_playlist_from_feed(id) {
                                        this.select(Selection::Playlist(pid), cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        Button::new("refresh-feed")
                            .ghost()
                            .small()
                            .map(|button| {
                                if refreshing {
                                    button.icon(Spinner::new())
                                } else {
                                    button
                                        .icon(crate::icons::icon(crate::icons::LyttIcon::RefreshCw))
                                }
                            })
                            .label("Refresh")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .when_some(feed.site_url.clone(), |row, site| {
                        row.child(
                            Button::new("open-site")
                                .ghost()
                                .small()
                                .icon(crate::icons::icon(crate::icons::LyttIcon::ExternalLink))
                                .label("Website")
                                .on_click(move |_, _, cx| cx.open_url(&site)),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("unsubscribe")
                            .ghost()
                            .small()
                            .label("Unsubscribe")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_unsubscribe(id, window, cx)
                            })),
                    ),
            )
    }

    pub(crate) fn episode_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.episodes.is_empty() {
            let text = match self.selection {
                Selection::Phone
                    if self.phone_kind != MediaKindFilter::All
                        || self.phone_status != PlaybackFilter::Any =>
                {
                    "No items match this filter."
                }
                Selection::Phone => "Downloads from Discover and your library appear here.",
                Selection::Latest => "No episodes yet. Try refreshing.",
                _ => "Nothing is listed here yet.",
            };
            return self
                .empty_note(crate::icons::LyttIcon::Inbox, text, cx)
                .into_any_element();
        }
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                v_virtual_list(
                    cx.entity().clone(),
                    "episodes",
                    self.row_sizes.clone(),
                    |this, range, _, cx| {
                        range
                            .map(|index| this.render_row(index, cx))
                            .collect::<Vec<_>>()
                    },
                )
                .track_scroll(&self.list_scroll),
            )
            .child(Scrollbar::vertical(&self.list_scroll))
            .into_any_element()
    }

    pub(crate) fn empty_note(
        &self,
        icon: crate::icons::LyttIcon,
        text: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .p_8()
            .child(
                crate::icons::icon(icon)
                    .size_8()
                    .text_color(theme.muted_foreground.opacity(0.6)),
            )
            .child(
                div()
                    .max_w(px(380.))
                    .text_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(text),
            )
    }

    /// First run: nothing subscribed yet.
    fn welcome(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // Vercel's Develop / Preview / Ship accent trio as a restrained hero hairline.
        let mesh_bar = h_flex()
            .w(px(180.))
            .h(px(3.))
            .rounded_full()
            .overflow_hidden()
            .child(div().flex_1().h_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgb(0x007cf0), 0.0),
                linear_color_stop(rgb(0x00dfd8), 1.0),
            )))
            .child(div().flex_1().h_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgb(0x7928ca), 0.0),
                linear_color_stop(rgb(0xff0080), 1.0),
            )))
            .child(div().flex_1().h_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgb(0xff4d4d), 0.0),
                linear_color_stop(rgb(0xf9cb28), 1.0),
            )));
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_5()
            .p_8()
            .child(
                crate::icons::icon(crate::icons::LyttIcon::Headphones)
                    .size_12()
                    .text_color(theme.foreground),
            )
            .child(mesh_bar)
            .child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .child(crate::theme::mono_eyebrow("Discover", cx))
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Find something to listen to"),
                    )
                    .child(
                        div()
                            .max_w(px(460.))
                            .text_center()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(
                                "Paste a podcast, a YouTube channel or playlist, a Spotify \
                                 playlist or album, or a single video or song. Choose what to download to your library.",
                            ),
                    ),
            )
            .child(
                Button::new("welcome-add")
                    .primary()
                    .rounded_full()
                    .icon(crate::icons::icon(crate::icons::LyttIcon::Plus))
                    .label("Add your first link")
                    .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Copy a link first and Lytt will offer it when you press Add."),
            )
    }
}
