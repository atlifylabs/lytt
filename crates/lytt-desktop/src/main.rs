// A release build is a plain Windows app: no console window behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod add;
mod app;
mod content;
mod dialogs;
mod format;
mod logging;
mod player;
mod row;
mod settings;
mod sidebar;
mod theme;

use atlify_updater::AppUpdateConfig;
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use lytt_core::{Engine, Paths};

use crate::app::Lytt;

pub const APP_ID: &str = "com.atlify.lytt";
pub const MINISIGN_PUBLIC_KEY: &str = "";

#[allow(dead_code)]
pub fn update_config() -> AppUpdateConfig {
    AppUpdateConfig::for_atlify_app(
        "lytt",
        APP_ID,
        env!("CARGO_PKG_VERSION"),
        MINISIGN_PUBLIC_KEY,
    )
}

fn main() {
    let paths = match Paths::discover() {
        Ok(paths) => paths,
        Err(err) => {
            eprintln!("Lytt could not find a place for its data: {err:#}");
            std::process::exit(1);
        }
    };
    logging::init(&paths.data_dir.join("lytt.log"));
    log::info!("Lytt {} starting", env!("CARGO_PKG_VERSION"));

    let (engine, events) = match Engine::start(paths, true) {
        Ok(started) => started,
        Err(err) => {
            log::error!("could not start: {err:#}");
            std::process::exit(1);
        }
    };

    application().with_assets(assets::AllAssets).run(move |cx| {
        init(cx);
        // Stop downloads and helper programs when the app closes.
        let on_quit = engine.clone();
        cx.on_app_quit(move |_| {
            let engine = on_quit.clone();
            async move { engine.shutdown() }
        })
        .detach();
        theme::install(cx, engine.settings().theme);
        app::bind_keys(cx);

        // Closing the window ends the app.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1140.), px(760.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(860.), px(560.))),
            ..TitleBar::window_options()
        };
        let background = std::env::var_os("LYTT_BACKGROUND").is_some();
        let options = WindowOptions {
            focus: !background,
            ..options
        };
        let start_arg = std::env::var("LYTT_START").ok();
        let open_task = open_window(options, cx, |window, cx| {
            window.set_window_title("Lytt");
            cx.new(|cx| Lytt::new(engine, events, window, cx))
        });
        cx.spawn(async move |cx| {
            let opened = open_task.await;
            let (window, lytt) = match opened {
                Ok(opened) => opened,
                Err(err) => {
                    log::error!("could not open the window: {err:#}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            if let Some(start) = start_arg {
                cx.update(|cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        lytt.update(cx, |lytt, cx| lytt.start_at(&start, window, cx));
                    });
                });
            }
            if !background {
                cx.update(|cx| cx.activate(true));
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn updater_anchors_on_releases_atlify_com() {
        let cfg = super::update_config();
        assert_eq!(
            cfg.manifest_url,
            "https://releases.atlify.com/lytt/latest.json"
        );
        assert_eq!(cfg.app_id, "com.atlify.lytt");
    }
}
