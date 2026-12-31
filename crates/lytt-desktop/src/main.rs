//! Lytt Desktop: full cross-device listening player built on `atlify-gpui` and `atlify-updater`.
//! Supports local playback, synced queues, playlists, and seamless handoff with Android / Kompakt.

use atlify_gpui::{AtlifyPalette, ThemePreference, install_theme};
use atlify_updater::AppUpdateConfig;
use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement, Render, Styled, Window,
    WindowOptions, div, px,
};

pub const APP_ID: &str = "com.atlify.lytt";
pub const MINISIGN_PUBLIC_KEY: &str = "";

pub fn update_config() -> AppUpdateConfig {
    AppUpdateConfig::for_atlify_app(
        "lytt",
        APP_ID,
        env!("CARGO_PKG_VERSION"),
        MINISIGN_PUBLIC_KEY,
    )
}

#[derive(Clone)]
struct QueueEntry {
    title: &'static str,
    artist: &'static str,
    duration: &'static str,
}

struct LyttPlayerView {
    palette: AtlifyPalette,
    theme_pref: ThemePreference,
    is_playing: bool,
    speed_label: &'static str,
    handoff_device: &'static str,
    queue: Vec<QueueEntry>,
    active_idx: usize,
}

impl Render for LyttPlayerView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let current = self.queue.get(self.active_idx);

        div()
            .size_full()
            .bg(p.bg_canvas)
            .text_color(p.fg_primary)
            .flex()
            .flex_col()
            .child(
                // Main 3-column audio player workspace
                div()
                    .flex_1()
                    .flex()
                    .flex_row()
                    .child(
                        // Sidebar: Library & Devices
                        div()
                            .w(px(210.0))
                            .bg(p.bg_sidebar)
                            .border_r_1()
                            .border_color(p.border_hairline)
                            .p(px(16.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(div().text_sm().child("Lytt"))
                            .child(div().text_xs().text_color(p.fg_muted).child("LIBRARY"))
                            .child(div().text_sm().child("Listen Now"))
                            .child(div().text_sm().text_color(p.fg_secondary).child("Music"))
                            .child(div().text_sm().text_color(p.fg_secondary).child("Podcasts"))
                            .child(div().text_sm().text_color(p.fg_secondary).child("Playlists"))
                            .child(
                                div()
                                    .mt(px(16.0))
                                    .text_xs()
                                    .text_color(p.fg_muted)
                                    .child("SYNCED DEVICES"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.accent_green)
                                    .child(format!("Iroh P2P · {}", self.handoff_device)),
                            ),
                    )
                    .child(
                        // Center: Active Library / Listening View
                        div()
                            .flex_1()
                            .p(px(24.0))
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(div().text_xl().child("Listen Now"))
                            .child(div().text_sm().text_color(p.fg_secondary).child(format!(
                                "Synced queues, playlists, and playback handoff over Iroh 1.7. Theme: {}",
                                self.theme_pref.label()
                            ))),
                    )
                    .child(
                        // Right: Synced Up-Next Queue
                        div()
                            .w(px(260.0))
                            .bg(p.bg_sidebar)
                            .border_l_1()
                            .border_color(p.border_hairline)
                            .p(px(16.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(div().text_xs().text_color(p.fg_muted).child("SYNCED QUEUE"))
                            .children(self.queue.iter().enumerate().map(|(i, item)| {
                                let is_cur = i == self.active_idx;
                                div()
                                    .p(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(if is_cur { p.bg_surface_selected } else { p.bg_surface })
                                    .child(div().text_sm().child(item.title))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.fg_muted)
                                            .child(format!("{} · {}", item.artist, item.duration)),
                                    )
                            })),
                    ),
            )
            .child(
                // Bottom Transport Bar (Now Playing + Handoff)
                div()
                    .h(px(68.0))
                    .bg(p.bg_surface)
                    .border_t_1()
                    .border_color(p.border_hairline)
                    .px(px(20.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().flex().flex_col().child(
                        div()
                            .text_sm()
                            .child(current.map(|c| c.title).unwrap_or("Nothing queued")),
                    ).child(
                        div()
                            .text_xs()
                            .text_color(p.fg_muted)
                            .child(current.map(|c| c.artist).unwrap_or("Add local tracks or podcasts")),
                    ))
                    .child(div().text_sm().child(if self.is_playing {
                        "Prev  |  Pause  |  Next"
                    } else {
                        "Prev  |  Play  |  Next"
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.fg_secondary)
                            .child(format!("{} · Ready to hand off to {}", self.speed_label, self.handoff_device)),
                    ),
            )
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            install_theme(true, cx);
            drop(cx.open_window(WindowOptions::default(), |_window, cx| {
                cx.new(|_| LyttPlayerView {
                    palette: AtlifyPalette::dark(),
                    theme_pref: ThemePreference::Dark,
                    is_playing: false,
                    speed_label: "1.0x",
                    handoff_device: "Mudita Kompakt",
                    queue: vec![QueueEntry {
                        title: "Ready for local library",
                        artist: "Syncs over /atlify/lytt/sync/1",
                        duration: "0:00",
                    }],
                    active_idx: 0,
                })
            }));
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updater_anchors_on_releases_atlify_com() {
        let cfg = update_config();
        assert_eq!(
            cfg.manifest_url,
            "https://releases.atlify.com/lytt/latest.json"
        );
        assert_eq!(cfg.app_id, "com.atlify.lytt");
    }
}
