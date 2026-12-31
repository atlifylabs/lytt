//! Wire protocol types for `/atlify/lytt/sync/1` (Postcard-encoded).

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical Iroh ALPN for Lytt peer-to-peer library & playback sync.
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncMessage {
    CatalogOffer {
        tracks: Vec<TrackMeta>,
        playlists: Vec<Playlist>,
        progress: Vec<PlaybackProgress>,
    },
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
    fn postcard_roundtrip() {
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
            playlists: vec![],
            progress: vec![PlaybackProgress {
                track_id: "t1".into(),
                position_ms: 42_000,
                completed: false,
                updated_at_ms: 1_700_000_000_000,
            }],
        };
        let bytes = encode(&msg).unwrap();
        assert_eq!(decode(&bytes).unwrap(), msg);
    }
}
