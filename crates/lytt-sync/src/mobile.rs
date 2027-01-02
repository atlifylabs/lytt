//! Android library persistence. A catalog entry is independent from the
//! application-private copy, paired computer, and approved home backup.
use crate::{
    LyttSyncNode,
    library::{Backup, Listing, Local, name, valid},
};
use anyhow::{Context, Result, ensure};
use atlify_heim::{App, Home, files::RangeReader};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::runtime::Runtime;

pub trait Input: Read + Seek + Send {}
impl<T: Read + Seek + Send> Input for T {}
pub struct Reader(Box<dyn Input>, &'static str);
impl Reader {
    pub fn source(&self) -> &'static str {
        self.1
    }

    pub fn read_at(&mut self, pos: u64, count: usize) -> Result<Vec<u8>> {
        ensure!(count <= 512 * 1024);
        self.0.seek(SeekFrom::Start(pos))?;
        let mut bytes = vec![0; count];
        let n = self.0.read(&mut bytes)?;
        bytes.truncate(n);
        Ok(bytes)
    }
}
#[derive(Serialize)]
struct Card {
    track: Listing,
    path: PathBuf,
    downloaded: bool,
    computer: bool,
    home: bool,
    backed_up: bool,
}
pub struct Library {
    base: PathBuf,
    pub home: Home,
}
impl Library {
    pub fn new(data: &Path) -> Self {
        Self {
            base: data.to_path_buf(),
            home: Home::new(&data.join("audio"), App::LyttMedia),
        }
    }
    fn db(&self) -> Result<Connection> {
        let db = Connection::open(self.base.join("catalog.db"))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS tracks(id TEXT PRIMARY KEY, track TEXT NOT NULL, peer TEXT, manifest BLOB, confirmed INTEGER DEFAULT 0);
        CREATE TABLE IF NOT EXISTS prefs(key TEXT PRIMARY KEY,val INTEGER)")?;
        Ok(db)
    }
    fn saved(&self, t: &Listing) -> PathBuf {
        self.base.join("offline").join(name(t))
    }
    fn lookup(&self, id: &str) -> Result<Listing> {
        let raw: String =
            self.db()?
                .query_row("SELECT track FROM tracks WHERE id=?", [id], |r| r.get(0))?;
        let t: Listing = serde_json::from_str(&raw)?;
        valid(&t)?;
        ensure!(id == t.id);
        Ok(t)
    }

    fn exchange(&self, rt: &Runtime, db: &Connection) -> Result<()> {
        let mut replica = self.home.connect()?;
        let mut pending = db.prepare(
            "SELECT id,manifest FROM tracks WHERE manifest IS NOT NULL AND confirmed=0 LIMIT 16",
        )?;
        let mut ids = vec![];
        for row in pending.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })? {
            let (id, bytes) = row?;
            replica.queue(&bytes)?;
            ids.push(id);
        }
        let result = rt.block_on(replica.sync(|data| {
            let t = Backup::parse(data)?.listing();
            db.execute(
                "INSERT INTO tracks(id,track,manifest,confirmed) VALUES(?,?,?,1)
              ON CONFLICT(id) DO UPDATE SET manifest=excluded.manifest,confirmed=1",
                params![t.id, serde_json::to_string(&t)?, data],
            )?;
            Ok(())
        }))?;
        if result.pending == 0 {
            for id in ids {
                db.execute("UPDATE tracks SET confirmed=1 WHERE id=?", [id])?;
            }
        }
        Ok(())
    }
    /// A catalog refresh can fetch and acknowledge manifests, but never
    /// uploads audio. Only the approved backup worker can send a file.
    pub fn backup_track(&self, node: &LyttSyncNode, rt: &Runtime, id: &str) -> Result<()> {
        let db = self.db()?;
        self.exchange(rt, &db)?;
        let confirmed = || -> Result<bool> {
            Ok(db.query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks WHERE id=? AND confirmed=1)",
                [id],
                |r| r.get(0),
            )?)
        };
        if confirmed()? {
            return Ok(());
        }
        let public = node.inner.library.read().unwrap().backup_source(id);
        let (t, mut file, version) = match public {
            Ok(indexed) => indexed,
            Err(_) => {
                // Private downloads are addressable only by a validated
                // catalog digest, never by an arbitrary path supplied by a peer.
                let track = self.lookup(id)?;
                let path = self.saved(&track);
                ensure!(path.symlink_metadata()?.is_file(), "No offline copy");
                let file = File::open(path)?;
                let version = crate::audio::revision(&file)?;
                (track, file, version)
            }
        };
        // A file may be replaced between indexing and the backup pass.
        ensure!(crate::audio::revision(&file)? == version, "changed audio");
        ensure!(
            blake3::Hasher::new()
                .update_reader(&mut file)?
                .finalize()
                .to_hex()
                .as_str()
                == id,
            "changed audio"
        );
        file.rewind()?;
        let files = rt.block_on(self.home.files())?;
        let uploaded = rt.block_on(files.upload(file, t.size));
        rt.block_on(files.close());
        let b = Backup {
            category: t.category,
            title: t.title.clone(),
            artist: t.artist.clone(),
            ext: t.ext.clone(),
            secs: t.secs,
            file: uploaded?,
        };
        ensure!(b.id() == id, "changed audio");
        db.execute(
            "INSERT INTO tracks(id,track,manifest) VALUES(?,?,?)
            ON CONFLICT(id) DO UPDATE SET manifest=excluded.manifest WHERE confirmed=0",
            params![t.id, serde_json::to_string(&t)?, b.encode()?],
        )?;
        self.exchange(rt, &db)?;
        ensure!(confirmed()?, "backup awaiting confirmation");
        Ok(())
    }

    /// Cache the last complete remote catalog. A partial exchange never
    /// discards the previous one. Only the active peer is a playback route.
    pub fn update(
        &self,
        node: &LyttSyncNode,
        rt: &Runtime,
        mut files: Vec<Local>,
        sync: bool,
    ) -> Result<String> {
        if !self.home.enabled()
            && node.list_paired_peers().is_empty()
            && !self.base.join("catalog.db").is_file()
        {
            return Ok(serde_json::json!({"tracks":[],"home":false,"error":false}).to_string());
        }
        let mut db = self.db()?;
        let mut public = HashSet::new();
        for file in &mut files {
            let Some(root) = node.inner.storage_root.as_ref() else {
                anyhow::bail!("no media root")
            };
            let rel = file
                .path
                .strip_prefix(root)?
                .to_str()
                .context("media path")?;
            ensure!(super::sanitize_storage_path(root, rel)? == file.path);
            file.relative = Some(rel.into());
        }
        // Private offline copies join the same content index on restart.
        {
            let mut q = db.prepare("SELECT track FROM tracks ORDER BY rowid")?;
            for line in q.query_map([], |r| r.get::<_, String>(0))? {
                let t: Listing = serde_json::from_str(&line?)?;
                valid(&t)?;
                let path = self.saved(&t);
                if path.is_file() {
                    files.push(Local {
                        path,
                        title: t.title,
                        artist: t.artist,
                        category: t.category,
                        secs: t.secs,
                        relative: None,
                    });
                }
            }
        }
        let local = node.publish(files)?;
        for (_, track) in &local {
            if track.relative.is_some() {
                public.insert(track.id.clone());
            }
        }
        let mut peer = None;
        if node.status().active_peer_id.is_some()
            && let Ok((id, tracks)) = rt.block_on(node.catalog())
        {
            let tx = db.transaction()?;
            tx.execute("UPDATE tracks SET peer=NULL WHERE peer=?", [&id])?;
            for mut t in tracks {
                t.relative = None;
                tx.execute(
                    "INSERT INTO tracks(id,track,peer) VALUES(?,?,?)
                    ON CONFLICT(id) DO UPDATE SET peer=excluded.peer,track=CASE
                      WHEN json_extract(tracks.track, '$.ext')=json_extract(excluded.track, '$.ext')
                      THEN excluded.track ELSE tracks.track END",
                    params![t.id, serde_json::to_string(&t)?, id],
                )?;
            }
            tx.commit()?;
            peer = Some(id);
        }
        let enabled = self.home.enabled();
        let mut error = false;
        if enabled && sync {
            error = self.exchange(rt, &db).is_err();
            let checked = if error {
                0
            } else {
                atlify_identity::now_epoch_ms()
            };
            db.execute("INSERT OR REPLACE INTO prefs VALUES('home',?)", [checked])?;
        }
        let online = self.recent_home(&db)?;
        let mut cards = vec![];
        let mut confirmed = HashSet::new();
        let mut q = db.prepare("SELECT track,peer,confirmed FROM tracks ORDER BY rowid DESC")?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            let t: Listing = serde_json::from_str(&row.get::<_, String>(0)?)?;
            valid(&t)?;
            if public.contains(&t.id) {
                if row.get::<_, bool>(2)? {
                    confirmed.insert(t.id);
                }
                continue;
            }
            let path = self.saved(&t);
            let downloaded = path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == t.size);
            let owner: Option<String> = row.get(1)?;
            let stored: bool = row.get(2)?;
            cards.push(Card {
                track: t,
                path,
                downloaded,
                computer: peer.is_some() && peer == owner,
                home: stored && online,
                backed_up: stored,
            });
        }
        let sources: Vec<_> = local
            .iter()
            .filter(|(_, t)| t.relative.is_some())
            .map(|(path, t)| {
                serde_json::json!({
                    "path": path, "id": t.id, "size": t.size, "backed_up": confirmed.contains(&t.id)
                })
            })
            .collect();
        Ok(
            serde_json::json!({"tracks":cards,"home":online,"error":error,"sources":sources,"excluded":node.excluded_downloads()?})
                .to_string(),
        )
    }

    fn recent_home(&self, db: &rusqlite::Connection) -> Result<bool> {
        let stamp: u64 = db
            .query_row("SELECT val FROM prefs WHERE key='home'", [], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        Ok(self.home.enabled()
            && stamp != 0
            && atlify_identity::now_epoch_ms().abs_diff(stamp) < 120_000)
    }

    pub fn open(&self, node: &LyttSyncNode, rt: Arc<Runtime>, id: &str) -> Result<Reader> {
        let t = self.lookup(id)?;
        if let Ok(file) = File::open(self.saved(&t))
            && file.metadata()?.len() == t.size
        {
            return Ok(Reader(Box::new(file), "local"));
        }
        let db = self.db()?;
        let (peer, data): (Option<String>, Option<Vec<u8>>) = db.query_row(
            "SELECT peer,CASE WHEN confirmed=1 THEN manifest END FROM tracks WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if peer.is_some()
            && peer == node.status().active_peer_id
            && let Ok(mut audio) = rt.block_on(node.try_peer_audio(
                &format!("Shared/{}", name(&t)),
                data.is_some() && self.recent_home(&db)?,
            ))
            && audio.size() == t.size
        {
            return Ok(Reader(
                Box::new(
                    RangeReader::new(t.size, move |i| {
                        rt.block_on(audio.part(i)).map_err(io::Error::other)
                    })?
                    .with_cache_parts(8),
                ),
                "peer",
            ));
        }
        let backup = Backup::parse(&data.context("reconnect the computer")?)?;
        ensure!(backup.id() == t.id && backup.file.bytes == t.size);
        let sources = rt.block_on(self.home.files())?;
        Ok(Reader(
            Box::new(
                RangeReader::new(t.size, move |i| {
                    rt.block_on(sources.part(&backup.file, i))
                        .map_err(io::Error::other)
                })?
                .with_cache_parts(8),
            ),
            "heim",
        ))
    }

    pub fn save(&self, node: &LyttSyncNode, rt: Arc<Runtime>, id: &str) -> Result<()> {
        self.save_with_progress(node, rt, id, |_, _| {})
    }
    pub fn save_with_progress(
        &self,
        node: &LyttSyncNode,
        rt: Arc<Runtime>,
        id: &str,
        mut report: impl FnMut(u64, u64),
    ) -> Result<()> {
        let t = self.lookup(id)?;
        let dest = self.saved(&t);
        let dir = dest.parent().context("offline directory")?;
        std::fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        let mut input = self.open(node, rt, id)?;
        let mut bytes = vec![0; 128 * 1024];
        let mut hash = blake3::Hasher::new();
        let mut done = 0;
        let mut last = 0;
        while done < t.size {
            let n = input.0.read(&mut bytes)?;
            ensure!(n > 0 && done + n as u64 <= t.size, "incomplete download");
            tmp.write_all(&bytes[..n])?;
            hash.update(&bytes[..n]);
            done += n as u64;
            let step = 20 * done / t.size;
            if step != last {
                report(done, t.size);
                last = step;
            }
        }
        ensure!(
            hash.finalize().to_hex().as_str() == t.id,
            "download changed"
        );
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(dest)?;
        node.exclude_download(id, false)?;
        Ok(())
    }
    pub fn remove(&self, node: &LyttSyncNode, rt: &Runtime, id: &str) -> Result<()> {
        self.remove_checked(node, id, |key| rt.block_on(node.open_audio(key)), || Ok(()))
    }
    pub(super) fn remove_checked(
        &self,
        node: &LyttSyncNode,
        id: &str,
        open: impl FnOnce(&str) -> Result<crate::audio::PeerAudio>,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let t = self.lookup(id)?;
        ensure!(self.saved(&t).is_file());
        let (peer, backed_up): (Option<String>, bool) =
            self.db()?
                .query_row("SELECT peer,confirmed FROM tracks WHERE id=?", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
        if !backed_up {
            // An old catalog can outlive a connection or a removed original.
            ensure!(
                peer.is_some() && peer == node.status().active_peer_id,
                "computer offline"
            );
            let source = open(&format!("Shared/{}", name(&t)))?;
            ensure!(source.size() == t.size, "no other known copy");
        }
        authorize()?;
        node.exclude_download(id, true)?;
        std::fs::remove_file(self.saved(&t))?;
        Ok(())
    }
}
