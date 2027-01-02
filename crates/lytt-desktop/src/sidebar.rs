//! The title bar and the left-hand column: views, subscriptions, the phone.

use gpui_kit::component::button::{Button, ButtonVariants as _};

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use lytt_core::{Feed, Playlist};

use crate::app::{Lytt, Selection};
use crate::format;

pub const SIDEBAR_WIDTH: f32 = 256.0;

/// A square cover image, or the show's initial when there is none.
pub fn cover(image: Option<&std::path::Path>, title: &str, side: f32, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let radius = px((side / 6.0).clamp(4.0, 10.0));
    match image {
        Some(path) => img(path.to_path_buf())
            .size(px(side))
            .flex_none()
            .rounded(radius)
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => div()
            .size(px(side))
            .flex_none()
            .rounded(radius)
            .bg(theme.secondary)
            .text_color(theme.muted_foreground)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(side * 0.42))
            .child(format::initial(title))
            .into_any_element(),
    }
}

impl Lytt {
    pub(crate) fn render_title_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let refreshing = self.refreshing > 0;
        TitleBar::new()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        gpui_kit::component::Icon::empty()
                            .data(include_bytes!("../assets/lytt.svg"))
                            .size_4()
                            .text_color(theme.foreground),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Lytt"),
                    ),
            )
            .child(
                h_flex()
                    .id("title-bar-actions")
                    .gap_1()
                    .items_center()
                    .pr_2()
                    // The title bar is the window's drag handle. Without
                    // these two lines Windows treats a click on a button
                    // here as the start of a window drag and the button
                    // never sees the mouse being released.
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("add")
                            .primary()
                            .small()
                            .icon(crate::icons::icon(crate::icons::LyttIcon::Plus))
                            .label("Add")
                            .tooltip("Add a podcast, channel or link (Ctrl+N)")
                            .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx))),
                    )
                    .child(
                        Button::new("refresh")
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
                            .tooltip("Check for new episodes (Ctrl+R)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.engine.refresh_all();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings")
                            .ghost()
                            .small()
                            .icon(crate::icons::icon(crate::icons::LyttIcon::Settings))
                            .tooltip("Settings (Ctrl+,)")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.select(Selection::Settings, cx)),
                            ),
                    ),
            )
    }

    pub(crate) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::icons::LyttIcon as I;
        let mut nav = v_flex().p_2().gap_0p5();
        for (id, picture, label, page) in [
            ("music", I::Music, "Music", Selection::Music),
            ("podcasts", I::AudioLines, "Podcasts", Selection::Podcasts),
            ("books", I::Book, "Audiobooks", Selection::Audiobooks),
            ("playlists", I::Queue, "Playlists", Selection::Playlists),
        ] {
            nav = nav.child(self.nav_item(id, picture, label, None, page, cx));
        }
        let (active, failed) = self.download_counts;
        if active + failed > 0 {
            nav = nav.child(self.nav_item(
                "transfers",
                I::ArrowDownToLine,
                "Transfers",
                Some((active + failed).to_string()),
                Selection::Transfers,
                cx,
            ));
        }
        let list = v_flex()
            .id("sidebar-feeds")
            .flex_1()
            .min_h_0()
            .px_2()
            .pb_2()
            .gap_0p5()
            .overflow_y_scrollbar()
            .child(self.nav_item(
                "discover",
                I::Sparkles,
                "Discover",
                None,
                Selection::Latest,
                cx,
            ))
            .when(
                !self.feeds.is_empty()
                    && matches!(self.selection, Selection::Latest | Selection::Feed(_)),
                |list| {
                    list.child(
                        div()
                            .px_2()
                            .pt_3()
                            .pb_1()
                            .child(crate::theme::mono_eyebrow("Subscriptions", cx)),
                    )
                    .children(
                        self.feeds
                            .iter()
                            .map(|feed| self.feed_item(feed, cx).into_any_element())
                            .collect::<Vec<_>>(),
                    )
                },
            );
        let theme = cx.theme();
        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(nav)
            .child(div().mx_4().mb_2().h(px(1.)).bg(theme.sidebar_border))
            .child(list)
            .child(self.render_device_card(cx))
    }

    pub(crate) fn playlists_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let add = Button::new("new-playlist")
            .primary()
            .small()
            .label("New playlist")
            .icon(crate::icons::icon(crate::icons::LyttIcon::Plus))
            .on_click(cx.listener(|this, _, window, cx| {
                let engine = this.engine.clone();
                crate::dialogs::prompt_text(
                    window,
                    cx,
                    "New playlist",
                    "Playlist name",
                    "",
                    "Create",
                    move |name, _, _| {
                        engine.create_playlist(name);
                    },
                );
            }))
            .into_any_element();
        let subtitle = format::count(self.playlists.len(), "playlist", "playlists");
        let items = self
            .playlists
            .iter()
            .map(|pl| self.playlist_item(pl, cx).into_any_element())
            .collect::<Vec<_>>();
        let empty = items.is_empty();
        v_flex()
            .size_full()
            .child(self.plain_header("Playlists", subtitle, vec![add], cx))
            .when(empty, |col| {
                col.child(self.empty_note(
                    crate::icons::LyttIcon::Queue,
                    "Create a playlist, then use + on a track to add it.",
                    cx,
                ))
            })
            .when(!empty, |col| {
                col.child(
                    v_flex()
                        .id("playlist-list")
                        .p_4()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .children(items),
                )
            })
            .into_any_element()
    }

    fn nav_item(
        &self,
        id: &'static str,
        icon: crate::icons::LyttIcon,
        label: &'static str,
        badge: Option<String>,
        target: Selection,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let active = self.selection == target
            || (target == Selection::Playlists && matches!(self.selection, Selection::Playlist(_)));
        h_flex()
            .id(id)
            .h_8()
            .px_2()
            .gap_2()
            .items_center()
            .rounded(theme.radius)
            .text_sm()
            .cursor_pointer()
            .when(active, |item| {
                item.bg(theme.sidebar_accent)
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |item| {
                item.hover(|style| style.bg(theme.sidebar_accent.opacity(0.6)))
            })
            .child(
                crate::icons::icon(icon)
                    .size_4()
                    .text_color(theme.muted_foreground),
            )
            .child(div().flex_1().child(label))
            .when_some(badge, |item, badge| {
                item.child(
                    div()
                        .px_1p5()
                        .rounded_full()
                        .bg(theme.primary.opacity(0.14))
                        .text_xs()
                        .text_color(theme.primary)
                        .child(badge),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select(target, cx)))
    }

    fn playlist_item(&self, pl: &Playlist, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let id = pl.id;
        let active = self.selection == Selection::Playlist(id);
        let count = pl.track_count;
        h_flex()
            .id(("playlist", id as u64))
            .h_12()
            .flex_none()
            .px_2()
            .gap_2()
            .items_center()
            .rounded(theme.radius)
            .text_sm()
            .cursor_pointer()
            .when(active, |item| {
                item.bg(theme.sidebar_accent)
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |item| {
                item.hover(|style| style.bg(theme.sidebar_accent.opacity(0.6)))
            })
            .child(
                crate::icons::icon(crate::icons::LyttIcon::Music)
                    .size_4()
                    .text_color(theme.muted_foreground),
            )
            .child(div().flex_1().truncate().child(pl.name.clone()))
            .when(count > 0, |item| {
                item.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(count.to_string()),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select(Selection::Playlist(id), cx)))
    }

    fn feed_item(&self, feed: &Feed, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let id = feed.id;
        let active = self.selection == Selection::Feed(id);
        h_flex()
            .id(("feed", id as u64))
            .h_10()
            .px_2()
            .gap_2p5()
            .items_center()
            .rounded(theme.radius)
            .text_sm()
            .cursor_pointer()
            .when(active, |item| {
                item.bg(theme.sidebar_accent)
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |item| {
                item.hover(|style| style.bg(theme.sidebar_accent.opacity(0.6)))
            })
            .child(cover(
                feed.small_image_path()
                    .or(feed.image_path.clone())
                    .as_deref(),
                &feed.title,
                26.0,
                cx,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(feed.title.clone()),
            )
            .when(feed.last_error.is_some(), |item| {
                item.child(
                    crate::icons::icon(crate::icons::LyttIcon::CircleAlert)
                        .size_3p5()
                        .text_color(theme.warning),
                )
            })
            .when(feed.new_count > 0, |item| {
                item.child(
                    div()
                        .px_1p5()
                        .rounded_full()
                        .bg(theme.primary.opacity(0.14))
                        .text_xs()
                        .text_color(theme.primary)
                        .child(feed.new_count.to_string()),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select(Selection::Feed(id), cx)))
    }

    fn render_device_card(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let connected = self.phone_connected();
        let paired = !self.paired_peers.is_empty();
        let home = &self.player.catalog;
        let summary = match (connected, home.online()) {
            (true, true) => "Phone and Heim online",
            (true, false) => "Phone online",
            (false, true) => "Heim online",
            (false, false) if paired || home.home.configured() => "No active connections",
            _ => "Connect a phone or Heim",
        };
        let help = if connected {
            format::device_line(&self.device)
        } else {
            "Manage devices and audio backup".to_owned()
        };
        v_flex()
            .p_2()
            .gap_1()
            .flex_none()
            .border_t_1()
            .border_color(t.sidebar_border)
            .child(
                Button::new("connected-apps")
                    .small()
                    .ghost()
                    .w_full()
                    .label(summary)
                    .tooltip(help)
                    .icon(crate::icons::icon(if connected {
                        crate::icons::LyttIcon::Smartphone
                    } else {
                        crate::icons::LyttIcon::Home
                    }))
                    .on_click(cx.listener(|this, _, _, cx| this.select(Selection::Settings, cx))),
            )
            .when(!paired, |v| {
                v.child(
                    Button::new("pair-phone-sidebar")
                        .small()
                        .w_full()
                        .icon(crate::icons::icon(crate::icons::LyttIcon::QrCode))
                        .label("Pair phone")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.start_pairing(window, cx)),
                        ),
                )
            })
    }
}
