//! Wire protocol types for `/atlify/lytt/sync/1` (Postcard-encoded).
//! Supports full cross-device audio listening: synced catalog, playlists,
//! playback queues, per-track progress, and live device handoff sessions.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical Iroh ALPN for Lytt peer-to-peer library, queue, and playback sync.
pub const SYNC_ALPN: &[u8] = b"/atlify/lytt/sync/1";

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("wire codec error: {0}")]
    Codec(#[from] postcard::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioKind {
    Music,
    Podcast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    One,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackMeta {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub kind: AudioKind,
    pub duration_ms: u64,
    pub blob_hash: [u8; 32],
    pub size_bytes: u64,
    pub mime_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub track_ids: Vec<String>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackProgress {
    pub track_id: String,
    pub position_ms: u64,
    pub completed: bool,
    pub updated_at_ms: u64,
}

/// Shared playback queue synchronized across desktop, phone, and optional Heim home node.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlaybackQueue {
    pub track_ids: Vec<String>,
    pub current_index: u32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub updated_at_ms: u64,
    pub updated_by_device: String,
}

/// Active listening session enabling instant handoff between desktop and phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSession {
    pub active_track_id: Option<String>,
    pub position_ms: u64,
    pub is_playing: bool,
    /// Playback speed in basis points (100 = 1.00x, 125 = 1.25x, 150 = 1.50x).
    pub speed_bps: u16,
    pub active_device_id: String,
    pub active_device_name: String,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncMessage {
    CatalogOffer {
        tracks: Vec<TrackMeta>,
        playlists: Vec<Playlist>,
        progress: Vec<PlaybackProgress>,
        queue: Option<PlaybackQueue>,
        session: Option<PlaybackSession>,
    },
    UpdateQueue(PlaybackQueue),
    HandoffSession(PlaybackSession),
    RequestBlobs {
        hashes: Vec<[u8; 32]>,
    },
    Ack {
        received_tracks: u32,
    },
}

pub fn encode(msg: &SyncMessage) -> Result<Vec<u8>, ProtoError> {
    Ok(postcard::to_stdvec(msg)?)
}

pub fn decode(bytes: &[u8]) -> Result<SyncMessage, ProtoError> {
    Ok(postcard::from_bytes(bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postcard_roundtrip_with_queue_and_handoff() {
        let msg = SyncMessage::CatalogOffer {
            tracks: vec![TrackMeta {
                id: "t1".into(),
                title: "Fjord".into(),
                artist: "Nord".into(),
                album: "Stillness".into(),
                kind: AudioKind::Music,
                duration_ms: 215_000,
                blob_hash: [7u8; 32],
                size_bytes: 4_200_000,
                mime_type: "audio/mpeg".into(),
            }],
            playlists: vec![Playlist {
                id: "pl-1".into(),
                name: "Evening Walk".into(),
                track_ids: vec!["t1".into()],
                updated_at_ms: 1_700_000_000_000,
            }],
            progress: vec![PlaybackProgress {
                track_id: "t1".into(),
                position_ms: 42_000,
                completed: false,
                updated_at_ms: 1_700_000_000_000,
            }],
            queue: Some(PlaybackQueue {
                track_ids: vec!["t1".into()],
                current_index: 0,
                shuffle: false,
                repeat: RepeatMode::All,
                updated_at_ms: 1_700_000_000_100,
                updated_by_device: "desktop-1".into(),
            }),
            session: Some(PlaybackSession {
                active_track_id: Some("t1".into()),
                position_ms: 42_000,
                is_playing: true,
                speed_bps: 100,
                active_device_id: "desktop-1".into(),
                active_device_name: "Linux Desktop".into(),
                updated_at_ms: 1_700_000_000_200,
            }),
        };
        let bytes = encode(&msg).unwrap();
        assert_eq!(decode(&bytes).unwrap(), msg);
    }
}
