//! Direct, paired listening. Durable library edits merge independently of
//! transport. Transport commands have a single live recipient and expire.
use super::*;
use anyhow::ensure;
use std::{
    collections::{BTreeMap, HashSet},
    time::Instant,
};
use tokio::sync::oneshot;

const MAX_ITEMS: usize = 10_000;
const MAX_BODY: usize = 5 * 1024 * 1024;
pub(super) fn nonce() -> u64 {
    (rand::random::<u64>() >> 1).max(1)
}
fn digest(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Lineup {
    pub items: Vec<String>,
    pub manual: usize,
    pub original: Vec<String>,
    pub name: String,
    pub shuffle: bool,
    pub repeat: u8,
}
impl Lineup {
    fn valid(&self) -> bool {
        let ids: HashSet<_> = self.items.iter().collect();
        self.items.len() <= MAX_ITEMS
            && self.items.iter().all(|k| digest(k))
            && self.manual <= self.items.len()
            && self.repeat <= 2
            && self.name.len() <= 512
            && self.original.len() <= MAX_ITEMS
            && self.original.iter().all(|k| ids.contains(k))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EpisodeCard {
    pub id: String,
    pub title: String,
    pub show: String,
    pub secs: u32,
    pub published: i64,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Stamp(u64, String);
impl Stamp {
    fn next(&self, author: &str) -> Self {
        Self(now_epoch_ms().max(self.0.saturating_add(1)), author.into())
    }
    fn valid(&self) -> bool {
        self.0 <= now_epoch_ms().saturating_add(86_400_000) && self.1.len() <= 128
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
struct Collection {
    queue: Option<(Stamp, Lineup)>,
    likes: BTreeMap<String, (Stamp, bool)>,
}
impl Collection {
    fn merge(&mut self, other: Self) -> Result<bool> {
        ensure!(
            other.likes.len() <= MAX_ITEMS
                && other.likes.iter().all(|(k, v)| digest(k) && v.0.valid())
        );
        ensure!(
            self.likes.len()
                + other
                    .likes
                    .keys()
                    .filter(|k| !self.likes.contains_key(*k))
                    .count()
                <= MAX_ITEMS
        );
        let mut changed = false;
        if let Some((version, queue)) = other.queue {
            ensure!(version.valid() && queue.valid());
            if self.queue.as_ref().is_none_or(|(seen, _)| version > *seen) {
                self.queue = Some((version, queue));
                changed = true;
            }
        }
        for (id, pair) in other.likes {
            if self.likes.get(&id).is_none_or(|v| v.0 < pair.0) {
                self.likes.insert(id, pair);
                changed = true;
            }
        }
        Ok(changed)
    }
}

/// Stream state is ephemeral, scoped to the active track. Both ends use
/// millionths of the file so a seek can leave a visible unbuffered gap.
#[derive(Clone, Default, Serialize, Deserialize, Debug)]
pub struct StreamInfo {
    pub id: String,
    pub source: String,
    pub ranges: Vec<(u32, u32)>,
}

impl StreamInfo {
    fn valid(&self, now: Option<&Playing>) -> bool {
        now.is_some_and(|n| n.id == self.id)
            && matches!(self.source.as_str(), "local" | "peer" | "heim" | "loading")
            && self.ranges.len() <= 8
            && self.ranges.iter().all(|(a, b)| a <= b && *b <= 1_000_000)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Reply {
    #[serde(default)]
    categories: Option<BTreeMap<String, u8>>,
    #[serde(default)]
    stream: Option<StreamInfo>,
    token: u64,
    now: Option<Playing>,
    revision: u64,
    collection: Option<Collection>,
    episodes: Option<Vec<EpisodeCard>>,
}

#[derive(Serialize, Default)]
pub struct Snapshot {
    pub categories: Option<BTreeMap<String, u8>>,
    pub stream: Option<StreamInfo>,
    pub peer: String,
    pub token: u64,
    pub now: Option<Playing>,
    pub revision: u64,
    pub queue: Option<Lineup>,
    pub likes: Option<BTreeMap<String, bool>>,
    pub episodes: Option<Vec<EpisodeCard>>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Control {
    pub kind: String,
    pub token: u64,
    pub id: String,
    pub position: u64,
    pub queue: Option<Lineup>,
}

struct Pending {
    peer: String,
    cmd: Control,
    started: Instant,
    serial: u64,
    issued: bool,
    reply: oneshot::Sender<bool>,
}

pub(super) struct Room {
    categories: Option<BTreeMap<String, u8>>,
    remote_categories: Option<BTreeMap<String, u8>>,
    stream: Option<StreamInfo>,
    collection: Collection,
    episodes: Vec<EpisodeCard>,
    from_desktop: Vec<EpisodeCard>,
    revision: u64,
    peer: String,
    known: u64,
    local_revision: u64,
    pending: Option<Pending>,
    path: PathBuf,
}
impl Room {
    pub(super) fn open(dir: &Path) -> Result<Self> {
        let path = dir.join("listening.json");
        let collection = match std::fs::read(&path) {
            Ok(bytes) => {
                let mut collection = Collection::default();
                let load = serde_json::from_slice(&bytes)
                    .map_err(anyhow::Error::from)
                    .and_then(|stored| collection.merge(stored));
                if load.is_err() {
                    // A damaged session must not prevent library access or pairing.
                    std::fs::rename(&path, dir.join(format!("listening-{}.invalid", nonce())))?;
                    Collection::default()
                } else {
                    collection
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Collection::default(),
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            collection,
            stream: None,
            categories: None,
            remote_categories: None,
            episodes: vec![],
            from_desktop: vec![],
            revision: nonce(),
            peer: String::new(),
            known: 0,
            local_revision: nonce(),
            pending: None,
            path,
        })
    }
    fn save(&mut self, next: Collection) -> Result<()> {
        let tmp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        serde_json::to_writer(tmp.as_file(), &next)?;
        tmp.persist(&self.path)?;
        self.collection = next;
        self.revision = nonce();
        self.local_revision = nonce();
        Ok(())
    }
    fn bind(&mut self, peer: &str) {
        if peer != self.peer {
            self.peer = peer.into();
            self.known = 0;
            self.from_desktop.clear();
            self.remote_categories = None;
            if self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.peer != peer)
            {
                self.pending = None;
            }
            self.local_revision = nonce();
        }
    }
    fn view(&self, seen: u64) -> Snapshot {
        let changed = self.local_revision != seen;
        Snapshot {
            peer: self.peer.clone(),
            revision: self.local_revision,
            queue: if changed {
                self.collection.queue.as_ref().map(|(_, q)| q.clone())
            } else {
                None
            },
            likes: changed.then(|| {
                self.collection
                    .likes
                    .iter()
                    .map(|(k, (_, v))| (k.clone(), *v))
                    .collect()
            }),
            categories: if changed {
                self.remote_categories.clone()
            } else {
                None
            },
            episodes: changed.then(|| self.from_desktop.clone()),
            ..Default::default()
        }
    }
}

fn authorized(inner: &NodeInner, peer: &str) -> bool {
    inner.is_paired(peer) && inner.snapshot_status().active_peer_id.as_deref() == Some(peer)
}
pub(super) fn snapshot(inner: &NodeInner, peer: &str, known: u64) -> WireResponse {
    if !authorized(inner, peer) {
        return WireResponse::Error("Player disconnected".into());
    }
    let (token, now) = inner.playback.lock().unwrap().current();
    let reply = {
        let r = inner.listening.lock().unwrap();
        Reply {
            categories: if r.revision != known {
                r.categories.clone()
            } else {
                None
            },
            stream: r.stream.as_ref().filter(|s| s.valid(now.as_ref())).cloned(),
            token,
            now,
            revision: r.revision,
            collection: (r.revision != known).then(|| r.collection.clone()),
            episodes: (r.revision != known).then(|| r.episodes.clone()),
        }
    };
    match serde_json::to_string(&reply) {
        Ok(body) if body.len() <= MAX_BODY => WireResponse::Listening(body),
        _ => WireResponse::Error("Library exceeds sync limit".into()),
    }
}

fn valid(cmd: &Control, token: u64, now: Option<&Playing>, episodes: &[EpisodeCard]) -> bool {
    if cmd.kind == "episode" {
        return digest(&cmd.id)
            && episodes
                .iter()
                .any(|e| e.id == cmd.id && (e.status == "available" || e.status == "failed"));
    }
    let Some(state) = now else { return false };
    if token != cmd.token || token == 0 {
        return false;
    }
    match cmd.kind.as_str() {
        "play" | "pause" | "next" | "previous" | "take" => true,
        "seek" => cmd.position <= state.duration_ms,
        "select" => {
            digest(&cmd.id)
                && cmd
                    .queue
                    .as_ref()
                    .is_none_or(|q| q.valid() && q.items.contains(&cmd.id))
        }
        _ => false,
    }
}

pub(super) async fn receive(inner: &NodeInner, peer: &str, body: String) -> WireResponse {
    let fail = || WireResponse::Error("Playback changed or device unavailable".into());
    if !authorized(inner, peer) || body.len() > 2_000_000 {
        return fail();
    }
    let Ok(cmd) = serde_json::from_str::<Control>(&body) else {
        return fail();
    };
    let (token, now) = inner.playback.lock().unwrap().current();
    let (send, receive) = oneshot::channel();
    {
        let mut room = inner.listening.lock().unwrap();
        if !valid(&cmd, token, now.as_ref(), &room.episodes)
            || room.pending.as_ref().is_some_and(|p| !p.reply.is_closed())
        {
            return fail();
        }
        room.pending = Some(Pending {
            cmd,
            peer: peer.into(),
            issued: false,
            serial: nonce(),
            started: Instant::now(),
            reply: send,
        });
    }
    if matches!(
        tokio::time::timeout(Duration::from_secs(3), receive).await,
        Ok(Ok(true))
    ) && authorized(inner, peer)
    {
        WireResponse::Playback(now)
    } else {
        fail()
    }
}

impl LyttSyncNode {
    pub fn publish_stream(&self, stream: Option<StreamInfo>) {
        self.inner.listening.lock().unwrap().stream = stream;
    }

    pub fn edit_lineup(&self, queue: Lineup) -> Result<()> {
        ensure!(queue.valid());
        let mut r = self.inner.listening.lock().unwrap();
        let mut next = r.collection.clone();
        if next.queue.as_ref().is_some_and(|(_, old)| old == &queue) {
            return Ok(());
        }
        let version = next
            .queue
            .take()
            .map(|(s, _)| s)
            .unwrap_or_default()
            .next(&self.inner.endpoint_id);
        next.queue = Some((version, queue));
        r.save(next)
    }
    pub fn like(&self, id: &str, liked: bool) -> Result<()> {
        ensure!(digest(id));
        let mut r = self.inner.listening.lock().unwrap();
        ensure!(r.collection.likes.len() < MAX_ITEMS || r.collection.likes.contains_key(id));
        if r.collection.likes.get(id).is_some_and(|(_, v)| *v == liked) {
            return Ok(());
        }
        let mut next = r.collection.clone();
        let pair = next.likes.entry(id.into()).or_default();
        *pair = (pair.0.next(&self.inner.endpoint_id), liked);
        r.save(next)
    }
    /// Only publish explicit choices. Never send artist rules or names.
    pub fn publish_categories(&self, categories: BTreeMap<String, u8>) {
        if categories.len() > MAX_ITEMS {
            return;
        }
        let mut room = self.inner.listening.lock().unwrap();
        if room.categories.as_ref() != Some(&categories) {
            room.categories = Some(categories);
            room.revision = nonce();
        }
    }

    pub fn publish_episodes(&self, items: Vec<EpisodeCard>) {
        let mut r = self.inner.listening.lock().unwrap();
        if r.episodes != items {
            r.episodes = items;
            r.revision = nonce();
        }
    }
    pub fn local_listening(&self, seen: u64) -> Snapshot {
        self.inner.listening.lock().unwrap().view(seen)
    }
    pub async fn listening(&self, seen: u64) -> Result<Snapshot> {
        let peer = self
            .status()
            .active_peer_id
            .context("No connected player")?;
        let known = {
            let mut r = self.inner.listening.lock().unwrap();
            r.bind(&peer);
            r.known
        };
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            self.control(Some(&peer), WireRequest::Listening { known }),
        )
        .await?;
        let WireResponse::Listening(body) = result? else {
            bail!("Update the other player")
        };
        ensure!(body.len() <= MAX_BODY);
        let reply: Reply = serde_json::from_str(&body)?;
        ensure!(reply.now.as_ref().is_none_or(super::playback::valid));
        ensure!(authorized(&self.inner, &peer));
        let mut r = self.inner.listening.lock().unwrap();
        ensure!(r.peer == peer);
        if let Some(map) = reply.categories {
            ensure!(map.len() <= MAX_ITEMS && map.iter().all(|(k, v)| digest(k) && *v <= 2));
            if r.remote_categories.as_ref() != Some(&map) {
                r.remote_categories = Some(map);
                r.local_revision = nonce();
            }
        }
        if let Some(entries) = reply.episodes {
            ensure!(
                entries.len() <= 1000
                    && entries
                        .iter()
                        .all(|e| digest(&e.id) && e.title.len() <= 768 && e.show.len() <= 512)
            );
            if r.from_desktop != entries {
                r.from_desktop = entries;
                r.local_revision = nonce();
            }
        }
        if let Some(collection) = reply.collection {
            let mut next = r.collection.clone();
            if next.merge(collection)? {
                r.save(next)?;
            }
        }
        r.known = reply.revision;
        let mut view = r.view(seen);
        view.token = reply.token;
        view.stream = reply.stream.filter(|s| s.valid(reply.now.as_ref()));
        view.now = reply.now;
        Ok(view)
    }
    pub async fn command(&self, peer: &str, cmd: Control) -> Result<Option<Playing>> {
        let body = serde_json::to_string(&cmd)?;
        let WireResponse::Playback(now) = tokio::time::timeout(
            Duration::from_secs(4),
            self.control(Some(peer), WireRequest::PlayerControl(body)),
        )
        .await??
        else {
            bail!("Playback changed or device unavailable")
        };
        Ok(now)
    }
    /// Consume on the player thread only. A transport action is acknowledged
    /// after it has been applied to the same live session.
    pub fn next_control(&self) -> Option<(u64, Control)> {
        let (token, now) = self.inner.playback.lock().unwrap().current();
        let peer = self.status().active_peer_id?;
        let mut r = self.inner.listening.lock().unwrap();
        let p = r.pending.as_ref()?;
        if p.peer != peer
            || p.started.elapsed() > Duration::from_millis(2500)
            || p.reply.is_closed()
            || !valid(&p.cmd, token, now.as_ref(), &r.episodes)
        {
            r.pending = None;
            return None;
        }
        let p = r.pending.as_mut()?;
        if p.issued {
            return None;
        }
        p.issued = true;
        Some((p.serial, p.cmd.clone()))
    }
    pub fn complete_control(&self, serial: u64, ok: bool) {
        let mut r = self.inner.listening.lock().unwrap();
        if r.pending
            .as_ref()
            .is_some_and(|p| p.serial == serial && p.issued)
            && let Some(p) = r.pending.take()
        {
            let _ = p.reply.send(ok);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_and_unlikes_survive_restart_and_stale_replay() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let id = "a".repeat(64);
        let mut room = Room::open(dir.path())?;
        let mut older = Collection {
            queue: Some((
                Stamp(10, "d".into()),
                Lineup {
                    items: vec![id.clone()],
                    manual: 1,
                    ..Default::default()
                },
            )),
            ..Default::default()
        };
        older
            .likes
            .insert(id.clone(), (Stamp(10, "d".into()), true));
        let mut newer = older.clone();
        newer.queue = Some((Stamp(12, "p".into()), Lineup::default()));
        newer
            .likes
            .insert(id.clone(), (Stamp(12, "p".into()), false));
        room.save(newer)?;
        let mut loaded = Room::open(dir.path())?;
        assert!(!loaded.collection.merge(older)?);
        let state = loaded.view(0);
        assert!(!state.likes.unwrap()[&id]);
        assert!(state.queue.unwrap().items.is_empty());
        assert!(loaded.pending.is_none());
        Ok(())
    }

    #[test]
    fn reject_malformed_split_and_spurious_controls() {
        let mut list = Lineup {
            items: vec!["a".repeat(64)],
            manual: 2,
            ..Default::default()
        };
        assert!(!list.valid());
        list.manual = 1;
        list.original.push("c".repeat(64));
        assert!(!list.valid());
        assert!(!valid(
            &Control {
                kind: "take".into(),
                token: 1,
                ..Default::default()
            },
            1,
            None,
            &[]
        ));
        assert!(!valid(
            &Control {
                kind: "episode".into(),
                id: "a".repeat(64),
                ..Default::default()
            },
            0,
            None,
            &[]
        ));
    }
}
