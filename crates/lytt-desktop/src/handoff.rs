//! The selected output owns transport. Either player can edit the shared queue.
use crate::app::Lytt;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::*;
use lytt_core::{Episode, EpisodeId};
use lytt_sync::{
    Playing,
    listening::{Control, EpisodeCard, Snapshot},
};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Handoff {
    reading: bool,
    pub taking: bool,
    endpoint: Option<String>,
    seen: u64,
    last: Option<Instant>,
    tick: Option<Instant>,
}

impl Handoff {
    pub fn catalog_changed(&mut self) {
        self.seen = 0;
    }
}
fn episode_key(e: &Episode) -> String {
    blake3::hash(format!("episode:{}:{}", e.id, e.guid).as_bytes())
        .to_hex()
        .to_string()
}
pub fn episode_card(e: Episode) -> EpisodeCard {
    EpisodeCard {
        id: episode_key(&e),
        title: e.title.chars().take(192).collect(),
        show: e.show.chars().take(128).collect(),
        secs: e.duration_secs.unwrap_or(0),
        published: e.published_at.unwrap_or(0),
        status: e.state.as_str().into(),
    }
}

impl Lytt {
    fn publish_player(&mut self) {
        let view = &self.player.view;
        let local = self
            .player
            .current
            .as_ref()
            // A seek drains the decoder temporarily. Publishing an empty
            // player here would revoke the live session between seek and pause.
            .filter(|_| self.player.remote.is_none() && !view.error)
            .and_then(|track| {
                let id = track
                    .library
                    .audio_id
                    .clone()
                    .or_else(|| self.engine.episode(track.id)?.library.audio_id)?;
                Some(Playing {
                    id,
                    position_ms: view.pos,
                    duration_ms: view.total.max(view.pos),
                    playing: !view.paused,
                    offered: false,
                })
            });
        self.sync_node.publish_stream(local.as_ref().map(|p| {
            lytt_sync::listening::StreamInfo {
                id: p.id.clone(),
                source: match view.source {
                    _ if view.buffering => "loading",
                    Some(atlify_heim::files::Source::Home) => "heim",
                    Some(atlify_heim::files::Source::Peer) => "peer",
                    _ => "local",
                }
                .into(),
                ranges: view.buffered.clone(),
            }
        }));
        if self.sync_node.publish_playback(local) {
            self.player.yield_to_phone();
        }
    }
    fn receive_action(&mut self, cmd: Control) -> bool {
        if cmd.kind == "episode" {
            let Ok(items) = self.engine.library_store().podcast_cards() else {
                return false;
            };
            if let Some(e) = items.into_iter().find(|e| {
                episode_key(e) == cmd.id
                    && matches!(
                        e.state,
                        lytt_core::EpisodeState::Available | lytt_core::EpisodeState::Failed
                    )
            }) {
                self.engine.download(e.id);
                return true;
            }
            return false;
        }
        if self.player.remote.is_some() || self.player.current.is_none() {
            return false;
        }
        match cmd.kind.as_str() {
            "take" => self.player.yield_to_phone(),
            "pause" | "play" => {
                if self.player.view.paused == (cmd.kind == "play") {
                    self.player.toggle()
                }
            }
            "seek" => self.player.seek(cmd.position),
            "next" => self.player.step(1, false),
            "previous" => self.player.step(-1, false),
            "select" => {
                let Ok(Some(track)) = self.engine.library_store().track_by_audio_id(&cmd.id) else {
                    return false;
                };
                if self
                    .player
                    .catalog
                    .availability(&track)
                    .preferred()
                    .is_none()
                {
                    return false;
                }
                if let Some(q) = cmd.queue {
                    if self.sync_node.edit_lineup(q.clone()).is_err() {
                        return false;
                    }
                    self.player.apply_lineup(&q);
                }
                self.player.start(track.id);
            }
            _ => return false,
        }
        true
    }

    fn update_library_state(&mut self, view: &Snapshot) {
        // Ignore an in-flight reply if a local edit has already superseded it.
        if self.sync_node.local_listening(view.revision).revision != view.revision {
            return;
        }
        if let Some(q) = &view.queue {
            self.player.apply_lineup(q);
        }
        if let Some(likes) = &view.likes {
            let db = self.engine.library_store();
            let mut changed = false;
            if let Ok(items) = db.library() {
                for track in items {
                    let Some(key) = &track.library.audio_id else {
                        continue;
                    };
                    match likes.get(key) {
                        Some(&value) if value != track.library.liked => {
                            if db.set_liked(track.id, value).is_ok() {
                                changed = true;
                            }
                        }
                        None if track.library.liked => {
                            let _ = self.sync_node.like(key, true);
                        }
                        _ => {}
                    }
                }
            }
            if changed {
                self.panel.invalidate(None);
                self.reload_episodes();
            }
        }
        // Retry missing tracks on the next catalog event. Avoid reloading an
        // entire library on each clock tick when a track is offline.
        if !self.player.dirty {
            self.handoff.seen = view.revision;
        }
    }
    fn apply_player(&mut self, view: Snapshot) {
        self.update_library_state(&view);
        let Some(state) = view.now else {
            self.player.disconnect();
            return;
        };
        // When two independent sessions meet, prefer playing over paused and
        // break ties on the computer. Both ends make the same decision.
        if self.player.remote.is_none()
            && self.player.current.is_some()
            && !self.player.view.error
            && (!self.player.view.paused || !state.playing)
        {
            return;
        }
        let track = self
            .player
            .current
            .as_ref()
            .filter(|t| t.library.audio_id.as_ref() == Some(&state.id))
            .cloned()
            .or_else(|| {
                self.engine
                    .library_store()
                    .track_by_audio_id(&state.id)
                    .ok()
                    .flatten()
            });
        if let Some(track) = track {
            self.player.mirror(view.peer, view.token, &state, track);
            if let Some(info) = view.stream {
                self.player.view.buffered = info.ranges;
                self.player.view.source = Some(match info.source.as_str() {
                    "heim" => atlify_heim::files::Source::Home,
                    "peer" => atlify_heim::files::Source::Peer,
                    _ => atlify_heim::files::Source::Local,
                });
            }
        } else {
            self.player.disconnect();
        }
    }

    pub(crate) fn update_players(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .player
            .failed_command
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            window.push_notification(
                Notification::new()
                    .message("Couldn’t control the phone. Check the connection and try again.")
                    .with_type(NotificationType::Error),
                cx,
            );
        }
        if self.handoff.endpoint != self.sync_status.active_peer_id {
            self.player.disconnect();
            self.handoff = Handoff {
                endpoint: self.sync_status.active_peer_id.clone(),
                ..Default::default()
            };
            self.sync_node.publish_playback(None);
            cx.notify();
        }
        self.publish_player();
        if let Some((serial, cmd)) = self.sync_node.next_control() {
            let ok = self.receive_action(cmd);
            self.publish_player();
            self.sync_node.complete_control(serial, ok);
            cx.notify();
        }
        if self.handoff.reading
            || self.handoff.taking
            || self
                .handoff
                .tick
                .is_some_and(|t| t.elapsed() < Duration::from_millis(440))
        {
            return;
        }
        self.handoff.tick = Some(Instant::now());
        self.player.flush();
        let seen = self.handoff.seen;
        let Some(endpoint) = self.handoff.endpoint.clone() else {
            let view = self.sync_node.local_listening(seen);
            if view.revision != seen {
                self.update_library_state(&view);
                cx.notify();
            }
            return;
        };
        let Some(sequence) = self.player.settled_sequence() else {
            return;
        };
        self.handoff.reading = true;
        let node = self.sync_node.clone();
        let rt = self.sync_rt.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { rt.block_on(node.listening(seen)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.handoff.endpoint.as_ref() != Some(&endpoint) {
                    return;
                }
                this.handoff.reading = false;
                if this.handoff.taking || this.player.settled_sequence() != Some(sequence) {
                    return;
                }
                match result {
                    Ok(view) => {
                        this.handoff.last = Some(Instant::now());
                        this.apply_player(view);
                    }
                    Err(_)
                        if this
                            .handoff
                            .last
                            .is_none_or(|t| t.elapsed() > Duration::from_secs(5)) =>
                    {
                        this.player.disconnect()
                    }
                    Err(_) => return,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn take_from_phone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((endpoint, token)) = self.player.remote.clone() else {
            return;
        };
        let Some(track) = self.player.current.as_ref() else {
            return;
        };
        if self.handoff.taking
            || self
                .player
                .catalog
                .availability(track)
                .preferred()
                .is_none()
        {
            return;
        }
        let id: EpisodeId = track.id;
        self.handoff.taking = true;
        let node = self.sync_node.clone();
        let rt = self.sync_rt.clone();
        let peer = endpoint.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(node.command(
                        &peer,
                        Control {
                            kind: "take".into(),
                            token,
                            ..Default::default()
                        },
                    ))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.handoff.endpoint.as_ref() != Some(&endpoint) {
                    return;
                }
                this.handoff.taking = false;
                if let Ok(Some(state)) = result {
                    this.player.continue_at(id, state.position_ms);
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
}
