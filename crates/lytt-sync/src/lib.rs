//! Iroh 1.7 peer-to-peer sync & QR pairing engine for Lytt built on `atlify-net` & `atlify-identity`.
//!
//! Runs identically on desktop (`lytt-desktop`) and Android (`lytt-ffi`), using mutually
//! authenticated Ed25519 Iroh connections over `/atlify/lytt/sync/1`.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use atlify_identity::{AtlifyTicket, IdentityKeypair, TicketKind, TicketPayload, now_epoch_ms};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, TransportAddr};
use lytt_proto::{
    RemoteAudioFile, SYNC_ALPN, TrackMeta, WireRequest, WireResponse, decode_request,
    decode_response, encode_request, encode_response,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

/// Maximum single RPC payload (256 MiB for large podcast/audiobook MP3 transfers).
const MAX_FRAME_BYTES: usize = 256 * 1024 * 1024;

/// A paired peer persisted in `<data_dir>/paired_peers.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairedPeer {
    pub endpoint_id: String,
    pub name: String,
    #[serde(default)]
    pub relay_url: Option<String>,
    pub paired_at_ms: u64,
    pub last_seen_ms: u64,
}

/// Active QR pairing session awaiting a peer scan.
#[derive(Debug, Clone)]
pub struct PairingSession {
    pub ticket: String,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone)]
struct ActivePairing {
    secret: Vec<u8>,
    expires_at_ms: u64,
}

/// Live snapshot of this Lytt Iroh node's P2P connectivity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncStatus {
    pub running: bool,
    pub endpoint_id: String,
    pub direct_only: bool,
    pub pairing_active: bool,
    pub connected_peers: usize,
    pub direct_peers: usize,
    pub active_peer_name: Option<String>,
    pub active_peer_id: Option<String>,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

/// Storage space snapshot reported by the device hosting audio files.
#[derive(Debug, Clone, Copy, Default)]
pub struct StorageStats {
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

/// Pluggable storage callback for Android/Kompakt (or desktop) file operations.
pub trait StorageCallback: Send + Sync + 'static {
    fn on_files_changed(&self, _rel_path: &str) {}
    fn on_connection_changed(&self, _connected_peers: usize) {}
    fn storage_stats(&self) -> StorageStats {
        StorageStats::default()
    }
}

pub struct NoopStorageCallback;
impl StorageCallback for NoopStorageCallback {}

/// Resolves Lytt's relay configuration using RFC-0001 precedence.
pub fn relay_mode(local_only: bool, custom_relays: Option<&str>) -> RelayMode {
    atlify_net::resolve_relay_mode(local_only, custom_relays, option_env!("ATLIFY_RELAY_TOKEN"))
}

/// Issues a short-lived signed `atlify1_` QR pairing ticket valid for `ttl_ms`.
pub fn issue_pairing_ticket(
    identity: &IdentityKeypair,
    relay_hint: Option<String>,
    secret: Vec<u8>,
    ttl_ms: u64,
) -> Result<String> {
    let ticket = AtlifyTicket::issue(
        identity,
        TicketPayload {
            app: "lytt".into(),
            kind: TicketKind::DevicePair,
            endpoint_id: identity.public_key_bytes(),
            relay_hint,
            secret,
            expires_at_ms: now_epoch_ms().saturating_add(ttl_ms),
        },
    )?;
    Ok(ticket.encode()?)
}

/// Verifies a scanned `atlify1_` pairing ticket and ensures it targets `lytt`.
pub fn verify_pairing_ticket(raw: &str) -> Result<AtlifyTicket> {
    let ticket = AtlifyTicket::decode_and_verify(raw.trim(), now_epoch_ms())?;
    anyhow::ensure!(
        ticket.payload.app == "lytt" && ticket.payload.kind == TicketKind::DevicePair,
        "ticket is not a Lytt device pairing ticket"
    );
    Ok(ticket)
}

/// Computes the BLAKE3 content hash for an audio blob prior to Iroh transfer.
pub fn hash_audio_bytes(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

/// Diffs a remote catalog against locally stored tracks, returning missing BLAKE3 blob hashes.
pub fn missing_blob_hashes(local: &[TrackMeta], remote: &[TrackMeta]) -> Vec<[u8; 32]> {
    remote
        .iter()
        .filter(|r| !local.iter().any(|l| l.blob_hash == r.blob_hash))
        .map(|r| r.blob_hash)
        .collect()
}

/// Binds a persistent Iroh 1.7 endpoint advertising `/atlify/lytt/sync/1`.
pub async fn bind_lytt_endpoint(
    key_path: &Path,
    local_only: bool,
    custom_relays: Option<&str>,
) -> Result<Endpoint> {
    let key = atlify_net::load_or_create_secret_key(key_path)?;
    atlify_net::bind_endpoint(
        key,
        relay_mode(local_only, custom_relays),
        vec![SYNC_ALPN.to_vec()],
    )
    .await
}

struct LivePeer {
    conn: Connection,
    name: String,
    direct: bool,
    free_bytes: Option<u64>,
    total_bytes: Option<u64>,
}

struct NodeInner {
    data_dir: PathBuf,
    storage_root: Option<PathBuf>,
    device_name: String,
    identity: IdentityKeypair,
    endpoint_id: String,
    callback: Arc<dyn StorageCallback>,
    endpoint: RwLock<Option<Endpoint>>,
    direct_only: Mutex<bool>,
    pairing: Mutex<Option<ActivePairing>>,
    peers: Mutex<Vec<PairedPeer>>,
    live: Mutex<HashMap<String, LivePeer>>,
    stop_notify: Notify,
}

impl NodeInner {
    fn key_path(&self) -> PathBuf {
        self.data_dir.join("iroh_node.key")
    }

    fn peers_path(&self) -> PathBuf {
        self.data_dir.join("paired_peers.json")
    }

    fn save_peers(&self, list: &[PairedPeer]) {
        if let Ok(json) = serde_json::to_string_pretty(list) {
            let tmp = self.peers_path().with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, self.peers_path());
            }
        }
    }

    fn upsert_peer(&self, peer: PairedPeer) {
        let mut peers = self.peers.lock().unwrap();
        if let Some(existing) = peers.iter_mut().find(|p| p.endpoint_id == peer.endpoint_id) {
            existing.name = peer.name;
            if peer.relay_url.is_some() {
                existing.relay_url = peer.relay_url;
            }
            existing.last_seen_ms = peer.last_seen_ms;
        } else {
            peers.push(peer);
        }
        self.save_peers(&peers);
    }

    fn is_paired(&self, endpoint_id: &str) -> bool {
        self.peers
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.endpoint_id == endpoint_id)
    }

    fn touch_peer_seen(&self, endpoint_id: &str, name: Option<&str>) {
        let now = now_epoch_ms();
        let mut peers = self.peers.lock().unwrap();
        if let Some(p) = peers.iter_mut().find(|p| p.endpoint_id == endpoint_id) {
            p.last_seen_ms = now;
            if let Some(n) = name
                && !n.trim().is_empty()
            {
                p.name = n.trim().to_string();
            }
            self.save_peers(&peers);
        }
    }

    fn record_live(
        &self,
        endpoint_id: String,
        conn: Connection,
        name: String,
        free_bytes: Option<u64>,
        total_bytes: Option<u64>,
    ) {
        let direct = conn_is_direct(&conn);
        let count = {
            let mut live = self.live.lock().unwrap();
            live.retain(|_, lp| lp.conn.close_reason().is_none());
            live.insert(
                endpoint_id,
                LivePeer {
                    conn,
                    name,
                    direct,
                    free_bytes,
                    total_bytes,
                },
            );
            live.len()
        };
        self.callback.on_connection_changed(count);
    }

    fn prune_closed(&self) -> usize {
        let mut live = self.live.lock().unwrap();
        let before = live.len();
        live.retain(|_, lp| lp.conn.close_reason().is_none());
        for lp in live.values_mut() {
            lp.direct = conn_is_direct(&lp.conn);
        }
        let after = live.len();
        drop(live);
        if after != before {
            self.callback.on_connection_changed(after);
        }
        after
    }

    fn snapshot_status(&self) -> SyncStatus {
        let _ = self.prune_closed();
        let running = self.endpoint.read().unwrap().is_some();
        let direct_only = *self.direct_only.lock().unwrap();
        let pairing_active = {
            let mut p = self.pairing.lock().unwrap();
            if p.as_ref()
                .is_some_and(|active| active.expires_at_ms <= now_epoch_ms())
            {
                *p = None;
            }
            p.is_some()
        };
        let live = self.live.lock().unwrap();
        let connected_peers = live.len();
        let direct_peers = live.values().filter(|lp| lp.direct).count();
        let first = live.iter().next();
        SyncStatus {
            running,
            endpoint_id: self.endpoint_id.clone(),
            direct_only,
            pairing_active,
            connected_peers,
            direct_peers,
            active_peer_name: first.map(|(_, lp)| lp.name.clone()),
            active_peer_id: first.map(|(id, _)| id.clone()),
            free_bytes: first.and_then(|(_, lp)| lp.free_bytes),
            total_bytes: first.and_then(|(_, lp)| lp.total_bytes),
        }
    }
}

/// Live Iroh 1.7 peer-to-peer sync node shared by Lytt Desktop and Lytt Android (`lytt-ffi`).
#[derive(Clone)]
pub struct LyttSyncNode {
    inner: Arc<NodeInner>,
}

impl LyttSyncNode {
    /// Opens or creates persistent identity & paired peer records without starting networking yet.
    pub fn open(
        data_dir: impl AsRef<Path>,
        storage_root: Option<PathBuf>,
        device_name: impl Into<String>,
        callback: Arc<dyn StorageCallback>,
    ) -> Result<Self> {
        let data_dir = data_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&data_dir)
            .with_context(|| format!("create {}", data_dir.display()))?;

        let key_path = data_dir.join("iroh_node.key");
        let secret = atlify_net::load_or_create_secret_key(&key_path)?;
        let endpoint_id = secret.public().to_string();
        let identity = IdentityKeypair::from_bytes(&secret.to_bytes());

        let peers_path = data_dir.join("paired_peers.json");
        let peers: Vec<PairedPeer> = std::fs::read_to_string(&peers_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        Ok(Self {
            inner: Arc::new(NodeInner {
                data_dir,
                storage_root,
                device_name: device_name.into(),
                identity,
                endpoint_id,
                callback,
                endpoint: RwLock::new(None),
                direct_only: Mutex::new(false),
                pairing: Mutex::new(None),
                peers: Mutex::new(peers),
                live: Mutex::new(HashMap::new()),
                stop_notify: Notify::new(),
            }),
        })
    }

    pub fn endpoint_id(&self) -> String {
        self.inner.endpoint_id.clone()
    }

    pub fn status(&self) -> SyncStatus {
        self.inner.snapshot_status()
    }

    pub fn list_paired_peers(&self) -> Vec<PairedPeer> {
        self.inner.peers.lock().unwrap().clone()
    }

    pub fn revoke_peer(&self, endpoint_id: &str) -> bool {
        let removed = {
            let mut peers = self.inner.peers.lock().unwrap();
            let before = peers.len();
            peers.retain(|p| p.endpoint_id != endpoint_id);
            let changed = peers.len() != before;
            if changed {
                self.inner.save_peers(&peers);
            }
            changed
        };
        if removed {
            let mut live = self.inner.live.lock().unwrap();
            if let Some(lp) = live.remove(endpoint_id) {
                lp.conn.close(0u32.into(), b"revoked");
            }
            let remaining = live.len();
            drop(live);
            self.inner.callback.on_connection_changed(remaining);
        }
        removed
    }

    /// Starts the Iroh 1.7 endpoint, accept loop, and background peer connector.
    pub async fn start(&self, direct_only: bool) -> Result<SyncStatus> {
        self.stop().await;
        *self.inner.direct_only.lock().unwrap() = direct_only;
        let ep = bind_lytt_endpoint(&self.inner.key_path(), direct_only, None).await?;
        *self.inner.endpoint.write().unwrap() = Some(ep.clone());

        // Accept loop for incoming pairing and RPC connections.
        let inner_accept = Arc::clone(&self.inner);
        let ep_accept = ep.clone();
        tokio::spawn(async move {
            loop {
                let incoming = tokio::select! {
                    _ = inner_accept.stop_notify.notified() => break,
                    inc = ep_accept.accept() => inc,
                };
                let Some(incoming) = incoming else {
                    break;
                };
                let inner_conn = Arc::clone(&inner_accept);
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        handle_incoming_connection(inner_conn, conn).await;
                    }
                });
            }
        });

        // Background peer maintenance: dial paired peers & refresh direct/relay + storage space.
        let inner_dial = Arc::clone(&self.inner);
        let ep_dial = ep;
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(6));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = inner_dial.stop_notify.notified() => break,
                    _ = interval.tick() => {
                        maintain_peer_connections(&inner_dial, &ep_dial).await;
                    }
                }
            }
        });

        Ok(self.status())
    }

    /// Restarts the endpoint with a new `direct_only` relay policy.
    pub async fn set_direct_only(&self, direct_only: bool) -> Result<SyncStatus> {
        self.start(direct_only).await
    }

    /// Cleanly shuts down the Iroh endpoint and clears live connections.
    pub async fn stop(&self) {
        self.inner.stop_notify.notify_waiters();
        let ep = self.inner.endpoint.write().unwrap().take();
        {
            let mut live = self.inner.live.lock().unwrap();
            for (_, lp) in live.drain() {
                lp.conn.close(0u32.into(), b"stopping");
            }
        }
        self.inner.callback.on_connection_changed(0);
        if let Some(ep) = ep {
            ep.close().await;
        }
    }

    /// Opens a time-limited pairing window and returns a signed `atlify1_` QR ticket.
    pub fn begin_pairing(&self, ttl_secs: u64) -> Result<PairingSession> {
        let ep = self
            .inner
            .endpoint
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow!("Iroh sync is not running"))?;
        let relay_hint = ep.addr().relay_urls().next().map(|u| u.to_string());
        let mut secret = vec![0u8; 16];
        rand::rng().fill_bytes(&mut secret);
        let ttl_ms = ttl_secs.clamp(30, 600) * 1000;
        let expires_at_ms = now_epoch_ms().saturating_add(ttl_ms);
        let ticket =
            issue_pairing_ticket(&self.inner.identity, relay_hint, secret.clone(), ttl_ms)?;
        *self.inner.pairing.lock().unwrap() = Some(ActivePairing {
            secret,
            expires_at_ms,
        });
        Ok(PairingSession {
            ticket,
            expires_at_ms,
        })
    }

    pub fn cancel_pairing(&self) {
        *self.inner.pairing.lock().unwrap() = None;
    }

    /// Pairs with another Lytt device by connecting to its signed `atlify1_` QR ticket.
    pub async fn pair_with_ticket(&self, raw_ticket: &str) -> Result<PairedPeer> {
        let verified = verify_pairing_ticket(raw_ticket)?;
        let peer_id = EndpointId::from_bytes(&verified.payload.endpoint_id)
            .map_err(|e| anyhow!("invalid peer endpoint id: {e}"))?;
        let ep = self
            .inner
            .endpoint
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow!("Iroh sync is not running"))?;

        let mut addrs = Vec::new();
        if let Some(ref relay_str) = verified.payload.relay_hint
            && let Ok(url) = relay_str.parse::<RelayUrl>()
        {
            addrs.push(TransportAddr::Relay(url));
        }
        let target = EndpointAddr::from_parts(peer_id, addrs);
        let conn = tokio::time::timeout(Duration::from_secs(15), ep.connect(target, SYNC_ALPN))
            .await
            .context("timed out connecting to peer over Iroh")??;

        let resp = send_rpc(
            &conn,
            &WireRequest::Pair {
                ticket_secret: verified.payload.secret.clone(),
                device_name: self.inner.device_name.clone(),
            },
        )
        .await?;

        match resp {
            WireResponse::PairResult {
                accepted: true,
                device_name,
                ..
            } => {
                let now = now_epoch_ms();
                let peer = PairedPeer {
                    endpoint_id: peer_id.to_string(),
                    name: if device_name.trim().is_empty() {
                        "Lytt device".to_string()
                    } else {
                        device_name
                    },
                    relay_url: verified.payload.relay_hint,
                    paired_at_ms: now,
                    last_seen_ms: now,
                };
                self.inner.upsert_peer(peer.clone());
                self.inner.record_live(
                    peer.endpoint_id.clone(),
                    conn,
                    peer.name.clone(),
                    None,
                    None,
                );
                Ok(peer)
            }
            WireResponse::PairResult {
                accepted: false,
                error,
                ..
            } => bail!(error.unwrap_or_else(|| "pairing was rejected by peer".to_string())),
            WireResponse::Error(msg) => bail!("{msg}"),
            other => bail!("unexpected pairing reply: {other:?}"),
        }
    }

    /// Returns an active Iroh connection to the primary paired peer, dialing if needed.
    async fn active_connection(&self) -> Result<(String, Connection)> {
        {
            let _ = self.inner.prune_closed();
            let live = self.inner.live.lock().unwrap();
            if let Some((id, lp)) = live.iter().next() {
                return Ok((id.clone(), lp.conn.clone()));
            }
        }
        let ep = self
            .inner
            .endpoint
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow!("Iroh sync is not running"))?;
        let peers = self.list_paired_peers();
        let peer = peers
            .first()
            .cloned()
            .ok_or_else(|| anyhow!("no Kompakt paired yet"))?;
        let conn = dial_paired_peer(&ep, &peer).await?;
        let resp = send_rpc(
            &conn,
            &WireRequest::Ping {
                device_name: self.inner.device_name.clone(),
            },
        )
        .await?;
        let (name, free_bytes, total_bytes) = match resp {
            WireResponse::Pong {
                device_name,
                free_bytes,
                total_bytes,
            } => (device_name, free_bytes, total_bytes),
            WireResponse::Error(e) => bail!("{e}"),
            _ => (peer.name.clone(), None, None),
        };
        self.inner.record_live(
            peer.endpoint_id.clone(),
            conn.clone(),
            name,
            free_bytes,
            total_bytes,
        );
        Ok((peer.endpoint_id, conn))
    }

    /// Lists audio & playlist files plus `.kompakt-music-state.json` on the paired peer over Iroh.
    pub async fn rpc_list_files(
        &self,
    ) -> Result<(Vec<RemoteAudioFile>, Option<String>, StorageStats)> {
        let (_, conn) = self.active_connection().await?;
        match send_rpc(&conn, &WireRequest::ListFiles).await? {
            WireResponse::Files {
                files,
                state_json,
                free_bytes,
                total_bytes,
            } => Ok((
                files,
                state_json,
                StorageStats {
                    free_bytes,
                    total_bytes,
                },
            )),
            WireResponse::Error(e) => bail!("{e}"),
            other => bail!("unexpected ListFiles reply: {other:?}"),
        }
    }

    /// Sends one file (MP3, `.m3u8` playlist, or metadata JSON) to the paired peer over Iroh QUIC.
    pub async fn rpc_put_file(&self, rel_path: &str, bytes: Vec<u8>) -> Result<()> {
        let (_, conn) = self.active_connection().await?;
        match send_rpc(
            &conn,
            &WireRequest::PutFile {
                rel_path: rel_path.to_string(),
                bytes,
            },
        )
        .await?
        {
            WireResponse::Ok => Ok(()),
            WireResponse::Error(e) => bail!("{e}"),
            other => bail!("unexpected PutFile reply: {other:?}"),
        }
    }

    /// Deletes one file on the paired peer over Iroh QUIC.
    pub async fn rpc_delete_file(&self, rel_path: &str) -> Result<()> {
        let (_, conn) = self.active_connection().await?;
        match send_rpc(
            &conn,
            &WireRequest::DeleteFile {
                rel_path: rel_path.to_string(),
            },
        )
        .await?
        {
            WireResponse::Ok => Ok(()),
            WireResponse::Error(e) => bail!("{e}"),
            other => bail!("unexpected DeleteFile reply: {other:?}"),
        }
    }
}

fn conn_is_direct(conn: &Connection) -> bool {
    conn.paths().iter().any(|p| p.is_selected() && p.is_ip())
}

async fn dial_paired_peer(ep: &Endpoint, peer: &PairedPeer) -> Result<Connection> {
    let peer_id: EndpointId = peer
        .endpoint_id
        .parse()
        .map_err(|e| anyhow!("invalid paired endpoint id: {e}"))?;
    let mut addrs = Vec::new();
    if let Some(ref r) = peer.relay_url
        && let Ok(url) = r.parse::<RelayUrl>()
    {
        addrs.push(TransportAddr::Relay(url));
    }
    let addr = EndpointAddr::from_parts(peer_id, addrs);
    let conn = tokio::time::timeout(Duration::from_secs(10), ep.connect(addr, SYNC_ALPN))
        .await
        .context("peer dial timed out")??;
    Ok(conn)
}

async fn maintain_peer_connections(inner: &Arc<NodeInner>, ep: &Endpoint) {
    let _ = inner.prune_closed();
    let peers = inner.peers.lock().unwrap().clone();
    for peer in peers {
        let existing = {
            let live = inner.live.lock().unwrap();
            live.get(&peer.endpoint_id).map(|lp| lp.conn.clone())
        };
        if let Some(conn) = existing {
            match tokio::time::timeout(
                Duration::from_secs(5),
                send_rpc(
                    &conn,
                    &WireRequest::Ping {
                        device_name: inner.device_name.clone(),
                    },
                ),
            )
            .await
            {
                Ok(Ok(WireResponse::Pong {
                    device_name,
                    free_bytes,
                    total_bytes,
                })) => {
                    inner.touch_peer_seen(&peer.endpoint_id, Some(&device_name));
                    inner.record_live(
                        peer.endpoint_id.clone(),
                        conn,
                        device_name,
                        free_bytes,
                        total_bytes,
                    );
                }
                _ => {
                    conn.close(0u32.into(), b"ping timeout");
                    let _ = inner.prune_closed();
                }
            }
            continue;
        }
        if let Ok(conn) = dial_paired_peer(ep, &peer).await
            && let Ok(Ok(WireResponse::Pong {
                device_name,
                free_bytes,
                total_bytes,
            })) = tokio::time::timeout(
                Duration::from_secs(5),
                send_rpc(
                    &conn,
                    &WireRequest::Ping {
                        device_name: inner.device_name.clone(),
                    },
                ),
            )
            .await
        {
            inner.touch_peer_seen(&peer.endpoint_id, Some(&device_name));
            inner.record_live(
                peer.endpoint_id.clone(),
                conn,
                device_name,
                free_bytes,
                total_bytes,
            );
        }
    }
}

async fn handle_incoming_connection(inner: Arc<NodeInner>, conn: Connection) {
    let remote_id = conn.remote_id().to_string();
    if inner.is_paired(&remote_id) {
        let peer_name = inner
            .peers
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.endpoint_id == remote_id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Lytt device".to_string());
        inner.touch_peer_seen(&remote_id, None);
        inner.record_live(remote_id.clone(), conn.clone(), peer_name, None, None);
    }

    while let Ok((mut send, mut recv)) = conn.accept_bi().await {
        let Ok(bytes) = read_frame(&mut recv).await else {
            break;
        };
        let Ok(req) = decode_request(&bytes) else {
            let _ = write_frame(
                &mut send,
                &encode_response(&WireResponse::Error("bad request".into())).unwrap_or_default(),
            )
            .await;
            continue;
        };
        let resp = dispatch_request(&inner, &remote_id, &conn, req);
        if let Ok(out) = encode_response(&resp) {
            let _ = write_frame(&mut send, &out).await;
        }
    }
    let _ = inner.prune_closed();
}

fn dispatch_request(
    inner: &Arc<NodeInner>,
    remote_id: &str,
    conn: &Connection,
    req: WireRequest,
) -> WireResponse {
    match req {
        WireRequest::Pair {
            ticket_secret,
            device_name,
        } => {
            let mut active = inner.pairing.lock().unwrap();
            let Some(session) = active.as_ref() else {
                return WireResponse::PairResult {
                    accepted: false,
                    device_name: inner.device_name.clone(),
                    error: Some("no active pairing session".into()),
                };
            };
            if session.expires_at_ms <= now_epoch_ms() {
                *active = None;
                return WireResponse::PairResult {
                    accepted: false,
                    device_name: inner.device_name.clone(),
                    error: Some("pairing QR expired".into()),
                };
            }
            if session.secret != ticket_secret {
                return WireResponse::PairResult {
                    accepted: false,
                    device_name: inner.device_name.clone(),
                    error: Some("invalid pairing secret".into()),
                };
            }
            *active = None;
            drop(active);

            let clean_name = if device_name.trim().is_empty() {
                "Lytt device".to_string()
            } else {
                device_name.trim().to_string()
            };
            let now = now_epoch_ms();
            inner.upsert_peer(PairedPeer {
                endpoint_id: remote_id.to_string(),
                name: clean_name.clone(),
                relay_url: None,
                paired_at_ms: now,
                last_seen_ms: now,
            });
            inner.record_live(remote_id.to_string(), conn.clone(), clean_name, None, None);
            WireResponse::PairResult {
                accepted: true,
                device_name: inner.device_name.clone(),
                error: None,
            }
        }
        other => {
            if !inner.is_paired(remote_id) {
                return WireResponse::Error("device is not paired".into());
            }
            match other {
                WireRequest::Ping { device_name } => {
                    inner.touch_peer_seen(remote_id, Some(&device_name));
                    let stats = inner.callback.storage_stats();
                    WireResponse::Pong {
                        device_name: inner.device_name.clone(),
                        free_bytes: stats.free_bytes,
                        total_bytes: stats.total_bytes,
                    }
                }
                WireRequest::ListFiles => handle_list_files(inner),
                WireRequest::PutFile { rel_path, bytes } => {
                    handle_put_file(inner, &rel_path, &bytes)
                }
                WireRequest::DeleteFile { rel_path } => handle_delete_file(inner, &rel_path),
                WireRequest::GetFile { rel_path } => handle_get_file(inner, &rel_path),
                WireRequest::Pair { .. } => unreachable!(),
            }
        }
    }
}

fn sanitize_storage_path(root: &Path, rel_path: &str) -> Result<PathBuf> {
    let trimmed = rel_path.trim().trim_start_matches('/');
    let rel = Path::new(trimmed);
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(s),
            _ => bail!("invalid relative storage path: {rel_path}"),
        }
    }
    let first = parts
        .first()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow!("empty storage path"))?;
    if !matches!(first, "Music" | "Podcasts" | "Audiobooks") {
        bail!("path outside allowed audio roots: {rel_path}");
    }
    let mut out = root.to_path_buf();
    for p in parts {
        out.push(p);
    }
    Ok(out)
}

fn handle_list_files(inner: &NodeInner) -> WireResponse {
    let Some(ref root) = inner.storage_root else {
        return WireResponse::Error("storage root not configured on this peer".into());
    };
    let mut files = Vec::new();
    for sub in ["Music", "Podcasts", "Audiobooks"] {
        let base = root.join(sub);
        collect_files_recursive(root, &base, &mut files);
    }
    let state_json =
        std::fs::read_to_string(root.join("Music").join(".kompakt-music-state.json")).ok();
    let stats = inner.callback.storage_stats();
    WireResponse::Files {
        files,
        state_json,
        free_bytes: stats.free_bytes,
        total_bytes: stats.total_bytes,
    }
}

fn collect_files_recursive(root: &Path, dir: &Path, out: &mut Vec<RemoteAudioFile>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(root, &path, out);
        } else if path.is_file()
            && let Ok(rel) = path.strip_prefix(root)
            && let Ok(meta) = entry.metadata()
        {
            let modified_at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            out.push(RemoteAudioFile {
                rel_path: rel_str,
                size_bytes: meta.len(),
                modified_at,
            });
        }
    }
}

fn handle_put_file(inner: &NodeInner, rel_path: &str, bytes: &[u8]) -> WireResponse {
    let Some(ref root) = inner.storage_root else {
        return WireResponse::Error("storage root not configured".into());
    };
    let target = match sanitize_storage_path(root, rel_path) {
        Ok(p) => p,
        Err(e) => return WireResponse::Error(e.to_string()),
    };
    if let Some(parent) = target.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return WireResponse::Error(format!("create parent dir failed: {e}"));
    }
    let tmp = target.with_extension("lytt.tmp");
    if let Err(e) = std::fs::write(&tmp, bytes) {
        return WireResponse::Error(format!("write failed: {e}"));
    }
    if let Err(e) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return WireResponse::Error(format!("rename failed: {e}"));
    }
    inner.callback.on_files_changed(rel_path);
    WireResponse::Ok
}

fn handle_delete_file(inner: &NodeInner, rel_path: &str) -> WireResponse {
    let Some(ref root) = inner.storage_root else {
        return WireResponse::Error("storage root not configured".into());
    };
    let target = match sanitize_storage_path(root, rel_path) {
        Ok(p) => p,
        Err(e) => return WireResponse::Error(e.to_string()),
    };
    if target.exists()
        && let Err(e) = std::fs::remove_file(&target)
    {
        return WireResponse::Error(format!("delete failed: {e}"));
    }
    inner.callback.on_files_changed(rel_path);
    WireResponse::Ok
}

fn handle_get_file(inner: &NodeInner, rel_path: &str) -> WireResponse {
    let Some(ref root) = inner.storage_root else {
        return WireResponse::Error("storage root not configured".into());
    };
    let target = match sanitize_storage_path(root, rel_path) {
        Ok(p) => p,
        Err(e) => return WireResponse::Error(e.to_string()),
    };
    match std::fs::read(&target) {
        Ok(bytes) => WireResponse::FileData { found: true, bytes },
        Err(_) => WireResponse::FileData {
            found: false,
            bytes: Vec::new(),
        },
    }
}

async fn send_rpc(conn: &Connection, req: &WireRequest) -> Result<WireResponse> {
    let (mut send, mut recv) = conn.open_bi().await?;
    let payload = encode_request(req)?;
    write_frame(&mut send, &payload).await?;
    let _ = send.finish();
    let reply_bytes = read_frame(&mut recv).await?;
    Ok(decode_response(&reply_bytes)?)
}

async fn write_frame(send: &mut SendStream, bytes: &[u8]) -> Result<()> {
    let len = u32::try_from(bytes.len()).context("frame exceeds u32")?;
    send.write_all(&len.to_be_bytes()).await?;
    send.write_all(bytes).await?;
    Ok(())
}

async fn read_frame(recv: &mut RecvStream) -> Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    anyhow::ensure!(len <= MAX_FRAME_BYTES, "frame too large: {len} bytes");
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lytt_proto::AudioKind;

    #[test]
    fn pairing_ticket_roundtrips_for_lytt() {
        let kp = IdentityKeypair::generate();
        let encoded = issue_pairing_ticket(&kp, None, vec![9, 8, 7], 60_000).unwrap();
        let verified = verify_pairing_ticket(&encoded).unwrap();
        assert_eq!(verified.payload.app, "lytt");
        assert_eq!(verified.payload.secret, vec![9, 8, 7]);
    }

    #[test]
    fn diffs_missing_audio_blobs() {
        let t1 = TrackMeta {
            id: "1".into(),
            title: "A".into(),
            artist: "X".into(),
            album: "Y".into(),
            kind: AudioKind::Music,
            duration_ms: 1000,
            blob_hash: hash_audio_bytes(b"track-one"),
            size_bytes: 9,
            mime_type: "audio/mpeg".into(),
        };
        let t2 = TrackMeta {
            id: "2".into(),
            title: "B".into(),
            artist: "X".into(),
            album: "Y".into(),
            kind: AudioKind::Music,
            duration_ms: 1000,
            blob_hash: hash_audio_bytes(b"track-two"),
            size_bytes: 9,
            mime_type: "audio/mpeg".into(),
        };
        let missing = missing_blob_hashes(std::slice::from_ref(&t1), &[t1.clone(), t2.clone()]);
        assert_eq!(missing, vec![t2.blob_hash]);
    }

    #[test]
    fn sanitizes_storage_paths() {
        let root = Path::new("/storage/emulated/0");
        assert!(sanitize_storage_path(root, "Music/Artist/song.mp3").is_ok());
        assert!(sanitize_storage_path(root, "Podcasts/Show/ep.mp3").is_ok());
        assert!(sanitize_storage_path(root, "../etc/passwd").is_err());
        assert!(sanitize_storage_path(root, "Download/foo.mp3").is_err());
    }
}
