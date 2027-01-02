//! A catalog is small enough to replicate. Audio moves only on an approved
//! backup, explicit download, or a bounded read from the playback worker.
use anyhow::{Context, Result, bail, ensure};
use atlify_heim::{
    Home, Report,
    files::{Availability, MAX_FILE, RangeReader, Source},
};
use lytt_core::{
    Engine, Episode,
    library::{self, TrackInfo},
    store::Store,
};
use lytt_sync::LyttSyncNode;

use std::{
    fs::File,
    io::{self, Read, Seek},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::runtime::Runtime;

use lytt_sync::library::{Backup, Listing, Local, clean as label, name};
use std::collections::HashMap;
trait Metadata {
    fn info<'a>(&'a self, digest: &'a str) -> TrackInfo<'a>;
}
impl Metadata for Backup {
    fn info<'a>(&'a self, digest: &'a str) -> TrackInfo<'a> {
        TrackInfo {
            title: &self.title,
            artist: &self.artist,
            secs: self.secs,
            size: self.file.bytes,
            digest,
        }
    }
}

async fn exchange(home: &Home, db: &Store) -> Result<Report> {
    let mut replica = home.connect()?;
    let pending = db.pending_audio()?;
    for (_, body) in &pending {
        replica.queue(body)?;
    }
    let report = replica
        .sync(|body| {
            let entry = Backup::parse(body)?;
            db.remember_backup(&entry.info(&entry.id()), body, None)
        })
        .await?;
    if report.pending == 0 {
        for (id, _) in pending {
            db.confirm_audio(&id)?;
        }
    }
    Ok(report)
}

pub(crate) async fn backup(home: &Home, db: &Store, on_connected: impl FnOnce()) -> Result<Report> {
    let mut report = exchange(home, db).await?;
    // Existing backups can still play if a later upload hits the quota.
    on_connected();
    let files = home.files().await?;
    let mut uploaded = 0;
    let mut failure = None;
    for e in db.library()? {
        let Some(path) = &e.local_path else { continue };
        let Some(ext) = library::audio_ext(path) else {
            continue;
        };
        let Ok(stamp) = library::file_stamp(path) else {
            continue;
        };
        if e.library.stored && e.library.file_stamp.as_ref() == Some(&stamp) {
            continue;
        }
        if path
            .metadata()
            .is_ok_and(|m| m.len() == 0 || m.len() > MAX_FILE)
        {
            failure = Some(anyhow::anyhow!(
                "Audio backup requires a file between one byte and 8 GiB"
            ));
            continue;
        }
        if uploaded >= 8 {
            report.more = true;
            break;
        }
        let result = async {
            let input = File::open(path)?;
            let size = input.metadata()?.len();
            let file = files.upload(input, size).await?;
            ensure!(
                stamp == library::file_stamp(path)?,
                "file changed during backup"
            );
            let entry = Backup {
                category: u8::from(e.is_podcast_like()),
                title: label(&e.title),
                artist: label(e.by()),
                ext: ext.into(),
                secs: e.duration_secs,
                file,
            };
            db.remember_backup(
                &entry.info(&entry.id()),
                &entry.encode()?,
                Some((&e, &stamp)),
            )
        }
        .await;
        match result {
            Ok(()) => uploaded += 1,
            Err(err) => {
                failure = Some(err);
                break;
            }
        }
    }
    files.close().await;
    if uploaded > 0 {
        let next = exchange(home, db).await?;
        report.sent += next.sent;
        report.received += next.received;
        report.pending = next.pending;
        report.more |= next.more;
    }
    if let Some(e) = failure {
        return Err(e);
    }
    Ok(report)
}

pub trait Input: Read + Seek + Send + Sync {}
impl<T: Read + Seek + Send + Sync> Input for T {}
pub struct Track {
    pub input: Box<dyn Input>,
    pub source: Source,
    ext: String,
    pub size: u64,
    digest: Option<[u8; 32]>,
}
impl Track {
    pub(crate) fn keep(mut self, root: &Path, db: &Store, e: &Episode) -> Result<()> {
        ensure!(self.source != Source::Local, "already downloaded");
        let mut tmp = library::staging(root)?;
        ensure!(
            io::copy(&mut self.input, tmp.as_file_mut())? == self.size,
            "incomplete download"
        );
        let digest = blake3::Hasher::new()
            .update_reader(tmp.reopen()?)?
            .finalize();
        ensure!(
            self.digest.is_none_or(|d| d == *digest.as_bytes()),
            "download changed"
        );
        db.keep_file(
            tmp,
            &self.ext,
            &TrackInfo {
                title: &e.title,
                artist: e.by(),
                secs: e.duration_secs,
                size: self.size,
                digest: digest.to_hex().as_str(),
            },
            Some(e.id),
        )?;
        Ok(())
    }
}
pub(crate) fn from_home(home: &Home, rt: Arc<Runtime>, data: &[u8]) -> Result<Track> {
    let backup = Backup::parse(data)?;
    let size = backup.file.bytes;
    let digest = Some(backup.file.digest);
    let files = Mutex::new(rt.block_on(home.files())?);
    let reader = RangeReader::new(size, move |idx| {
        let f = files.lock().unwrap_or_else(|e| e.into_inner());
        rt.block_on(f.part(&backup.file, idx))
            .map_err(io::Error::other)
    })?;
    Ok(Track {
        input: Box::new(reader),
        source: Source::Home,
        ext: backup.ext,
        size,
        digest,
    })
}
#[derive(Clone)]
pub struct Catalog {
    pub engine: Engine,
    pub home: Home,
    node: LyttSyncNode,
    rt: Arc<Runtime>,
    last_sync: Arc<Mutex<Option<Instant>>>,
    phone: Arc<Mutex<Phone>>,
}
impl Catalog {
    pub fn new(engine: Engine, dir: &Path, node: LyttSyncNode, rt: Arc<Runtime>) -> Self {
        Self {
            engine,
            home: Home::new(&dir.join("audio"), atlify_heim::App::LyttMedia),
            node,
            rt,
            last_sync: Default::default(),
            phone: Default::default(),
        }
    }
    pub fn sync(&self) -> Result<Report> {
        let mut connected = false;
        let result = self
            .rt
            .block_on(backup(&self.home, self.engine.library_store(), || {
                connected = true;
                *self.last_sync.lock().unwrap() = Some(Instant::now());
                self.engine.library_changed();
            }));
        *self.last_sync.lock().unwrap() = connected.then(Instant::now);
        self.engine.library_changed();
        result
    }
    pub fn online(&self) -> bool {
        self.last_sync
            .lock()
            .unwrap()
            .is_some_and(|t| t.elapsed() < Duration::from_secs(105))
            && self.home.enabled()
    }
    pub fn availability(&self, e: &Episode) -> Availability {
        Availability {
            local: e.local_path.as_ref().is_some_and(|p| p.is_file()),
            peer_online: self.phone_path(e).is_some(),
            home_online: e.library.stored && self.online(),
        }
    }
    fn peer(&self, path: &str) -> Result<Track> {
        let rel = path
            .strip_prefix("/storage/emulated/0/")
            .or_else(|| path.strip_prefix("/sdcard/"))
            .unwrap_or(path);
        let ext = library::audio_ext(Path::new(rel))
            .context("unknown audio format")?
            .to_owned();
        let mut audio = self.rt.block_on(self.node.open_audio(rel))?;
        let size = audio.size();
        ensure!(size <= MAX_FILE, "file too large");
        let rt = self.rt.clone();
        let reader = RangeReader::new(size, move |idx| {
            rt.block_on(audio.part(idx)).map_err(io::Error::other)
        })?;
        Ok(Track {
            input: Box::new(reader),
            source: Source::Peer,
            ext,
            size,
            digest: None,
        })
    }
    pub fn open(&self, e: &Episode) -> Result<Track> {
        let status = self.availability(e);
        if status.local
            && let Some(p) = &e.local_path
            && let Ok(f) = File::open(p)
        {
            return Ok(Track {
                size: f.metadata()?.len(),
                input: Box::new(f),
                source: Source::Local,
                ext: String::new(),
                digest: None,
            });
        }
        if status.peer_online
            && let Some(p) = self.phone_path(e)
        {
            match self.peer(&p) {
                Ok(mut track) => {
                    if let Some(hash) = e.library.audio_id.as_ref() {
                        track.digest = Some(*blake3::Hash::from_hex(hash)?.as_bytes());
                    }
                    return Ok(track);
                }
                Err(err) if !status.home_online => return Err(err),
                Err(_) => {}
            }
        }
        if status.home_online
            && let Some(data) = self.engine.library_store().manifest(e.id)?
        {
            return from_home(&self.home, self.rt.clone(), &data);
        }
        bail!("Reconnect the player or sync Lytt audio in Settings")
    }
    pub fn download(&self, e: &Episode) -> Result<()> {
        self.open(e)?.keep(
            &self.engine.settings().library_dir,
            self.engine.library_store(),
            e,
        )?;
        let _ = self
            .engine
            .library_store()
            .cache_cover(self.engine.data_dir(), e.id);
        self.engine.library_changed();
        Ok(())
    }
}

#[derive(Default, PartialEq)]
struct Phone {
    endpoint: Option<String>,
    tracks: HashMap<String, Listing>,
}
impl Catalog {
    fn phone_path(&self, e: &Episode) -> Option<String> {
        let id = self.node.status().active_peer_id?;
        let phone = self.phone.lock().unwrap();
        if phone.endpoint.as_ref() != Some(&id) {
            return None;
        }
        let t = phone.tracks.get(e.library.audio_id.as_ref()?)?;
        Some(format!("Shared/{}", name(t)))
    }
    pub fn follow_library(&self) {
        let catalog = self.clone();
        std::thread::spawn(move || {
            let mut last = vec![];
            loop {
                if let Err(err) = catalog.refresh(&mut last) {
                    log::warn!("library refresh failed: {err}");
                }
                std::thread::sleep(Duration::from_secs(8));
            }
        });
    }
    fn refresh(&self, last: &mut Vec<(std::path::PathBuf, String)>) -> Result<()> {
        if self.node.list_paired_peers().is_empty()
            && last.is_empty()
            && self.phone.lock().unwrap().endpoint.is_none()
        {
            return Ok(());
        }
        let db = self.engine.library_store();
        let items = db.library()?;
        let paths = items
            .iter()
            .filter_map(|e| {
                Some(Local {
                    path: e.local_path.clone()?,
                    title: e.title.clone(),
                    artist: e.by().to_owned(),
                    secs: e.duration_secs,
                    category: if e.is_podcast_like() { 1 } else { 0 },
                    relative: None,
                })
            })
            .collect();
        let local: Vec<_> = self
            .node
            .publish(paths)?
            .into_iter()
            .map(|(path, t)| (path, t.id))
            .collect();
        let mut phone = Phone::default();
        if self.node.status().active_peer_id.is_some()
            && let Ok((id, tracks)) = self.rt.block_on(self.node.catalog())
        {
            phone.endpoint = Some(id);
            phone.tracks = tracks.into_iter().map(|t| (t.id.clone(), t)).collect();
        }
        if local != *last || phone != *self.phone.lock().unwrap() {
            let remote = phone.endpoint.as_ref().map(|_| {
                phone
                    .tracks
                    .values()
                    .map(|t| {
                        let path = match &t.relative {
                            Some(path) => format!("/storage/emulated/0/{path}"),
                            None => format!("Shared/{}", name(t)),
                        };
                        (
                            path,
                            TrackInfo {
                                title: &t.title,
                                artist: &t.artist,
                                secs: t.secs,
                                size: t.size,
                                digest: &t.id,
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            });
            db.index_library(&local, remote.as_deref())?;
            *last = local;
            *self.phone.lock().unwrap() = phone;
            self.engine.library_changed();
        }
        Ok(())
    }
}
