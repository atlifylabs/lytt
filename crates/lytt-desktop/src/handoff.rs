//! The direct connection mirrors a track and a position. Playback always
//! starts on the device where the listener chose to continue.
use crate::{
    app::Lytt,
    icons::{LyttIcon, icon},
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use lytt_core::{Episode, EpisodeId};
use lytt_sync::Playing;

#[derive(Default)]
pub(crate) struct Handoff {
    phone: Option<(Playing, Episode)>,
    capable: bool,
    reading: bool,
    taking: bool,
    offered: Option<EpisodeId>,
    endpoint: Option<String>,
}

impl Lytt {
    fn current_digest(&self) -> Option<String> {
        let track = self.player.current.as_ref()?;
        track.library.audio_id.clone().or_else(|| {
            self.episodes
                .iter()
                .find(|episode| episode.id == track.id)?
                .library
                .audio_id
                .clone()
        })
    }

    fn publish_player(&mut self) {
        if !self.player.view.paused || self.handoff.offered != self.player.id() {
            self.handoff.offered = None;
        }
        let view = &self.player.view;
        let local = self
            .current_digest()
            .filter(|_| !view.error && !view.buffering)
            .map(|id| Playing {
                id,
                position_ms: view.pos,
                duration_ms: view.total.max(view.pos),
                playing: !view.paused,
                offered: self.handoff.offered.is_some(),
            });
        if self.sync_node.publish_playback(local) {
            self.handoff.offered = None;
            self.player.yield_to_phone();
        }
    }

    pub(crate) fn update_players(&mut self, cx: &mut Context<Self>) {
        if self.handoff.endpoint != self.sync_status.active_peer_id {
            self.handoff = Handoff {
                endpoint: self.sync_status.active_peer_id.clone(),
                ..Default::default()
            };
            self.sync_node.publish_playback(None);
            cx.notify();
        }
        let Some(endpoint) = self.handoff.endpoint.clone() else {
            return;
        };
        self.publish_player();
        if self.handoff.reading || self.handoff.taking {
            return;
        }
        self.handoff.reading = true;
        let node = self.sync_node.clone();
        let rt = self.sync_rt.clone();
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let (capable, item) = cx
                .background_executor()
                .spawn(async move {
                    let reply = rt.block_on(node.peer_playback(None));
                    let item = reply
                        .as_ref()
                        .ok()
                        .and_then(Option::as_ref)
                        .and_then(|state| {
                            let track = engine
                                .library_store()
                                .track_by_audio_id(&state.id)
                                .ok()
                                .flatten()?;
                            Some((state.clone(), track))
                        });
                    (reply.is_ok(), item)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.handoff.endpoint.as_ref() != Some(&endpoint) {
                    return;
                }
                this.handoff.reading = false;
                if this.handoff.taking {
                    return;
                }
                let changed = this.handoff.capable != capable
                    || this.handoff.phone.as_ref().map(|v| &v.0) != item.as_ref().map(|v| &v.0);
                this.handoff.capable = capable;
                this.handoff.phone = item;
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn take_from_phone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.handoff.taking {
            return;
        }
        let Some((state, track)) = &self.handoff.phone else {
            return;
        };
        let id = track.id;
        let digest = state.id.clone();
        let endpoint = self.handoff.endpoint.clone();
        self.handoff.taking = true;
        cx.notify();
        let node = self.sync_node.clone();
        let rt = self.sync_rt.clone();
        cx.spawn_in(window, async move |this, cx| {
            let reply = cx
                .background_executor()
                .spawn(async move { rt.block_on(node.peer_playback(Some(&digest))) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.handoff.endpoint != endpoint {
                    return;
                }
                this.handoff.taking = false;
                this.handoff.phone = None;
                if let Ok(Some(state)) = reply {
                    this.player.continue_at(id, state.position_ms);
                    this.reload_episodes();
                } else {
                    window.push_notification(
                        Notification::new()
                            .message("Phone playback changed. Try again.")
                            .with_type(NotificationType::Error),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn offer_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.handoff.capable
            || self.player.view.error
            || self.player.view.buffering
            || self.current_digest().is_none()
        {
            return None;
        }
        let offered = self.handoff.offered.is_some();
        Some(
            Button::new("offer-to-phone")
                .xsmall()
                .ghost()
                .icon(icon(LyttIcon::Smartphone))
                .label(if offered {
                    "Open Lytt on phone"
                } else {
                    "Continue on phone"
                })
                .tooltip("Pause here and offer this position to the paired phone")
                .disabled(offered)
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.player.view.paused {
                        this.player.toggle();
                    }
                    this.handoff.offered = this.player.id();
                    this.publish_player();
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn phone_player(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (state, track) = self.handoff.phone.as_ref()?;
        if self.player.current.is_some() && (!self.player.view.paused || !state.playing) {
            return None;
        }
        let t = cx.theme();
        let can_start = self
            .player
            .catalog
            .availability(track)
            .preferred()
            .is_some();
        let status = if state.playing {
            "Playing on phone"
        } else {
            "Paused on phone"
        };
        let progress = state.position_ms as f32 / state.duration_ms.max(1) as f32 * 100.;
        Some(
            h_flex()
                .flex_none()
                .h(px(84.))
                .px_5()
                .gap_4()
                .border_t_1()
                .border_color(t.border)
                .bg(t.popover)
                .child(icon(LyttIcon::Smartphone).size_5())
                .child(
                    v_flex()
                        .w(px(205.))
                        .gap_1()
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_sm()
                                .child(track.title.clone()),
                        )
                        .child(div().text_xs().text_color(t.muted_foreground).child(status)),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .text_xs()
                        .child(crate::library::time(state.position_ms))
                        .child(
                            div()
                                .flex_1()
                                .child(Progress::new("phone-progress").small().value(progress)),
                        )
                        .child(crate::library::time(state.duration_ms)),
                )
                .child(
                    Button::new("take-from-phone")
                        .small()
                        .primary()
                        .label(if self.handoff.taking {
                            "Connecting…"
                        } else {
                            "Continue here"
                        })
                        .disabled(!can_start || self.handoff.taking)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.take_from_phone(window, cx)),
                        ),
                )
                .child(self.queue_toggle(cx))
                .into_any_element(),
        )
    }
}
