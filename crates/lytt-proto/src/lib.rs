//! Wire protocol types for `/atlify/lytt/sync/1` (Postcard-encoded).
//! Supports QR pairing, mutual Iroh Ed25519 authentication, peer device storage
//! sync (listing, streaming audio files, playlists, playback progress), and
//! cross-device listening state.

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

/// Metadata for one audio or playlist file stored on the paired Kompakt/Android device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAudioFile {
    /// Relative path under internal storage (e.g. `Music/Show/track.mp3`).
    pub rel_path: String,
    pub size_bytes: u64,
    pub modified_at: Option<i64>,
}

/// Bidirectional stream RPC request over `/atlify/lytt/sync/1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireRequest {
    /// Pair this device using the one-time secret embedded in a signed `atlify1_` ticket.
    Pair {
        ticket_secret: Vec<u8>,
        device_name: String,
    },
    /// Liveness check and storage space query.
    Ping {
        device_name: String,
    },
    /// List all audio/playlist files under Music, Podcasts, and Audiobooks plus playback state JSON.
    ListFiles,
    /// Write a file (audio MP3, `.m3u8` playlist, or metadata JSON) under internal storage.
    PutFile {
        rel_path: String,
        bytes: Vec<u8>,
    },
    /// Remove a file under internal storage.
    DeleteFile {
        rel_path: String,
    },
    /// Read a file from internal storage (for streaming/fetching tracks back to desktop).
    GetFile {
        rel_path: String,
    },
    /// One aligned window of an immutable audio file. Append-only wire ABI.
    AudioPart {
        rel_path: String,
        index: u32,
        version: Option<AudioVersion>,
    },
    /// Request a bounded page of playable tracks. Never expose desktop paths.
    Catalog {
        offset: u32,
        revision: Option<[u8; 32]>,
    },
    /// Only a paired player may read the current position or claim the
    /// exact track the listener chose. This never starts remote playback.
    Playback {
        claim: Option<String>,
    },
    Storage {
        update: Option<StoragePlan>,
    },
    RemoveDownload {
        id: String,
        revision: u64,
    },
    // Append-only extensions. Older peers still understand Playback.
    Listening {
        known: u64,
    },
    PlayerControl(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoragePlan {
    pub device: String,
    pub revision: u64,
    pub automatic: bool,
    pub limit_mib: u32,
    pub backup_all: bool,
    pub manageable: bool,
    /// Local approval context. Empty when there is no active pairing or
    /// when sharing a plan with another player.
    #[serde(default)]
    pub pairing: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playing {
    pub id: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub playing: bool,
    pub offered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub ext: String,
    pub secs: Option<u32>,
    pub size: u64,
    pub category: u8,
    /// A phone can include its existing public audio path for progress matching.
    pub relative: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioVersion {
    pub size: u64,
    pub modified_ns: u64,
}

/// Bidirectional stream RPC response over `/atlify/lytt/sync/1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireResponse {
    PairResult {
        accepted: bool,
        device_name: String,
        error: Option<String>,
    },
    Pong {
        device_name: String,
        free_bytes: Option<u64>,
        total_bytes: Option<u64>,
    },
    Files {
        files: Vec<RemoteAudioFile>,
        state_json: Option<String>,
        free_bytes: Option<u64>,
        total_bytes: Option<u64>,
    },
    FileData {
        found: bool,
        bytes: Vec<u8>,
    },
    Ok,
    Error(String),
    AudioPart {
        version: AudioVersion,
        bytes: Vec<u8>,
    },
    Catalog {
        revision: [u8; 32],
        tracks: Vec<Listing>,
        more: bool,
    },
    /// Page zero already matches the requester's last complete snapshot.
    CatalogUnchanged,
    Playback(Option<Playing>),
    Storage(StoragePlan),
    Listening(String),
}

pub fn encode(msg: &SyncMessage) -> Result<Vec<u8>, ProtoError> {
    Ok(postcard::to_stdvec(msg)?)
}

pub fn decode(bytes: &[u8]) -> Result<SyncMessage, ProtoError> {
    Ok(postcard::from_bytes(bytes)?)
}

pub fn encode_request(req: &WireRequest) -> Result<Vec<u8>, ProtoError> {
    Ok(postcard::to_stdvec(req)?)
}

pub fn decode_request(bytes: &[u8]) -> Result<WireRequest, ProtoError> {
    Ok(postcard::from_bytes(bytes)?)
}

pub fn encode_response(resp: &WireResponse) -> Result<Vec<u8>, ProtoError> {
    Ok(postcard::to_stdvec(resp)?)
}

pub fn decode_response(bytes: &[u8]) -> Result<WireResponse, ProtoError> {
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

    #[test]
    fn wire_request_response_roundtrip() {
        let req = WireRequest::PutFile {
            rel_path: "Music/Test/song.mp3".into(),
            bytes: vec![1, 2, 3, 4],
        };
        assert_eq!(decode_request(&encode_request(&req).unwrap()).unwrap(), req);

        let resp = WireResponse::Pong {
            device_name: "Kompakt".into(),
            free_bytes: Some(12_000_000_000),
            total_bytes: Some(32_000_000_000),
        };
        assert_eq!(
            decode_response(&encode_response(&resp).unwrap()).unwrap(),
            resp
        );
    }
}
