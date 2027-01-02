//! Ephemeral, content-addressed handoff over an existing paired connection.
//! Neither player accepts a remote file path, title, or play command.
use super::*;
use anyhow::ensure;
use std::time::Instant;

#[derive(Default)]
pub(super) struct Live {
    state: Option<(Playing, Instant)>,
    session: u64,
    pause: Option<String>,
}

pub(super) fn valid(s: &Playing) -> bool {
    s.id.len() == 64
        && s.id.bytes().all(|b| b.is_ascii_hexdigit())
        && s.position_ms <= s.duration_ms
        && s.duration_ms <= u32::MAX as u64
}

impl Live {
    pub(super) fn current(&self) -> (u64, Option<Playing>) {
        (
            self.session,
            self.state
                .as_ref()
                .filter(|(_, t)| t.elapsed() <= Duration::from_secs(5))
                .map(|(p, _)| p.clone()),
        )
    }
    pub(super) fn using(&self, id: &str) -> bool {
        self.state.as_ref().is_some_and(|(track, stamp)| {
            track.id == id && track.playing && stamp.elapsed() <= Duration::from_secs(8)
        })
    }
    pub(super) fn respond(&mut self, claim: Option<String>) -> WireResponse {
        let Some((state, updated)) = &self.state else {
            return WireResponse::Playback(None);
        };
        if updated.elapsed() > Duration::from_secs(8) {
            return WireResponse::Playback(None);
        }
        if let Some(id) = claim {
            if state.id != id || self.pause.is_some() {
                return WireResponse::Error("track changed".into());
            }
            self.pause = Some(id);
        }
        WireResponse::Playback(Some(state.clone()))
    }
}

impl LyttSyncNode {
    /// Called on the player's own clock. A request to transfer a previous
    /// track must never pause a newly selected track.
    pub fn publish_playback(&self, local: Option<Playing>) -> bool {
        let mut live = self.inner.playback.lock().unwrap();
        let pause = live.pause.take().filter(|_| {
            live.state
                .as_ref()
                .is_some_and(|(_, updated)| updated.elapsed() <= Duration::from_secs(8))
        });
        let mut current = local.filter(valid);
        let claimed = current
            .as_ref()
            .is_some_and(|s| Some(&s.id) == pause.as_ref());
        if claimed {
            current = None;
        }
        if live.current().1.as_ref().map(|p| &p.id) != current.as_ref().map(|p| &p.id) {
            live.session = listening::nonce();
        }
        live.state = current.map(|s| (s, Instant::now()));
        claimed
    }

    pub async fn peer_playback(&self, claim: Option<&str>) -> Result<Option<Playing>> {
        let peer = self
            .status()
            .active_peer_id
            .context("no connected player")?;
        let (active, conn) = self.active_connection().await?;
        ensure!(
            active == peer && self.inner.is_paired(&active),
            "player changed"
        );
        let request = WireRequest::Playback {
            claim: claim.map(str::to_owned),
        };
        let response =
            tokio::time::timeout(Duration::from_secs(3), send_rpc(&conn, &request)).await??;
        ensure!(
            self.inner.is_paired(&peer) && self.status().active_peer_id.as_ref() == Some(&peer)
        );
        let WireResponse::Playback(state) = response else {
            bail!("player unavailable")
        };
        ensure!(state.as_ref().is_none_or(valid));
        if let Some(id) = claim {
            ensure!(state.as_ref().is_some_and(|s| s.id == id), "track changed");
        }
        Ok(state)
    }
}
