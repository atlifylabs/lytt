//! Local-first SQLite library & playback state store powered by `atlify-sync`.

use std::path::Path;

use atlify_sync::{SqliteMigration, open_and_migrate};
use lytt_proto::{AudioKind, PlaybackProgress, TrackMeta};
use rusqlite::{Connection, params};
use thiserror::Error;

const MIGRATIONS: &[SqliteMigration] = &[SqliteMigration {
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
}];

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sync/migration error: {0}")]
    Sync(#[from] atlify_sync::SyncError),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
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

    /// Last-write-wins merge for playback position across phone and desktop peers.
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_tracks_and_merges_newer_playback_progress() {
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

        store
            .merge_progress(&PlaybackProgress {
                track_id: "ep-1".into(),
                position_ms: 90_000,
                completed: false,
                updated_at_ms: 2000,
            })
            .unwrap();
        // Older timestamp must not clobber newer playback cursor
        store
            .merge_progress(&PlaybackProgress {
                track_id: "ep-1".into(),
                position_ms: 10_000,
                completed: false,
                updated_at_ms: 1000,
            })
            .unwrap();

        let p = store.get_progress("ep-1").unwrap().unwrap();
        assert_eq!(p.position_ms, 90_000);
        assert_eq!(store.list_tracks().unwrap().len(), 1);
    }
}
