//! Title bar, library navigation and Discover sources.

use gpui_kit::component::button::{Button, ButtonVariants as _};

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use lytt_core::{Feed, Playlist};

use crate::app::{Lytt, Selection};
use crate::format;

pub const SIDEBAR_WIDTH: f32 = 196.0;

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
        let phone = self.phone_connected();
        let home = self.player.catalog.online();
        let status_button = |id: &'static str, symbol, connected: bool, hint: String, page| {
            div()
                .relative()
                .child(
                    Button::new(id)
                        .cursor_pointer()
                        .ghost()
                        .small()
                        .icon(crate::icons::icon(symbol))
                        .tooltip(hint)
                        .on_click(cx.listener(move |this, _, _, cx| this.preferences(page, cx))),
                )
                .when(connected, |wrap| {
                    wrap.child(
                        div()
                            .absolute()
                            .right_0()
                            .bottom_0()
                            .size_2()
                            .rounded_full()
                            .border_1()
                            .border_color(theme.background)
                            .bg(rgb(if theme.is_dark() { 0x30a46c } else { 0x15803d })),
                    )
                })
        };
        let phone_tip = if phone {
            format!("Phone connected · {}", format::device_line(&self.device))
        } else if self.paired_peers.is_empty() {
            "Pair a phone".into()
        } else {
            "Phone offline".into()
        };
        let home_tip = if home {
            "Heim audio connected"
        } else if self.player.catalog.home.enabled() {
            "Heim audio offline"
        } else {
            "Connect Heim audio"
        };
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
                    )
                    .child(div().w(px(1.)).h_4().mx_1().bg(theme.border))
                    .child(
                        h_flex()
                            .id("connection-status")
                            .gap_1()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(status_button(
                                "phone-status",
                                crate::icons::LyttIcon::Smartphone,
                                phone,
                                phone_tip,
                                crate::settings::Page::Phone,
                            ))
                            .child(status_button(
                                "home-status",
                                crate::icons::LyttIcon::Home,
                                home,
                                home_tip.into(),
                                crate::settings::Page::Heim,
                            )),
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
                            .cursor_pointer()
                            .ghost()
                            .small()
                            .icon(crate::icons::icon(crate::icons::LyttIcon::Plus))
                            .tooltip("Add a podcast, channel or link (Ctrl+N)")
                            .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx))),
                    )
                    .child(
                        Button::new("refresh")
                            .cursor_pointer()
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
                            .cursor_pointer()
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
            ("artists", I::Headphones, "Artists", Selection::Artists),
            ("podcasts", I::AudioLines, "Podcasts", Selection::Podcasts),
            ("books", I::Book, "Audiobooks", Selection::Audiobooks),
            ("playlists", I::Queue, "Playlists", Selection::Playlists),
        ] {
            nav = nav.child(self.nav_item(id, picture, label, None, page, cx));
        }
        let (active, failed) = self.download_counts;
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
                (active + failed > 0).then(|| (active + failed).to_string()),
                Selection::Latest,
                cx,
            ))
            .when(!self.feeds.is_empty(), |list| {
                let open = self.sources_open;
                let hover = cx.theme().sidebar_accent;
                list.child(
                    h_flex()
                        .id("toggle-sources")
                        .cursor_pointer()
                        .px_2()
                        .h_8()
                        .gap_2()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .rounded_md()
                        .hover(|s| s.bg(hover))
                        .child(crate::icons::icon(if open { I::Down } else { I::Right }).size_4())
                        .child(div().flex_1().child("Sources"))
                        .child(self.feeds.len().to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sources_open = !this.sources_open;
                            let _ = this.engine.library_store().set_note(
                                "sources-open",
                                if this.sources_open { "true" } else { "false" },
                            );
                            cx.notify()
                        })),
                )
                .when(open, |list| {
                    list.children(
                        self.feeds
                            .iter()
                            .map(|feed| self.feed_item(feed, cx).into_any_element())
                            .collect::<Vec<_>>(),
                    )
                })
            })
            .when(!self.playlists.is_empty(), |list| {
                list.child(div().mx_2().my_2().h(px(1.)).bg(cx.theme().sidebar_border))
                    .child(
                        v_flex().id("sidebar-playlists").gap_0p5().children(
                            self.playlists
                                .iter()
                                .map(|pl| self.playlist_item(pl, cx).into_any_element()),
                        ),
                    )
            });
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
    }

    pub(crate) fn playlists_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let add = Button::new("new-playlist")
            .cursor_pointer()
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
                    "Create a playlist, then right-click a track to add it.",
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
            || (target == Selection::Artists && matches!(self.selection, Selection::Artist(_)));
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
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                this.select(target, cx);
            }))
    }

    fn playlist_item(&self, pl: &Playlist, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let id = pl.id;
        let active = self.selection == Selection::Playlist(id);
        let count = pl.track_count;
        h_flex()
            .id(("playlist", id as u64))
            .h_8()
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
}
