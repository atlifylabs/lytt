//! Lytt Desktop shell built on `atlify-gpui` and `atlify-updater`.

use atlify_gpui::{AtlifyPalette, ThemePreference, install_theme};
use atlify_updater::AppUpdateConfig;
use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement, Render, Styled, Window,
    WindowOptions, div, px,
};

pub const APP_ID: &str = "com.atlify.lytt";
pub const MINISIGN_PUBLIC_KEY: &str = "";

pub fn update_config() -> AppUpdateConfig {
    AppUpdateConfig::for_atlify_app("lytt", APP_ID, env!("CARGO_PKG_VERSION"), MINISIGN_PUBLIC_KEY)
}

struct LyttRoot {
    palette: AtlifyPalette,
    theme_pref: ThemePreference,
}

impl Render for LyttRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .size_full()
            .bg(p.bg_canvas)
            .text_color(p.fg_primary)
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(div().text_xl().child("Lytt"))
            .child(
                div()
                    .text_sm()
                    .text_color(p.fg_secondary)
                    .child(format!(
                        "Offline-first music & podcasts over Iroh 1.7 · Theme: {}",
                        self.theme_pref.label()
                    )),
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
                cx.new(|_| LyttRoot {
                    palette: AtlifyPalette::dark(),
                    theme_pref: ThemePreference::Dark,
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
        assert_eq!(cfg.manifest_url, "https://releases.atlify.com/lytt/latest.json");
        assert_eq!(cfg.app_id, "com.atlify.lytt");
    }
}
