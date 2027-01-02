//! The settings page: Iroh 1.7 P2P pairing, sync preferences, appearance, tools, and about.

use atlify_updater::{ErrorKind, UpdateStatus};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lytt_core::naming::format_bytes;
use lytt_core::{AudioQuality, ThemeChoice, ToolsActivity};

use crate::app::Lytt;
use crate::format;
use crate::icons::{LyttIcon, icon};
use crate::theme::MONO_FONT_FAMILY;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    General,
    Storage,
    Devices,
    Discover,
    Shortcuts,
}

/// In the dark theme both the thumb and the default checked track are
/// near white. Give the track contrast against both thumb and background.
pub(crate) fn setting_switch(id: impl Into<ElementId>, cx: &App) -> Switch {
    let control = Switch::new(id);
    if cx.theme().is_dark() {
        control.color(rgb(0x737373))
    } else {
        control
    }
}

impl Lytt {
    pub(crate) fn render_settings(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let iroh_section = self.iroh_sync_section(cx);
        let tools_section = self.tools_section(cx);
        let about_section = self.about_section(cx);
        let theme = cx.theme().clone();
        let settings = self.settings.clone();

        let library = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(settings.library_dir.display().to_string()),
            )
            .child(
                Button::new("change-library")
                    .small()
                    .label("Change…")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.choose_library_folder(window, cx)),
                    ),
            )
            .child(
                Button::new("open-library")
                    .ghost()
                    .small()
                    .icon(icon(LyttIcon::FolderOpen))
                    .tooltip("Open the folder")
                    .on_click(cx.listener(|this, _, _, cx| this.open_library_folder(cx))),
            );

        let quality = segmented(cx).children(
            [
                AudioQuality::High,
                AudioQuality::Standard,
                AudioQuality::Compact,
            ]
            .map(|quality| {
                let name = match quality {
                    AudioQuality::High => "High",
                    AudioQuality::Standard => "Standard",
                    AudioQuality::Compact => "Compact",
                };
                segment(name, settings.quality == quality)
                    .tooltip(quality.label())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.update_settings(window, cx, |s| s.quality = quality)
                    }))
            }),
        );

        let appearance = segmented(cx).children(
            [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark].map(|choice| {
                let name = match choice {
                    ThemeChoice::System => "System",
                    ThemeChoice::Light => "Light",
                    ThemeChoice::Dark => "Dark",
                };
                segment(name, settings.theme == choice).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.update_settings(window, cx, |s| s.theme = choice)
                    },
                ))
            }),
        );

        let toggle = |id: &'static str,
                      on: bool,
                      change: fn(&mut lytt_core::Settings, bool)|
         -> AnyElement {
            setting_switch(id, cx)
                .checked(on)
                .on_click(cx.listener(move |this, on: &bool, window, cx| {
                    let on = *on;
                    this.update_settings(window, cx, |s| change(s, on))
                }))
                .into_any_element()
        };

        let selected = self.settings_page;
        let mut tabs = h_flex().gap_1().px_5().pb_3();
        for (name, page) in [
            ("General", Page::General),
            ("Storage", Page::Storage),
            ("Devices", Page::Devices),
            ("Discover", Page::Discover),
            ("Shortcuts", Page::Shortcuts),
        ] {
            tabs = tabs.child(
                segment(name, selected == page)
                    .on_click(cx.listener(move |this, _, _, cx| this.preferences(page, cx))),
            );
        }
        let content = v_flex()
            .id(("settings-body", selected as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar();
        let inner = v_flex().px_6().py_5().gap_6().max_w(px(880.)).w_full();
        let panel = match selected {
            Page::General => inner
                .child(section("Appearance", cx).child(row(
                    "Theme",
                    "Light, dark, or whatever your system is using.",
                    appearance.into_any_element(),
                    false,
                    cx,
                )))
                .child(
                    section("On this computer", cx)
                        .when(settings.keep_local_copy, |section| {
                            section.child(row(
                                "Library folder",
                                "A new folder is used for new downloads; files already \
                                     downloaded stay where they are.",
                                library.into_any_element(),
                                true,
                                cx,
                            ))
                        })
                        .child(row(
                            "Audio quality",
                            "Used when audio has to be converted to MP3 (videos and songs). \
                                 Podcasts that are already MP3 are kept exactly as published.",
                            quality.into_any_element(),
                            false,
                            cx,
                        )),
                )
                .child(about_section),
            Page::Discover => inner
                .child(section("File names", cx).child(row(
                    "Date in front of episode titles",
                    "Titles become “2026-11-14 Episode name”, which keeps a show in \
                                 order in the library.",
                    toggle("date-prefix", settings.date_prefix_titles, |s, on| {
                        s.date_prefix_titles = on
                    }),
                    false,
                    cx,
                )))
                .child(section("YouTube", cx).child(row(
                    "Leave out Shorts",
                    "Channels list their full-length videos and live streams only.",
                    toggle("skip-shorts", settings.skip_shorts, |s, on| {
                        s.skip_shorts = on
                    }),
                    false,
                    cx,
                )))
                .child(tools_section),
            Page::Devices => inner.child(iroh_section).child(self.home_panel.clone()),
            Page::Storage => inner
                .child(self.render_storage(cx))
                .child(self.audio_panel.clone()),
            Page::Shortcuts => {
                let mut list = inner;
                for (label, actions) in [
                    (
                        "Playback",
                        vec![
                            ("Play or pause", "Space"),
                            ("Jump 10 seconds", "←  /  →"),
                            ("Change volume by 5%", "↑  /  ↓"),
                            ("Previous or next track", "+←  /  +→"),
                        ],
                    ),
                    (
                        "Library",
                        vec![
                            ("Search your library", "+K  /  +F"),
                            ("Move through search results", "↑  /  ↓"),
                            ("Play or open selected result", "Enter"),
                            ("Return from search", "Esc"),
                            ("Music, podcasts, audiobooks, playlists", "+1  –  +4"),
                            ("Show or hide queue", "+5"),
                            ("Discover", "+6"),
                            ("Add a source or track", "+N"),
                            ("Refresh sources", "+R  /  F5"),
                        ],
                    ),
                    (
                        "Lytt",
                        vec![("Settings", "+,"), ("Keyboard shortcuts", "+/  /  F1")],
                    ),
                ] {
                    let mut group = section(label, cx);
                    for (desc, key) in actions {
                        group = group.child(
                            h_flex()
                                .py_2()
                                .gap_2()
                                .justify_between()
                                .text_sm()
                                .child(desc)
                                .child(
                                    div()
                                        .rounded_md()
                                        .bg(theme.secondary)
                                        .px_2()
                                        .py_1()
                                        .text_xs()
                                        .child(key.replace("+", crate::keys::COMMAND)),
                                ),
                        );
                    }
                    list = list.child(group);
                }
                list.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("While typing, Space and arrow keys belong to the text field."),
                )
            }
        };
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .bg(theme.popover)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .px_6()
                            .py_4()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Settings"),
                    )
                    .child(tabs),
            )
            .child(content.child(panel))
    }

    fn iroh_sync_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let status = self.sync_status.clone();
        let peers = self.paired_peers.clone();
        let qr_path = self.pairing_qr_path.clone();
        let ticket = self.pairing_ticket.clone();
        let secs_left = self
            .pairing_expires_at_ms
            .saturating_sub(atlify_identity::now_epoch_ms())
            / 1000;
        let endpoint_id = status.endpoint_id.clone();
        let endpoint_short = if endpoint_id.len() > 20 {
            format!(
                "{}…{}",
                &endpoint_id[..12],
                &endpoint_id[endpoint_id.len() - 6..]
            )
        } else {
            endpoint_id.clone()
        };

        let status_dot = if status.connected_peers > 0 {
            rgb(0x22C55E).into()
        } else if !peers.is_empty() {
            theme.warning
        } else {
            theme.muted_foreground.opacity(0.45)
        };
        let status_label = if status.connected_peers > 0 {
            if status.direct_peers > 0 {
                "Connected · Direct P2P".to_string()
            } else {
                "Connected · Atlify Relay".to_string()
            }
        } else if !peers.is_empty() {
            if status.direct_only {
                "Listening · Local only".to_string()
            } else {
                "Waiting for phone".to_string()
            }
        } else {
            "Not paired".to_string()
        };

        let id_copied = self.copied_key == Some("desktop-id");
        let ticket_copied = self.copied_key == Some("pair-ticket");
        let endpoint_for_copy = endpoint_id.clone();

        section("Connected devices & apps", cx)
            .child(
                h_flex()
                    .py_3()
                    .gap_4()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(theme.border.opacity(0.6))
                    .child(
                        h_flex()
                            .gap_2p5()
                            .flex_1().min_w_0()
                            .items_center()
                            .child(div().flex_none().size(px(8.)).rounded_full().bg(status_dot))
                            .child(
                                v_flex().flex_1().min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_sm().truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(status_label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("Share your library with your phone. Downloads stay on the device you choose."),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_none()
                            .when(ticket.is_none(), |btns| {
                                btns.child(
                                    Button::new("pair-qr-btn")
                                        .primary()
                                        .small()
                                        .icon(icon(LyttIcon::QrCode))
                                        .label("Pair phone")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_pairing(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("paste-ticket-btn")
                                        .small()
                                        .label("Paste ticket")
                                        .on_click(cx.listener(|_this, _, window, cx| {
                                            let view = cx.entity().clone();
                                            crate::dialogs::prompt_text(
                                                window,
                                                cx,
                                                "Pair with phone ticket",
                                                "atlify1_…",
                                                "",
                                                "Pair",
                                                move |raw, window, cx| {
                                                    view.update(cx, |this, cx| {
                                                        this.pair_with_pasted_ticket(
                                                            raw, window, cx,
                                                        );
                                                    });
                                                },
                                            );
                                        })),
                                )
                            })
                            .when(ticket.is_some(), |btns| {
                                btns.child(
                                    Button::new("cancel-qr-btn")
                                        .small()
                                        .label("Cancel QR")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_pairing(cx);
                                        })),
                                )
                            }),
                    ),
            )
            .when_some(qr_path.zip(ticket), |sec, (path, ticket_str)| {
                let ticket_copy = ticket_str.clone();
                sec.child(
                    h_flex()
                        .my_3()
                        .p_4()
                        .gap_5()
                        .items_center()
                        .rounded(theme.radius_lg)
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .child(
                            div()
                                .p_2()
                                .rounded(px(8.))
                                .bg(rgb(0xFFFFFF))
                                .flex_none()
                                .child(img(path).w(px(196.)).h(px(196.))),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Scan with Lytt on your phone"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Open Lytt -> Settings -> Computer -> Scan desktop QR on your phone."),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("Expires in {secs_left}s")),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .pt_1()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .px_2()
                                                .py_1()
                                                .rounded(px(4.))
                                                .bg(theme.muted)
                                                .font_family(MONO_FONT_FAMILY)
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(ticket_str),
                                        )
                                        .child(
                                            Button::new("copy-pair-ticket")
                                                .ghost()
                                                .xsmall()
                                                .icon(icon(if ticket_copied {
                                                    LyttIcon::Check
                                                } else {
                                                    LyttIcon::Copy
                                                }))
                                                .tooltip("Copy pairing ticket")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.copy_with_feedback(
                                                        "pair-ticket",
                                                        ticket_copy.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        ),
                )
            })
            .child(row(
                "Local / direct only",
                "Disable relay servers and connect only directly over your local network.",
                setting_switch("iroh-direct-only", cx)
                    .checked(status.direct_only)
                    .on_click(cx.listener(|this, on: &bool, window, cx| {
                        this.toggle_direct_only(*on, window, cx);
                    }))
                    .into_any_element(),
                false,
                cx,
            ))
            .child(row(
                "Desktop Endpoint ID",
                "Cryptographic Ed25519 identity of this computer on Iroh.",
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(endpoint_short),
                    )
                    .child(
                        Button::new("copy-desktop-id")
                            .ghost()
                            .xsmall()
                            .icon(icon(if id_copied {
                                LyttIcon::Check
                            } else {
                                LyttIcon::Copy
                            }))
                            .tooltip("Copy endpoint ID")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.copy_with_feedback(
                                    "desktop-id",
                                    endpoint_for_copy.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element(),
                false,
                cx,
            ))
            .when(!peers.is_empty(), |sec| {
                let mut list = v_flex().py_2().gap_1();
                for peer in peers {
                    let pid = peer.endpoint_id.clone();
                    let short_id = if pid.len() > 16 {
                        format!("{}…", &pid[..12])
                    } else {
                        pid.clone()
                    };
                    let is_online = status
                        .active_peer_id
                        .as_deref()
                        .is_some_and(|a| a == peer.endpoint_id);
                    list = list.child(
                        h_flex()
                            .py_1p5()
                            .gap_3()
                            .items_center()
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(if is_online {
                                        Hsla::from(rgb(0x22C55E))
                                    } else {
                                        theme.muted_foreground.opacity(0.4)
                                    }),
                            )
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Phone"))
                            .child(
                                div()
                                    .flex_1()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(short_id),
                            )
                            .child(
                                Button::new(SharedString::from(format!("revoke-{pid}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon(LyttIcon::Unlink))
                                    .tooltip("Unlink device")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.revoke_peer(pid.clone(), window, cx);
                                    })),
                            ),
                    );
                }
                sec.child(list)
            })
            .into_any_element()
    }

    fn tools_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let tools = self.tools.clone();
        let working = !matches!(self.tools_activity, ToolsActivity::Idle);

        let line = |name: &'static str, purpose: &'static str, state: Option<String>| {
            let ok = state.is_some();
            h_flex()
                .gap_3()
                .items_center()
                .py_1p5()
                .child(
                    icon(if ok { LyttIcon::Check } else { LyttIcon::Minus })
                        .size_4()
                        .text_color(if ok {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        }),
                )
                .child(div().w(px(84.)).text_sm().child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(purpose),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(state.unwrap_or_else(|| "Not installed".to_string())),
                )
        };

        let activity = match &self.tools_activity {
            ToolsActivity::Idle => None,
            ToolsActivity::Working { label, done, total } => {
                let value = format::percent(*done, *total);
                let detail = match total {
                    Some(total) => format!(
                        "{label}  ·  {} of {}",
                        format_bytes(*done),
                        format_bytes(*total)
                    ),
                    None => label.clone(),
                };
                Some(
                    v_flex()
                        .gap_1p5()
                        .pt_2()
                        .child(
                            Progress::new("tools-progress")
                                .small()
                                .map(|bar| match value {
                                    Some(value) => bar.value(value),
                                    None => bar.loading(true),
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(detail),
                        ),
                )
            }
        };

        section("Helper tools", cx)
            .child(
                v_flex()
                    .py_3()
                    .gap_0p5()
                    .child(
                        div()
                            .pb_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(
                                "Lytt uses these free tools behind the scenes for video sites. \
                             RSS podcasts and Iroh device sync need none of them.",
                            ),
                    )
                    .child(line(
                        "yt-dlp",
                        "Reads video sites such as YouTube",
                        tools.ytdlp.clone(),
                    ))
                    .child(line(
                        "ffmpeg",
                        "Converts audio to MP3",
                        tools.ffmpeg.then(|| "Installed".to_string()),
                    ))
                    .child(line(
                        "JavaScript",
                        "Needed by yt-dlp for YouTube",
                        tools.js_runtime.clone(),
                    ))
                    .children(activity)
                    .child(
                        h_flex()
                            .gap_2()
                            .pt_3()
                            .when(!tools.media_ready(), |buttons| {
                                buttons.child(
                                    Button::new("setup-tools")
                                        .small()
                                        .primary()
                                        .label("Install what's missing")
                                        .disabled(working)
                                        .on_click(
                                            cx.listener(|this, _, _, _| this.engine.setup_tools()),
                                        ),
                                )
                            })
                            .when(tools.ytdlp.is_some(), |buttons| {
                                buttons.child(
                                    Button::new("update-ytdlp")
                                        .small()
                                        .label("Update yt-dlp")
                                        .tooltip("Do this if video downloads start failing")
                                        .disabled(working)
                                        .on_click(
                                            cx.listener(|this, _, _, _| this.engine.update_ytdlp()),
                                        ),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn about_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let status = self.updater.read(cx).status();
        let manual =
            !atlify_updater::can_self_update() || atlify_updater::requires_manual_download(status);
        let (label, busy) = match status {
            _ if manual => ("View releases", false),
            UpdateStatus::Checking => ("Checking…", true),
            UpdateStatus::Available(_) => ("Install update", false),
            UpdateStatus::Downloading { .. } => ("Cancel", false),
            UpdateStatus::Installing => ("Installing…", true),
            UpdateStatus::Staged(_) => ("Restart Lytt", false),
            UpdateStatus::Errored(_) => ("Try again", false),
            _ => ("Check for updates", false),
        };
        let summary = match status {
            _ if manual => "Download updates manually".to_string(),
            UpdateStatus::Idle | UpdateStatus::Checking => "Software updates".to_string(),
            UpdateStatus::Errored(error) => match error.kind() {
                ErrorKind::Verification => "Signature verification failed",
                ErrorKind::Network => "Could not reach the update server",
                ErrorKind::Metadata => "Update information unavailable",
                _ => "Update failed",
            }
            .to_string(),
            _ => atlify_updater::status_summary(status, env!("CARGO_PKG_VERSION")),
        };

        section("About", cx)
            .child(
                h_flex()
                    .py_3()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(concat!(
                                "Lytt v",
                                env!("CARGO_PKG_VERSION"),
                                "  ·  Apache-2.0"
                            )),
                    )
                    .child(
                        Button::new("lytt-github")
                            .ghost()
                            .xsmall()
                            .icon(icon(LyttIcon::GitHub))
                            .label("atlifylabs/lytt")
                            .on_click(|_, _, cx| cx.open_url("https://github.com/atlifylabs/lytt")),
                    ),
            )
            .child(
                h_flex()
                    .py_3()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(summary),
                    )
                    .child(
                        Button::new("lytt-update")
                            .small()
                            .label(label)
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.update_action(cx))),
                    ),
            )
            .into_any_element()
    }

    fn update_action(&mut self, cx: &mut Context<Self>) {
        let status = self.updater.read(cx).status().clone();
        if !atlify_updater::can_self_update() || atlify_updater::requires_manual_download(&status) {
            cx.open_url(&crate::update_config().releases_url);
            return;
        }
        self.updater.update(cx, |updater, cx| match status {
            UpdateStatus::Available(_) => updater.download_and_install(cx),
            UpdateStatus::Downloading { .. } => updater.cancel(cx),
            UpdateStatus::Staged(_) => updater.restart(cx),
            UpdateStatus::Checking | UpdateStatus::Installing => {}
            _ => updater.check(cx),
        });
    }
}

/// The track that holds a row of either/or choices.
fn segmented(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .p_0p5()
        .gap_0p5()
        .rounded(theme.radius)
        .bg(theme.muted)
        .border_1()
        .border_color(theme.border)
}

/// One choice in a [`segmented`] control: filled when chosen.
fn segment(name: &'static str, chosen: bool) -> Button {
    let button = Button::new(name).small().label(name);
    if chosen { button } else { button.ghost() }
}

/// A titled group of settings.
pub(crate) fn section(title: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    let title = title.into();
    v_flex().child(
        div()
            .pb_1p5()
            .border_b_1()
            .border_color(theme.border)
            .child(crate::theme::mono_eyebrow(title, cx)),
    )
}

/// One setting: what it is on the left, its control on the right (or
/// underneath, for wide controls).
pub(crate) fn row(
    title: &'static str,
    description: &'static str,
    control: AnyElement,
    stacked: bool,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(div().text_sm().child(title))
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(description),
        );
    let base = div()
        .py_3()
        .border_b_1()
        .border_color(theme.border.opacity(0.6));
    if stacked {
        base.flex().flex_col().gap_2().child(text).child(control)
    } else {
        base.flex()
            .items_center()
            .gap_6()
            .child(text)
            .child(div().flex_none().child(control))
    }
}
