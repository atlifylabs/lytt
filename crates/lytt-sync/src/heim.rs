//! Playback checkpoints for matching media paths and shared audio IDs.
//! The home sees sealed records. The relative path never enters the event.
use anyhow::{Result, ensure};
use atlify_heim::{App, Home, Report};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub position_ms: u64,
    pub listened: bool,
    pub last_played_at: u64,
    #[serde(default)]
    pub modified_at: u64,
}
impl Position {
    pub fn stamp(&self) -> u64 {
        self.modified_at.max(self.last_played_at)
    }
    fn valid(&self) -> bool {
        self.position_ms / 1000 <= u32::MAX.into() && self.stamp() <= i64::MAX as u64
    }
}
pub type Library = BTreeMap<String, Position>;

#[derive(Serialize, Deserialize)]
struct Event {
    v: u8,
    item: [u8; 32],
    generation: u64,
    writer: [u8; 32],
    state: Position,
}
impl Event {
    fn order(&self) -> (u64, u64, [u8; 32]) {
        (self.generation, self.state.stamp(), self.writer)
    }
}
fn key(path: &str) -> Option<[u8; 32]> {
    let path = path
        .strip_prefix("/storage/emulated/0/")
        .or_else(|| path.strip_prefix("/sdcard/"))
        .unwrap_or(path);
    let (root, _) = path.split_once('/')?;
    if !matches!(root, "Music" | "Podcasts" | "Audiobooks")
        || path.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return None;
    }
    Some(*blake3::hash(path.as_bytes()).as_bytes())
}
// Shared tracks use an app-private path on the phone, even before the
// user downloads them. Match only this installation's offline directory.
// The desktop knows the same content by its ID, without a device path.
fn checkpoint_key(home: &Home, path: &str) -> Option<[u8; 32]> {
    let id = if let Some(id) = path.strip_prefix("audio/") {
        id
    } else {
        let file = std::path::Path::new(path);
        let offline = home.directory.parent()?.join("offline");
        if file.parent() != Some(offline.as_path()) {
            return key(path);
        }
        crate::library::extension(file)?;
        file.file_stem()?.to_str()?
    };
    if id.len() != 64 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    Some(*blake3::hash(format!("audio/{id}").as_bytes()).as_bytes())
}

struct Cache(Connection);
impl Cache {
    fn open(db: Connection) -> Result<Self> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS checkpoints(id BLOB PRIMARY KEY,body BLOB NOT NULL);",
        )?;
        Ok(Self(db))
    }
    fn get(&self, id: &[u8; 32]) -> Result<Option<Event>> {
        let raw: Option<Vec<u8>> = self
            .0
            .query_row("SELECT body FROM checkpoints WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(raw.map(|b| postcard::from_bytes(&b)).transpose()?)
    }
    fn merge(&self, raw: &[u8]) -> Result<()> {
        let (e, rest) = postcard::take_from_bytes::<Event>(raw)?;
        ensure!(
            e.v == 1
                && e.state.valid()
                && e.generation > 0
                && e.generation < u64::MAX
                && rest.is_empty(),
            "Invalid checkpoint"
        );
        if let Some(old) = self.get(&e.item)? {
            ensure!(
                old.order() != e.order() || old.state == e.state,
                "Conflicting checkpoint"
            );
            if old.order() >= e.order() {
                return Ok(());
            }
        }
        self.0.execute(
            "INSERT OR REPLACE INTO checkpoints VALUES(?1,?2)",
            (&e.item, raw),
        )?;
        Ok(())
    }
}

/// Match a newly received catalog against the last durable bookmarks.
/// Audio and progress have separate grants and may finish in either order.
pub fn cached_positions(home: &Home, paths: impl IntoIterator<Item = String>) -> Result<Library> {
    ensure!(
        home.app() == App::Lytt && home.enabled(),
        "Heim progress is paused"
    );
    let file = home.directory.join("checkpoints.sqlite");
    let mut edits = Library::new();
    if !file.is_file() {
        return Ok(edits);
    }
    let cache = Cache::open(Connection::open(file)?)?;
    for path in paths {
        if let Some(id) = checkpoint_key(home, &path)
            && let Some(event) = cache.get(&id)?
        {
            edits.insert(path, event.state);
        }
    }
    Ok(edits)
}

/// Mobile players publish observations. Library-only desktops supply empty
/// positions for the paths they know and never turn a missing item into a reset.
pub async fn sync(home: &Home, known: &Library, publish: bool) -> Result<(Report, Library)> {
    let mut client = home.connect()?;
    ensure!(client.app() == App::Lytt);
    let cache = Cache::open(Connection::open(home.directory.join("checkpoints.sqlite"))?)?;
    let writer = *client.device().as_bytes();
    for (path, state) in known {
        if !publish {
            break;
        }
        let Some(item) = checkpoint_key(home, path) else {
            continue;
        };
        if !state.valid() || (state.stamp() == 0 && !state.listened && state.position_ms == 0) {
            continue;
        }
        let last = cache.get(&item)?;
        if last.as_ref().is_some_and(|e| {
            e.state == *state
                || e.state.stamp() > state.stamp()
                || (e.state.stamp() == state.stamp() && e.writer != writer)
        }) {
            continue;
        }
        let generation = last.map_or(1, |old| old.generation + 1);
        let bytes = postcard::to_stdvec(&Event {
            v: 1,
            item,
            generation,
            writer,
            state: state.clone(),
        })?;
        client.queue(&bytes)?;
        cache.merge(&bytes)?;
    }
    let report = client.sync(|raw| cache.merge(raw)).await?;
    let mut edits = Library::new();
    for (path, current) in known {
        if let Some(id) = checkpoint_key(home, path)
            && let Some(event) = cache.get(&id)?
            && event.state != *current
            && (!publish || event.writer != writer)
        {
            edits.insert(path.to_owned(), event.state);
        }
    }
    Ok((report, edits))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_roots_and_bookmarks() -> Result<()> {
        let item = key("Music/Episode.mp3").unwrap();
        assert_eq!(Some(item), key("/storage/emulated/0/Music/Episode.mp3"));
        assert_ne!(Some(item), key("/sdcard/Podcasts/Episode.mp3"));
        assert_eq!(None, key("/sdcard/Music/../private"));
        let c = Cache::open(Connection::open_in_memory()?)?;
        let save = |generation, position_ms, listened| {
            postcard::to_stdvec(&Event {
                v: 1,
                item,
                generation,
                writer: [2; 32],
                state: Position {
                    position_ms,
                    listened,
                    last_played_at: 42,
                    modified_at: generation,
                },
            })
        };
        let first = save(1, 86279, false)?;
        c.merge(&first)?;
        assert_eq!(c.get(&item)?.unwrap().state.position_ms, 86279);
        c.merge(&save(2, 1501, false)?)?;
        c.merge(&first)?;
        assert_eq!(c.get(&item)?.unwrap().state.position_ms, 1501);
        c.merge(&save(3, 0, true)?)?;
        assert!(c.get(&item)?.unwrap().state.listened);
        c.merge(&save(4, 0, false)?)?;
        assert!(!c.get(&item)?.unwrap().state.listened);
        assert!(c.merge(&save(4, 9000, true)?).is_err());
        assert!(c.merge(&[0; 4]).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod interoperability {
    use super::*;
    use anyhow::{Result, ensure};
    use atlify_heim::{App, Home, write_invitation};
    use std::{
        io::{BufRead, BufReader},
        net::UdpSocket,
        process::{Command, Stdio},
    };
    struct Process(std::process::Child);
    impl Drop for Process {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[tokio::test]
    #[ignore = "requires the HEIM_TEST_BIN executable"]
    async fn paired_apps_resume_through_home() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let app = App::Lytt;
        let endpoint = UdpSocket::bind("127.0.0.1:0")?.local_addr()?;
        let bin = std::env::var_os("HEIM_TEST_BIN").expect("set HEIM_TEST_BIN");
        let node = || {
            let mut c = Command::new(&bin);
            c.env("HEIM_DATA_DIR", dir.path().join("node"))
                .env_remove("HEIM_SCOPED")
                .env_remove("HEIM_BIND")
                .env_remove("HEIM_LOCAL_ONLY")
                .env_remove("HEIM_QUOTA_MB");
            c
        };
        let ticket = node().arg("pair").output()?;
        ensure!(ticket.status.success());
        let setup = dir.path().join("private.heim");
        write_invitation(
            &setup,
            app,
            endpoint,
            std::str::from_utf8(&ticket.stdout)?,
            None,
        )?;
        let enroll = |name: &str| -> Result<Home> {
            let path = dir.path().join(name);
            std::fs::create_dir(&path)?;
            let home = Home::new(&path, app);
            let id = home.import_file(&setup)?;
            ensure!(!home.enabled() && node().args(["allow", &id]).output()?.status.success());
            home.set_enabled(true)?;
            Ok(home)
        };
        let a = enroll("a")?;
        let b = enroll("b")?;
        let mut process = Process(
            node()
                .args(["start", "--local-only", "--bind", &endpoint.to_string()])
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut line = String::new();
        // Keep the pipe open while Heim finishes writing its startup banner.
        BufReader::new(process.0.stdout.as_mut().unwrap()).read_line(&mut line)?;
        ensure!(line.contains("online"));

        let phone = "/storage/emulated/0/Music/Test.mp3";
        let work = "Music/Test.mp3";
        let local = Library::from([
            (work.into(), Position::default()),
            ("Music/Other.mp3".into(), Position::default()),
        ]);
        let mut progress = Library::new();
        for (stamp, ms, listened) in [
            (1, 31098, false),
            (2, 520, false),
            (3, 0, true),
            (4, 0, false),
        ] {
            let state = Position {
                position_ms: ms,
                listened,
                last_played_at: stamp,
                modified_at: stamp,
            };
            progress.insert(phone.into(), state.clone());
            assert_eq!(sync(&a, &progress, true).await?.0.sent, 1);
            let (report, updates) = sync(&b, &local, false).await?;
            assert_eq!(report.received, 1);
            assert_eq!(updates.len(), 1);
            assert_eq!(updates[work], state);
            assert_eq!(sync(&a, &progress, true).await?.0.sent, 0);
        }

        let id = "a".repeat(64);
        let desktop_key = format!("audio/{id}");
        let phone_key = a
            .directory
            .parent()
            .unwrap()
            .join("offline")
            .join(format!("{id}.wav"));
        let phone_key = phone_key.to_str().unwrap();
        assert_eq!(
            checkpoint_key(&a, phone_key),
            checkpoint_key(&b, &desktop_key)
        );
        assert_eq!(checkpoint_key(&b, phone_key), None);
        assert_eq!(checkpoint_key(&a, "audio/foo"), None);
        let state = Position {
            position_ms: 71009,
            modified_at: 12,
            ..Default::default()
        };
        let phone = Library::from([(phone_key.into(), state.clone())]);
        assert_eq!(sync(&a, &phone, true).await?.0.sent, 1);
        let desktop = Library::from([(desktop_key.clone(), Position::default())]);
        // The progress sync can finish before the audio catalog exists.
        assert!(sync(&b, &Library::new(), false).await?.1.is_empty());
        assert_eq!(
            cached_positions(&b, [desktop_key.clone()])?[&desktop_key],
            state
        );
        assert_eq!(sync(&b, &desktop, false).await?.1[&desktop_key], state);

        b.set_enabled(false)?;
        assert!(b.connect().is_err());
        assert!(cached_positions(&b, [desktop_key]).is_err());
        Ok(())
    }
}
