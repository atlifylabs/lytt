//! Exchange a catalog of verified local copies over a paired Iroh connection.
//! A receiver gets an opaque content id, never a path it can ask us to open.
use super::*;
use anyhow::ensure;
use atlify_heim::files::{Attachment, MAX_FILE};
use lytt_proto::AudioVersion;
pub use lytt_proto::Listing;
use rusqlite::{Connection as Db, OptionalExtension, params};
use std::fs::File;

const PAGE: usize = 128;
pub fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(1024).collect()
}
pub fn extension(p: &Path) -> Option<String> {
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "mp3" | "m4b" | "flac" | "aac" | "wav" | "m4a" | "mp4" | "ogg" | "alac"
    )
    .then_some(ext)
}
pub fn name(t: &Listing) -> String {
    format!("{}.{}", t.id, t.ext)
}
pub fn valid(t: &Listing) -> Result<()> {
    ensure!(
        t.id.len() == 64
            && t.id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    ensure!(
        t.category <= 2
            && (1..=MAX_FILE).contains(&t.size)
            && t.ext.len() <= 4
            && extension(Path::new(&format!("a.{}", t.ext))).as_ref() == Some(&t.ext)
    );
    ensure!(t.title == clean(&t.title) && t.artist == clean(&t.artist));
    if let Some(rel) = &t.relative {
        ensure!(
            rel.len() <= 4096
                && !rel.contains(['\\', ':', '\0'])
                && rel.split('/').all(|s| !matches!(s, "" | ".." | "."))
                && matches!(
                    rel.split('/').next(),
                    Some("Music" | "Podcasts" | "Audiobooks")
                )
                && extension(Path::new(rel)).as_ref() == Some(&t.ext)
        );
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct Backup {
    pub category: u8,
    pub title: String,
    pub artist: String,
    pub ext: String,
    pub secs: Option<u32>,
    pub file: Attachment,
}
impl Backup {
    pub fn encode(&self) -> Result<Vec<u8>> {
        Ok(postcard::to_stdvec(&(2_u8, self))?)
    }
    pub fn parse(data: &[u8]) -> Result<Self> {
        let (track, rest) = match data.split_first() {
            // Desktop preview v1 wrote title, artist, extension, duration and file.
            // All tracks appeared in Music.
            Some((1, bytes)) => {
                let ((title, artist, ext, secs, file), rest) = postcard::take_from_bytes(bytes)?;
                (
                    Self {
                        category: 0,
                        title,
                        artist,
                        ext,
                        secs,
                        file,
                    },
                    rest,
                )
            }
            Some((2, bytes)) => postcard::take_from_bytes::<Self>(bytes)?,
            _ => bail!("unknown audio record"),
        };
        ensure!(rest.is_empty(), "trailing audio data");
        track.file.validate()?;
        valid(&track.listing())?;
        Ok(track)
    }
    pub fn id(&self) -> String {
        blake3::Hash::from_bytes(self.file.digest)
            .to_hex()
            .to_string()
    }
    pub fn listing(&self) -> Listing {
        Listing {
            id: self.id(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            ext: self.ext.clone(),
            secs: self.secs,
            size: self.file.bytes,
            category: self.category,
            relative: None,
        }
    }
}

#[derive(Deserialize, Clone)]
pub struct Local {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub secs: Option<u32>,
    pub category: u8,
    #[serde(default)]
    pub relative: Option<String>,
}
pub(super) struct Snapshot {
    peer: String,
    revision: [u8; 32],
    tracks: Vec<Listing>,
}
#[derive(Default)]
pub(super) struct Published {
    revision: [u8; 32],
    tracks: Vec<Listing>,
    files: HashMap<String, (PathBuf, AudioVersion)>,
}
impl Published {
    pub(super) fn page(&self, offset: usize, rev: Option<[u8; 32]>) -> WireResponse {
        if offset > self.tracks.len() || (offset != 0 && rev != Some(self.revision)) {
            return WireResponse::Error("Catalog changed".into());
        }
        if offset == 0 && rev == Some(self.revision) {
            return WireResponse::CatalogUnchanged;
        }
        let end = (offset + PAGE).min(self.tracks.len());
        WireResponse::Catalog {
            revision: self.revision,
            tracks: self.tracks[offset..end].to_vec(),
            more: end < self.tracks.len(),
        }
    }
    /// Select only public phone files here. Private copies require a catalog lookup.
    pub(super) fn backup_source(&self, id: &str) -> Result<(Listing, File, AudioVersion)> {
        let track = self
            .tracks
            .iter()
            .find(|t| t.id == id && t.relative.is_some())
            .context("refresh the library before backing up this track")?;
        let (file, version) = self.open(&name(track))?;
        Ok((track.clone(), file, version))
    }
    pub(super) fn open(&self, token: &str) -> Result<(File, AudioVersion)> {
        let (path, version) = self.files.get(token).context("track not shared")?;
        ensure!(path.symlink_metadata()?.is_file());
        Ok((File::open(path)?, *version))
    }
}

fn identify(db: &Db, local: Local) -> Result<(Listing, AudioVersion)> {
    let path = &local.path;
    let ext = extension(path).context("unsupported format")?;
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file());
    let mut file = File::open(path)?;
    let v = audio::revision(&file)?;
    let key = path.to_str().context("invalid path")?;
    let id: Option<String> = db
        .query_row(
            "SELECT hash FROM fingerprints WHERE path=? AND bytes=? AND modified=?",
            params![key, v.size, v.modified_ns],
            |r| r.get(0),
        )
        .optional()?;
    let id = match id {
        Some(id) => id,
        None => {
            let id = blake3::Hasher::new()
                .update_reader(&mut file)?
                .finalize()
                .to_hex()
                .to_string();
            ensure!(audio::revision(&file)? == v);
            db.execute(
                "INSERT OR REPLACE INTO fingerprints VALUES(?,?,?,?)",
                params![key, v.size, v.modified_ns, id],
            )?;
            id
        }
    };
    let entry = Listing {
        id,
        title: clean(&local.title),
        artist: clean(&local.artist),
        ext,
        secs: local.secs,
        size: v.size,
        category: local.category,
        relative: local.relative,
    };
    valid(&entry)?;
    Ok((entry, v))
}

impl LyttSyncNode {
    /// Called on a background worker. Hash changed files only. Never hold a
    /// network or catalog lock during indexing.
    pub fn publish(&self, files: Vec<Local>) -> Result<Vec<(PathBuf, Listing)>> {
        let mut db = Db::open(self.inner.data_dir.join("index.db"))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS fingerprints(path TEXT PRIMARY KEY,bytes INTEGER,modified INTEGER,hash TEXT)")?;
        let tx = db.transaction()?;
        let mut next = Published::default();
        let mut result = vec![];
        for local in files {
            let path = local.path.clone();
            let Ok((t, v)) = identify(&tx, local) else {
                continue;
            };
            let token = name(&t);
            if next.files.contains_key(&token) {
                continue;
            }
            next.files.insert(token, (path.clone(), v));
            next.tracks.push(t.clone());
            result.push((path, t));
        }
        tx.commit()?;
        next.tracks.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        let mut digest = blake3::Hasher::new();
        for entry in &next.tracks {
            digest.update(&postcard::to_stdvec(entry)?);
        }
        next.revision = *digest.finalize().as_bytes();
        *self.inner.library.write().unwrap() = next;
        Ok(result)
    }

    pub async fn catalog(&self) -> Result<(String, Vec<Listing>)> {
        let _guard = InFlightGuard::enter(&self.inner);
        let (peer, conn) = self.active_connection().await?;
        let previous = self
            .inner
            .remote_catalog
            .lock()
            .unwrap()
            .clone()
            .filter(|snapshot| snapshot.peer == peer);
        let mut tracks = vec![];
        let mut revision = None;
        loop {
            ensure!(self.inner.is_paired(&peer));
            let req = WireRequest::Catalog {
                offset: tracks.len().try_into()?,
                revision: revision.or_else(|| previous.as_ref().map(|s| s.revision)),
            };
            let response =
                tokio::time::timeout(METADATA_RPC_TIMEOUT, send_rpc(&conn, &req)).await??;
            if matches!(response, WireResponse::CatalogUnchanged) {
                ensure!(revision.is_none() && self.inner.is_paired(&peer));
                let cached = previous.context("no cached catalog")?;
                return Ok((peer, cached.tracks.clone()));
            }
            let WireResponse::Catalog {
                revision: rev,
                tracks: page,
                more,
            } = response
            else {
                bail!("catalog unavailable")
            };
            ensure!(
                revision.is_none_or(|id| id == rev)
                    && page.len() <= PAGE
                    && (!more || page.len() == PAGE)
            );
            for t in &page {
                valid(t)?;
            }
            revision = Some(rev);
            tracks.extend(page);
            ensure!(tracks.len() <= 100_000);
            if !more {
                ensure!(self.inner.is_paired(&peer));
                *self.inner.remote_catalog.lock().unwrap() = Some(Arc::new(Snapshot {
                    peer: peer.clone(),
                    revision: rev,
                    tracks: tracks.clone(),
                }));
                return Ok((peer, tracks));
            }
        }
    }
}
