//! Local-first SQLite library, synced playlists, playback queue, and device handoff store
//! powered by `atlify-sync`.

use std::path::Path;

use atlify_sync::{SqliteMigration, open_and_migrate};
use lytt_proto::{
    AudioKind, PlaybackProgress, PlaybackQueue, PlaybackSession, Playlist, RepeatMode, TrackMeta,
};
use rusqlite::{Connection, params};
use thiserror::Error;

const MIGRATIONS: &[SqliteMigration] = &[
    SqliteMigration {
        version: 1,
        sql: "
            CREATE TABLE tracks (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                album TEXT NOT NULL,
                kind TEXT NOT NULL,
                duration_ms INTEGER NOT NULL,
                blob_hash BLOB NOT NULL,
                size_bytes INTEGER NOT NULL,
                mime_type TEXT NOT NULL
            );
            CREATE TABLE playback_progress (
                track_id TEXT PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                position_ms INTEGER NOT NULL,
                completed INTEGER NOT NULL DEFAULT 0,
                updated_at_ms INTEGER NOT NULL
            );
        ",
    },
    SqliteMigration {
        version: 2,
        sql: "
            CREATE TABLE playlists (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                track_ids_json TEXT NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );
            CREATE TABLE playback_queue (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                track_ids_json TEXT NOT NULL,
                current_index INTEGER NOT NULL,
                shuffle INTEGER NOT NULL DEFAULT 0,
                repeat_mode TEXT NOT NULL DEFAULT 'off',
                updated_at_ms INTEGER NOT NULL,
                updated_by_device TEXT NOT NULL
            );
            CREATE TABLE playback_session (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                active_track_id TEXT,
                position_ms INTEGER NOT NULL,
                is_playing INTEGER NOT NULL DEFAULT 0,
                speed_bps INTEGER NOT NULL DEFAULT 100,
                active_device_id TEXT NOT NULL,
                active_device_name TEXT NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );
        ",
    },
];

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sync/migration error: {0}")]
    Sync(#[from] atlify_sync::SyncError),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub struct LyttStore {
    conn: Connection,
}

impl LyttStore {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let conn = open_and_migrate(path, MIGRATIONS)?;
        Ok(Self { conn })
    }

    pub fn upsert_track(&self, t: &TrackMeta) -> Result<(), StoreError> {
        let kind = match t.kind {
            AudioKind::Music => "music",
            AudioKind::Podcast => "podcast",
        };
        self.conn.execute(
            "INSERT INTO tracks (id, title, artist, album, kind, duration_ms, blob_hash, size_bytes, mime_type)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               title = excluded.title,
               artist = excluded.artist,
               album = excluded.album,
               kind = excluded.kind,
               duration_ms = excluded.duration_ms,
               blob_hash = excluded.blob_hash,
               size_bytes = excluded.size_bytes,
               mime_type = excluded.mime_type",
            params![
                t.id,
                t.title,
                t.artist,
                t.album,
                kind,
                t.duration_ms as i64,
                &t.blob_hash[..],
                t.size_bytes as i64,
                t.mime_type,
            ],
        )?;
        Ok(())
    }

    /// Last-write-wins merge for per-track playback position across desktop and phone.
    pub fn merge_progress(&self, p: &PlaybackProgress) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO playback_progress (track_id, position_ms, completed, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(track_id) DO UPDATE SET
               position_ms = CASE WHEN excluded.updated_at_ms >= playback_progress.updated_at_ms THEN excluded.position_ms ELSE playback_progress.position_ms END,
               completed = CASE WHEN excluded.updated_at_ms >= playback_progress.updated_at_ms THEN excluded.completed ELSE playback_progress.completed END,
               updated_at_ms = MAX(playback_progress.updated_at_ms, excluded.updated_at_ms)",
            params![p.track_id, p.position_ms as i64, p.completed as i32, p.updated_at_ms as i64],
        )?;
        Ok(())
    }

    /// Last-write-wins merge for a shared playlist.
    pub fn merge_playlist(&self, pl: &Playlist) -> Result<(), StoreError> {
        let json = serde_json::to_string(&pl.track_ids)?;
        self.conn.execute(
            "INSERT INTO playlists (id, name, track_ids_json, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
               name = CASE WHEN excluded.updated_at_ms >= playlists.updated_at_ms THEN excluded.name ELSE playlists.name END,
               track_ids_json = CASE WHEN excluded.updated_at_ms >= playlists.updated_at_ms THEN excluded.track_ids_json ELSE playlists.track_ids_json END,
               updated_at_ms = MAX(playlists.updated_at_ms, excluded.updated_at_ms)",
            params![pl.id, pl.name, json, pl.updated_at_ms as i64],
        )?;
        Ok(())
    }

    /// Last-write-wins merge for the synced Up-Next playback queue.
    pub fn merge_queue(&self, q: &PlaybackQueue) -> Result<(), StoreError> {
        let json = serde_json::to_string(&q.track_ids)?;
        let repeat = match q.repeat {
            RepeatMode::Off => "off",
            RepeatMode::One => "one",
            RepeatMode::All => "all",
        };
        self.conn.execute(
            "INSERT INTO playback_queue (singleton, track_ids_json, current_index, shuffle, repeat_mode, updated_at_ms, updated_by_device)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(singleton) DO UPDATE SET
               track_ids_json = CASE WHEN excluded.updated_at_ms >= playback_queue.updated_at_ms THEN excluded.track_ids_json ELSE playback_queue.track_ids_json END,
               current_index = CASE WHEN excluded.updated_at_ms >= playback_queue.updated_at_ms THEN excluded.current_index ELSE playback_queue.current_index END,
               shuffle = CASE WHEN excluded.updated_at_ms >= playback_queue.updated_at_ms THEN excluded.shuffle ELSE playback_queue.shuffle END,
               repeat_mode = CASE WHEN excluded.updated_at_ms >= playback_queue.updated_at_ms THEN excluded.repeat_mode ELSE playback_queue.repeat_mode END,
               updated_by_device = CASE WHEN excluded.updated_at_ms >= playback_queue.updated_at_ms THEN excluded.updated_by_device ELSE playback_queue.updated_by_device END,
               updated_at_ms = MAX(playback_queue.updated_at_ms, excluded.updated_at_ms)",
            params![
                json,
                q.current_index as i64,
                q.shuffle as i32,
                repeat,
                q.updated_at_ms as i64,
                q.updated_by_device,
            ],
        )?;
        Ok(())
    }

    /// Last-write-wins merge for live desktop <-> phone listening session handoff.
    pub fn merge_session(&self, s: &PlaybackSession) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO playback_session (singleton, active_track_id, position_ms, is_playing, speed_bps, active_device_id, active_device_name, updated_at_ms)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(singleton) DO UPDATE SET
               active_track_id = CASE WHEN excluded.updated_at_ms >= playback_session.updated_at_ms THEN excluded.active_track_id ELSE playback_session.active_track_id END,
               position_ms = CASE WHEN excluded.updated_at_ms >= playback_session.updated_at_ms THEN excluded.position_ms ELSE playback_session.position_ms END,
               is_playing = CASE WHEN excluded.updated_at_ms >= playback_session.updated_at_ms THEN excluded.is_playing ELSE playback_session.is_playing END,
               speed_bps = CASE WHEN excluded.updated_at_ms >= playback_session.updated_at_ms THEN excluded.speed_bps ELSE playback_session.speed_bps END,
               active_device_id = CASE WHEN excluded.updated_at_ms >= playback_session.updated_at_ms THEN excluded.active_device_id ELSE playback_session.active_device_id END,
               active_device_name = CASE WHEN excluded.updated_at_ms >= playback_session.updated_at_ms THEN excluded.active_device_name ELSE playback_session.active_device_name END,
               updated_at_ms = MAX(playback_session.updated_at_ms, excluded.updated_at_ms)",
            params![
                s.active_track_id,
                s.position_ms as i64,
                s.is_playing as i32,
                s.speed_bps as i64,
                s.active_device_id,
                s.active_device_name,
                s.updated_at_ms as i64,
            ],
        )?;
        Ok(())
    }

    pub fn list_tracks(&self) -> Result<Vec<TrackMeta>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, artist, album, kind, duration_ms, blob_hash, size_bytes, mime_type
             FROM tracks ORDER BY artist, album, title",
        )?;
        let rows = stmt.query_map([], |r| {
            let hash_vec: Vec<u8> = r.get(6)?;
            let mut blob_hash = [0u8; 32];
            if hash_vec.len() == 32 {
                blob_hash.copy_from_slice(&hash_vec);
            }
            let kind = match r.get::<_, String>(4)?.as_str() {
                "podcast" => AudioKind::Podcast,
                _ => AudioKind::Music,
            };
            Ok(TrackMeta {
                id: r.get(0)?,
                title: r.get(1)?,
                artist: r.get(2)?,
                album: r.get(3)?,
                kind,
                duration_ms: r.get::<_, i64>(5)? as u64,
                blob_hash,
                size_bytes: r.get::<_, i64>(7)? as u64,
                mime_type: r.get(8)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn get_progress(&self, track_id: &str) -> Result<Option<PlaybackProgress>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id, position_ms, completed, updated_at_ms
             FROM playback_progress WHERE track_id = ?1",
        )?;
        let mut rows = stmt.query(params![track_id])?;
        if let Some(r) = rows.next()? {
            Ok(Some(PlaybackProgress {
                track_id: r.get(0)?,
                position_ms: r.get::<_, i64>(1)? as u64,
                completed: r.get::<_, i32>(2)? != 0,
                updated_at_ms: r.get::<_, i64>(3)? as u64,
            }))
        } else {
            Ok(None)
        }
    }

    pub fn get_queue(&self) -> Result<Option<PlaybackQueue>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT track_ids_json, current_index, shuffle, repeat_mode, updated_at_ms, updated_by_device
             FROM playback_queue WHERE singleton = 1",
        )?;
        let mut rows = stmt.query([])?;
        if let Some(r) = rows.next()? {
            let json: String = r.get(0)?;
            let repeat = match r.get::<_, String>(3)?.as_str() {
                "one" => RepeatMode::One,
                "all" => RepeatMode::All,
                _ => RepeatMode::Off,
            };
            Ok(Some(PlaybackQueue {
                track_ids: serde_json::from_str(&json)?,
                current_index: r.get::<_, i64>(1)? as u32,
                shuffle: r.get::<_, i32>(2)? != 0,
                repeat,
                updated_at_ms: r.get::<_, i64>(4)? as u64,
                updated_by_device: r.get(5)?,
            }))
        } else {
            Ok(None)
        }
    }

    pub fn get_session(&self) -> Result<Option<PlaybackSession>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT active_track_id, position_ms, is_playing, speed_bps, active_device_id, active_device_name, updated_at_ms
             FROM playback_session WHERE singleton = 1",
        )?;
        let mut rows = stmt.query([])?;
        if let Some(r) = rows.next()? {
            Ok(Some(PlaybackSession {
                active_track_id: r.get(0)?,
                position_ms: r.get::<_, i64>(1)? as u64,
                is_playing: r.get::<_, i32>(2)? != 0,
                speed_bps: r.get::<_, i64>(3)? as u16,
                active_device_id: r.get(4)?,
                active_device_name: r.get(5)?,
                updated_at_ms: r.get::<_, i64>(6)? as u64,
            }))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syncs_queue_playlists_and_cross_device_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let store = LyttStore::open(&dir.path().join("lytt.sqlite")).unwrap();
        store
            .upsert_track(&TrackMeta {
                id: "ep-1".into(),
                title: "Episode 1".into(),
                artist: "Show".into(),
                album: "Season 1".into(),
                kind: AudioKind::Podcast,
                duration_ms: 1_800_000,
                blob_hash: [3u8; 32],
                size_bytes: 20_000_000,
                mime_type: "audio/mpeg".into(),
            })
            .unwrap();

        // Desktop plays episode 1 to 01:30
        store
            .merge_queue(&PlaybackQueue {
                track_ids: vec!["ep-1".into(), "ep-2".into()],
                current_index: 0,
                shuffle: false,
                repeat: RepeatMode::Off,
                updated_at_ms: 2000,
                updated_by_device: "desktop".into(),
            })
            .unwrap();
        store
            .merge_session(&PlaybackSession {
                active_track_id: Some("ep-1".into()),
                position_ms: 90_000,
                is_playing: false,
                speed_bps: 125,
                active_device_id: "desktop".into(),
                active_device_name: "Linux Desktop".into(),
                updated_at_ms: 2000,
            })
            .unwrap();

        // Phone picks up and advances to 04:00 at t=3000; stale t=1500 update is ignored
        store
            .merge_session(&PlaybackSession {
                active_track_id: Some("ep-1".into()),
                position_ms: 240_000,
                is_playing: true,
                speed_bps: 125,
                active_device_id: "kompakt".into(),
                active_device_name: "Mudita Kompakt".into(),
                updated_at_ms: 3000,
            })
            .unwrap();
        store
            .merge_session(&PlaybackSession {
                active_track_id: Some("ep-1".into()),
                position_ms: 5_000,
                is_playing: false,
                speed_bps: 100,
                active_device_id: "old-laptop".into(),
                active_device_name: "Old".into(),
                updated_at_ms: 1500,
            })
            .unwrap();

        let s = store.get_session().unwrap().unwrap();
        assert_eq!(s.position_ms, 240_000);
        assert_eq!(s.active_device_name, "Mudita Kompakt");
        assert!(s.is_playing);
        assert_eq!(store.get_queue().unwrap().unwrap().track_ids.len(), 2);
    }
}
