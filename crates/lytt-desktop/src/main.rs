// A release build is a plain Windows app: no console window behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod add;
mod app;
mod catalog;
mod content;
mod dialogs;
mod format;
mod handoff;
mod icons;
mod iroh_peer;
mod keys;
mod library;
#[cfg(test)]
mod library_tests;
mod logging;
mod player;
mod queue;
mod row;
mod search;
mod settings;
mod sidebar;
mod storage;
mod theme;
mod track_menu;

use std::sync::Arc;

use atlify_updater::AppUpdateConfig;
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use lytt_core::{Engine, Paths};
use lytt_sync::{LyttSyncNode, NoopStorageCallback};

use crate::app::Lytt;
use crate::iroh_peer::IrohPeerBridge;

pub const APP_ID: &str = "com.atlify.lytt";
pub const MINISIGN_PUBLIC_KEY: &str = include_str!("../../../release/minisign.pub").trim_ascii();

pub fn update_config() -> AppUpdateConfig {
    AppUpdateConfig::for_atlify_app(
        "lytt",
        APP_ID,
        env!("CARGO_PKG_VERSION"),
        MINISIGN_PUBLIC_KEY,
    )
}

fn desktop_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Lytt Desktop".to_string())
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

    let sync_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );

    let sync_dir = paths.data_dir.join("iroh");
    let sync_node = match LyttSyncNode::open(
        &sync_dir,
        None,
        desktop_device_name(),
        Arc::new(NoopStorageCallback),
    ) {
        Ok(node) => node,
        Err(err) => {
            log::error!("could not open Iroh sync node: {err:#}");
            std::process::exit(1);
        }
    };

    let direct_only = std::fs::read_to_string(sync_dir.join("direct_only"))
        .ok()
        .is_some_and(|s| s.trim() == "1");
    if let Err(err) = sync_rt.block_on(sync_node.start(direct_only)) {
        log::warn!("initial Iroh bind failed: {err:#}");
    }

    let peer_bridge = Arc::new(IrohPeerBridge::new(Arc::clone(&sync_rt), sync_node.clone()));
    let data_dir = paths.data_dir.clone();

    let (engine, events) = match Engine::start_with_peer(paths, true, Some(peer_bridge)) {
        Ok(started) => started,
        Err(err) => {
            log::error!("could not start: {err:#}");
            std::process::exit(1);
        }
    };

    application().with_assets(assets::AllAssets).run(move |cx| {
        init(cx);
        let on_quit = engine.clone();
        let quit_node = sync_node.clone();
        let quit_rt = Arc::clone(&sync_rt);
        cx.on_app_quit(move |_| {
            let engine = on_quit.clone();
            let node = quit_node.clone();
            let rt = Arc::clone(&quit_rt);
            async move {
                rt.block_on(node.stop());
                engine.shutdown();
            }
        })
        .detach();
        theme::install(cx, engine.settings().theme);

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
            cx.new(|cx| Lytt::new(engine, events, sync_node, sync_rt, data_dir, window, cx))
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
        assert_eq!(cfg.minisign_public_key.len(), 56);
        assert!(cfg.minisign_public_key.starts_with("RW"));
    }
}
