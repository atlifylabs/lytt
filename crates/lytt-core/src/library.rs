//! The library contains audio the user chose, independent of the discovery feed.
use crate::{
    Episode, EpisodeId, naming,
    store::{Store, now},
    tags,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, params};
use std::{fs, io, path::Path, time::UNIX_EPOCH};
use tempfile::NamedTempFile;

pub fn artist_key(artist: &str) -> String {
    let key = artist
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    match key.as_str() {
        "unknown artist" | "unknown" | "various artists" | "library" | "<unknown>" => String::new(),
        _ => key,
    }
}

impl Store {
    /// An explicit track choice wins over the artist default. Resetting either
    /// layer reveals the original metadata without changing a file or feed.
    pub fn set_category(&self, id: EpisodeId, artist: bool, category: Option<u8>) -> Result<()> {
        ensure!(category.is_none_or(|v| v <= 2), "Unknown category");
        if artist {
            let track = self.episode(id)?.context("Unknown track")?;
            let key = artist_key(track.by());
            ensure!(!key.is_empty(), "Artist is unknown");
            if let Some(kind) = category {
                self.conn().execute(
                    "INSERT INTO artist_categories VALUES(?1,?2)
                    ON CONFLICT(artist) DO UPDATE SET category=excluded.category",
                    params![key, kind],
                )?;
            } else {
                self.conn()
                    .execute("DELETE FROM artist_categories WHERE artist=?", [key])?;
            }
        } else {
            ensure!(
                self.conn().execute(
                    "UPDATE episodes SET category_override=?1 WHERE id=?2",
                    params![category, id]
                )? == 1,
                "Unknown track"
            );
        }
        Ok(())
    }
}

pub fn audio_ext(path: &Path) -> Option<&str> {
    let ext = path.extension()?.to_str()?;
    [
        "mp3", "m4a", "m4b", "aac", "wav", "ogg", "flac", "mp4", "alac",
    ]
    .into_iter()
    .find(|k| ext.eq_ignore_ascii_case(k))
}
pub fn file_stamp(path: &Path) -> Result<String> {
    let m = path.metadata()?;
    ensure!(m.is_file(), "expected audio file");
    Ok(format!(
        "{}:{}",
        m.len(),
        m.modified()?.duration_since(UNIX_EPOCH)?.as_nanos()
    ))
}

pub struct TrackInfo<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub secs: Option<u32>,
    pub size: u64,
    pub digest: &'a str,
    pub category: u8,
}

/// The source path is never sent to another machine. A downloaded name is
/// always one sanitized component chosen by the receiving machine.
pub fn staging(root: &Path) -> Result<NamedTempFile> {
    fs::create_dir_all(root)?;
    Ok(NamedTempFile::new_in(root)?)
}

impl Store {
    /// Include followed episodes before download, even if the feed omitted dates.
    pub fn podcast_cards(&self) -> Result<Vec<Episode>> {
        self.query_episodes("WHERE f.kind='podcast' AND e.local_path IS NULL AND e.audio_id IS NULL AND e.device_path IS NULL ORDER BY COALESCE(e.published_at,e.created_at) DESC, e.id DESC LIMIT 1000",[])
    }
    pub fn library(&self) -> Result<Vec<Episode>> {
        self.query_episodes(
            "WHERE e.local_path IS NOT NULL OR e.device_path IS NOT NULL OR e.audio_id IS NOT NULL
            ORDER BY e.created_at DESC,e.id DESC",
            [],
        )
    }
    pub fn unclassified_backups(&self) -> Result<Vec<Vec<u8>>> {
        let db = self.conn();
        let mut q = db.prepare("SELECT body FROM audio_files WHERE digest IN (SELECT audio_id FROM episodes WHERE audio_kind IS NULL) AND confirmed=1")?;
        Ok(q.query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    /// Count acknowledged audio manifests, never the number of messages
    /// sent during an incremental sync. Count files shared by digest only once.
    pub fn backup_counts(&self) -> Result<(usize, usize, usize)> {
        Ok(self.conn().query_row(
            "SELECT
             (SELECT count(*) FROM audio_files WHERE confirmed=1),
             count(*), count(*) FILTER(WHERE audio_id IN
                (SELECT digest FROM audio_files WHERE confirmed=1))
             FROM episodes WHERE local_path IS NOT NULL",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    }

    pub fn download_counts(&self) -> Result<(usize, usize)> {
        Ok(self.conn().query_row("SELECT count(*) FILTER (WHERE state IN ('queued','downloading','processing')), count(*) FILTER (WHERE state='failed') FROM episodes",[], |r|Ok((r.get(0)?,r.get(1)?)))?)
    }

    /// Remove a managed download only if the catalog and file still match
    /// what was verified before the device-specific confirmation completed.
    pub fn remove_verified_download(&self, e: &Episode) -> Result<()> {
        let path = e.local_path.as_ref().context("Missing download")?;
        let stamp = file_stamp(path)?;
        ensure!(e.library.file_stamp.as_ref() == Some(&stamp));
        let mut db = self.conn();
        let tx = db.transaction()?;
        ensure!(tx.execute("UPDATE episodes SET state='available', local_path=NULL, pinned=0, file_stamp=NULL WHERE id=?1 AND audio_id=?2 AND local_path=?3 AND file_stamp=?4 AND pinned=1 AND (device_path IS NOT NULL OR EXISTS (SELECT 1 FROM audio_files WHERE digest=?2 AND confirmed=1))",
          params![e.id,e.library.audio_id,path.to_string_lossy(),stamp])?==1,"Track changed");
        fs::remove_file(path)?;
        tx.commit()?;
        Ok(())
    }
    pub fn detach_phone(&self, id: EpisodeId) -> Result<()> {
        // Retain the path but do not put it straight back into the send queue.
        self.conn().execute("UPDATE episodes SET device_path=NULL,remove_pending=0,sent_at=NULL,state='available' WHERE id=?1",[id])?;
        Ok(())
    }
    pub fn set_liked(&self, id: EpisodeId, on: bool) -> Result<()> {
        self.conn()
            .execute("UPDATE episodes SET liked=?2 WHERE id=?1", (id, on))?;
        Ok(())
    }
    pub fn save_position(&self, id: EpisodeId, ms: u64, stamp: u64) -> Result<()> {
        self.conn().execute(
            "UPDATE episodes SET played_ms=?2,position_ms=?3 WHERE id=?1 AND played_ms<=?2",
            (id, stamp, ms),
        )?;
        Ok(())
    }
    pub fn manifest(&self, id: EpisodeId) -> Result<Option<Vec<u8>>> {
        Ok(self.conn().query_row("SELECT body FROM audio_files JOIN episodes ON audio_id=digest WHERE episodes.id=?1 AND confirmed=1",[id],|r|r.get(0)).optional()?)
    }
    pub fn remember_backup(
        &self,
        info: &TrackInfo<'_>,
        bytes: &[u8],
        local: Option<(&Episode, &str)>,
    ) -> Result<()> {
        let mut db = self.conn();
        let tx = db.transaction()?;
        // An unconfirmed manifest remains invisible until Heim acknowledges it.
        tx.execute("INSERT INTO audio_files VALUES(?1,?2,?3) ON CONFLICT(digest) DO UPDATE SET confirmed=max(confirmed,excluded.confirmed)",params![info.digest,bytes,local.is_none()])?;
        if let Some((ep, stamp)) = local {
            let path = ep.local_path.as_ref().context("missing local file")?;
            ensure!(
                tx.execute(
                    "UPDATE episodes SET audio_id=?2,file_stamp=?3 WHERE id=?1 AND local_path=?4",
                    params![ep.id, info.digest, stamp, path.to_string_lossy()]
                )? == 1,
                "track changed during backup"
            );
        } else {
            insert_missing(&tx, info)?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn pending_audio(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let db = self.conn();
        let mut stmt = db.prepare(
            "SELECT digest,body FROM audio_files WHERE confirmed=0 ORDER BY rowid LIMIT 16",
        )?;
        Ok(stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn confirm_audio(&self, digest: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE audio_files SET confirmed=1 WHERE digest=?1",
            [digest],
        )?;
        Ok(())
    }
    /// Cache the embedded album art after a successful import or restore.
    /// A missing or unreadable cover never makes a playable track fail.
    pub fn cache_cover(&self, data_dir: &Path, id: EpisodeId) -> Result<()> {
        use lofty::prelude::TaggedFileExt as _;
        let Some(ep) = self.episode(id)? else {
            return Ok(());
        };
        let Some(path) = ep.local_path else {
            return Ok(());
        };
        if ep.image_path.as_ref().is_some_and(|p| p.is_file()) {
            return Ok(());
        }
        let file = lofty::read_from_path(&path)?;
        let picture = file
            .primary_tag()
            .or_else(|| file.first_tag())
            .and_then(|tag| tag.pictures().first());
        let Some(picture) = picture.filter(|p| p.data().len() <= 8 * 1024 * 1024) else {
            return Ok(());
        };
        let bytes = crate::feeds::make_thumbnail(picture.data(), 144)?;
        let dir = data_dir.join("art");
        let mut tmp = staging(&dir)?;
        io::Write::write_all(&mut tmp, &bytes)?;
        let hash = blake3::hash(&bytes).to_hex();
        let dest = dir.join(format!("track-{id}-{hash}.png"));
        if !dest.is_file() {
            tmp.persist_noclobber(&dest)?;
        }
        self.set_episode_image(id, &dest)
    }
    /// Imports own a copy, never the user's original. Re-imports use content identity.
    pub fn import_track(&self, root: &Path, source: &Path) -> Result<EpisodeId> {
        let ext = audio_ext(source).context("unsupported file type")?;
        let info = tags::read(source)?;
        let title = info
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| source.file_stem()?.to_str())
            .unwrap_or("Untitled");
        let mut tmp = staging(root)?;
        let size = io::copy(&mut fs::File::open(source)?, tmp.as_file_mut())?;
        ensure!(size > 0, "empty file");
        let hash = blake3::Hasher::new()
            .update_reader(tmp.reopen()?)?
            .finalize()
            .to_hex();
        let track = TrackInfo {
            title,
            artist: info.artist.as_deref().unwrap_or_default(),
            secs: Some(info.duration_secs),
            size,
            digest: hash.as_str(),
            category: if ext == "m4b"
                || source
                    .ancestors()
                    .filter_map(Path::file_name)
                    .any(|v| v.eq_ignore_ascii_case("Audiobooks"))
            {
                2
            } else if source
                .ancestors()
                .filter_map(Path::file_name)
                .any(|v| v.eq_ignore_ascii_case("Podcasts"))
            {
                1
            } else {
                0
            },
        };
        self.keep_file(tmp, ext, &track, None)
    }
    /// Accept only complete, verified files, in the directory that owns the
    /// temporary file. Never overwrite a different track with the same title.
    pub fn keep_file(
        &self,
        tmp: NamedTempFile,
        ext: &str,
        info: &TrackInfo<'_>,
        episode: Option<EpisodeId>,
    ) -> Result<EpisodeId> {
        ensure!(
            audio_ext(Path::new(&format!("a.{ext}"))) == Some(ext),
            "invalid media extension"
        );
        ensure!(
            tmp.as_file().metadata()?.len() == info.size && info.size > 0,
            "incomplete download"
        );
        let root = tmp.path().parent().context("missing staging folder")?;
        let dest = naming::unique_path(
            root,
            &naming::single_file_name(info.artist, info.title, ext),
        );
        tmp.as_file().sync_all()?;
        let stamp = file_stamp(tmp.path())?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let id = match episode {
            Some(id) => id,
            None => insert_missing(&tx, info)?,
        };
        let (old, hash): (Option<String>, Option<String>) = tx.query_row(
            "SELECT local_path,audio_id FROM episodes WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(
            hash.as_deref().is_none_or(|k| k == info.digest),
            "the track changed"
        );
        if old.as_deref().is_some_and(|s| Path::new(s).is_file()) {
            return Ok(id);
        }
        tx.execute("UPDATE episodes SET pinned=1,local_path=?2,state='downloaded',size_bytes=?3,downloaded_at=?4,audio_id=?5,file_stamp=?6,error=NULL WHERE id=?1",
            params![id,dest.to_string_lossy(),info.size,now(),info.digest,stamp])?;
        tmp.persist_noclobber(&dest)?;
        if let Err(e) = tx.commit() {
            let _ = fs::remove_file(&dest);
            return Err(e.into());
        }
        Ok(id)
    }
}

fn insert_missing(tx: &rusqlite::Transaction<'_>, t: &TrackInfo<'_>) -> Result<EpisodeId> {
    if let Some(id) = tx
        .query_row(
            "SELECT id FROM episodes WHERE audio_id=?1 LIMIT 1",
            [t.digest],
            |r| r.get(0),
        )
        .optional()?
    {
        tx.execute(
            "UPDATE episodes SET audio_kind=? WHERE id=? AND audio_kind IS NULL",
            params![t.category, id],
        )?;
        return Ok(id);
    }
    tx.execute(
        "INSERT INTO episodes(guid,title,artist,duration_secs,size_bytes,audio_id,created_at,audio_kind)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            format!("audio:{}", t.digest),
            t.title,
            t.artist,
            t.secs,
            t.size,
            t.digest,
            now(),
            t.category
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

/// Join the sources of a track by content. A disconnected peer keeps its last
/// catalog. Only a completed new snapshot can change the known phone copies.
impl Store {
    pub fn index_library(
        &self,
        local: &[(std::path::PathBuf, String)],
        remote: Option<&[(String, TrackInfo<'_>)]>,
    ) -> Result<()> {
        let mut db = self.conn();
        let tx = db.transaction()?;
        for (path, digest) in local {
            tx.execute(
                "UPDATE episodes SET audio_id=? WHERE local_path=? AND audio_id IS NOT ?",
                params![digest, path.to_string_lossy(), digest],
            )?;
        }
        if let Some(entries) = remote {
            let mut seen = std::collections::HashSet::new();
            for (phone, info) in entries {
                seen.insert(phone.as_str());
                // Attach existing progress entries when a pre-library phone is upgraded.
                let old:Option<i64>=tx.query_row(
                    "SELECT id FROM episodes WHERE device_path=?1 AND audio_id IS NULL AND local_path IS NULL LIMIT 1",
                    [phone],|r|r.get(0)).optional()?;
                if let Some(id) = old {
                    tx.execute("UPDATE episodes SET audio_id=?1 WHERE id=?2 AND NOT EXISTS(SELECT 1 FROM episodes WHERE audio_id=?1)",
                        params![info.digest,id])?;
                }
                let id = insert_missing(&tx, info)?;
                tx.execute("UPDATE episodes SET device_path=NULL,remove_pending=0 WHERE device_path=? AND id<>?",params![phone,id])?;
                tx.execute("UPDATE episodes SET device_path=?1,remove_pending=0 WHERE id=?2 AND device_path IS NOT ?1",params![phone,id])?;
            }
            let mut q=tx.prepare("SELECT id,device_path FROM episodes WHERE device_path IS NOT NULL AND audio_id IS NOT NULL")?;
            let rows = q
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (id, path) in rows {
                if !seen.contains(path.as_str()) {
                    tx.execute(
                        "UPDATE episodes SET device_path=NULL,remove_pending=0 WHERE id=?",
                        [id],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classification_keeps_source_data_and_applies_to_future_tracks() -> Result<()> {
        let db = Store::open_in_memory()?;
        let t = TrackInfo {
            title: "One",
            artist: "Åsa  Nord",
            secs: None,
            size: 5,
            digest: "one",
            category: 0,
        };
        db.remember_backup(&t, b"first", None)?;
        let first = db.library()?[0].id;
        assert_eq!(db.backup_counts()?, (1, 0, 0));
        db.set_category(first, true, Some(1))?;
        db.remember_backup(
            &TrackInfo {
                digest: "two",
                title: "Two",
                artist: " åsa nord ",
                ..t
            },
            b"second",
            None,
        )?;
        let second = db.library()?[0].id;
        assert_ne!(first, second);
        assert!(db.library()?.iter().all(|e| e.audio_category() == 1));
        db.set_category(second, false, Some(2))?;
        db.set_category(first, true, None)?;
        assert_eq!(db.episode(first)?.unwrap().audio_category(), 0);
        assert_eq!(db.episode(second)?.unwrap().audio_category(), 2);
        db.set_category(second, false, None)?;
        assert_eq!(db.episode(second)?.unwrap().audio_category(), 0);
        assert_eq!(db.backup_counts()?, (2, 0, 0));
        assert!(db.set_category(first, false, Some(3)).is_err());
        assert!(artist_key("  Unknown   Artist ").is_empty());
        Ok(())
    }

    #[test]
    fn restore_does_not_overwrite_or_create_a_phantom_download() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open_in_memory()?;
        let track = TrackInfo {
            title: "Test",
            artist: "",
            secs: None,
            size: 5,
            digest: "abc",
            category: 2,
        };
        db.remember_backup(&track, b"manifest", None)?;
        let ep = db.library()?.pop().unwrap();
        assert!(ep.local_path.is_none() && ep.library.stored);
        assert_eq!(ep.audio_category(), 2);
        let other = TrackInfo {
            category: 1,
            digest: "second",
            title: "Podcast",
            ..track
        };
        db.remember_backup(&other, b"other", None)?;
        let order = || {
            db.library()
                .unwrap()
                .into_iter()
                .map(|t| (t.id, t.audio_category()))
                .collect::<Vec<_>>()
        };
        let before = order();
        assert_eq!(before[0].1, 1);
        fs::write(dir.path().join("Test.mp3"), b"original")?;
        let t = staging(dir.path())?;
        assert!(db.keep_file(t, "mp3", &track, Some(ep.id)).is_err());
        let mut t = staging(dir.path())?;
        io::Write::write_all(&mut t, b"audio")?;
        db.keep_file(t, "mp3", &track, Some(ep.id))?;
        assert_eq!(order(), before, "download must not reorder the library");
        assert!(
            db.pending_for_device()?.is_empty(),
            "saving offline must not trigger a phone transfer"
        );
        db.save_position(ep.id, 12345, 22)?;
        db.save_position(ep.id, 1, 21)?;
        db.set_liked(ep.id, true)?;
        db.detach_phone(ep.id)?;
        let ep = db.library()?.pop().unwrap();
        assert!(ep.library.pinned && ep.library.liked);
        let mut test = ep.clone();
        test.library.category = Some(0);
        test.duration_secs = Some(60 * 60);
        assert_eq!(test.resume_ms(), 0, "even long music starts at zero");
        for kind in [1, 2] {
            test.library.category = Some(kind);
            assert_eq!(test.resume_ms(), 12345);
        }
        assert_eq!(ep.resume_ms(), 12345);
        let local = ep.local_path.as_ref().unwrap();
        assert_eq!(fs::read(local)?, b"audio");
        db.conn()
            .execute("UPDATE audio_files SET confirmed=0 WHERE digest='abc'", [])?;
        assert!(
            db.remove_verified_download(&ep).is_err(),
            "keep the last copy"
        );
        assert!(local.is_file());
        db.conn()
            .execute("UPDATE audio_files SET confirmed=1 WHERE digest='abc'", [])?;
        db.remove_verified_download(&ep)?;
        assert!(!local.exists());
        assert_eq!(order(), before);
        let saved = db.episode(ep.id)?.unwrap();
        assert!(saved.local_path.is_none() && saved.library.stored && saved.library.liked);
        assert_eq!(saved.resume_ms(), ep.resume_ms());

        let mut t = staging(dir.path())?;
        io::Write::write_all(&mut t, b"audio")?;
        db.keep_file(t, "mp3", &track, Some(ep.id))?;
        let replaced = db.episode(ep.id)?.unwrap();
        let path = replaced.local_path.as_ref().unwrap();
        fs::write(path, b"edited")?;
        assert!(db.remove_verified_download(&replaced).is_err());
        assert_eq!(fs::read(path)?, b"edited");
        assert_eq!(fs::read(dir.path().join("Test.mp3"))?, b"original");
        Ok(())
    }
}
