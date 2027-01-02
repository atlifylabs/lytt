//! Iroh 1.7 peer-to-peer sync & QR pairing engine for Lytt built on `atlify-net` & `atlify-identity`.
//!
//! Runs identically on desktop (`lytt-desktop`) and Android (`lytt-ffi`), using mutually
//! authenticated Ed25519 Iroh connections over `/atlify/lytt/sync/1`.

pub mod audio;
pub mod heim;
pub mod library;
pub mod listening;
pub mod mobile;
mod playback;
pub mod storage;
pub use lytt_proto::Playing;
pub use lytt_proto::StoragePlan;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use atlify_identity::{AtlifyTicket, IdentityKeypair, TicketKind, TicketPayload, now_epoch_ms};
use iroh::endpoint::{BindError, Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, TransportAddr};
use iroh_mdns_address_lookup::MdnsAddressLookup;
use lytt_proto::{
    RemoteAudioFile, SYNC_ALPN, TrackMeta, WireRequest, WireResponse, decode_request,
    decode_response, encode_request, encode_response,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;

/// Maximum single RPC payload (256 MiB for large podcast/audiobook MP3 transfers).
const MAX_FRAME_BYTES: usize = 256 * 1024 * 1024;
/// Interval between background peer health checks and reconnect attempts.
const MAINTAIN_INTERVAL: Duration = Duration::from_secs(20);
/// Timeout for lightweight control RPCs (`Ping`, `Pair`).
const PING_TIMEOUT: Duration = Duration::from_secs(15);
/// Timeout for metadata RPCs (`ListFiles`, `DeleteFile`).
const METADATA_RPC_TIMEOUT: Duration = Duration::from_secs(30);
/// Timeout for large audio file transfers (`PutFile`, `GetFile`).
const TRANSFER_RPC_TIMEOUT: Duration = Duration::from_secs(300);
/// Preferred fixed LAN UDP port for instant direct P2P reconnects (distinct from Skriv's 47921).
pub const DEFAULT_LYTT_LAN_PORT: u16 = 47922;

/// A paired peer persisted in `<data_dir>/paired_peers.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairedPeer {
    pub endpoint_id: String,
    pub name: String,
    #[serde(default)]
    pub relay_url: Option<String>,
    #[serde(default)]
    pub direct_addrs: Vec<String>,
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

/// Pluggable storage callback for Android/Phone (or desktop) file operations.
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

/// Binds a persistent Iroh 1.7 endpoint advertising `/atlify/lytt/sync/1` with mDNS LAN discovery.
pub async fn bind_lytt_endpoint(
    key_path: &Path,
    local_only: bool,
    custom_relays: Option<&str>,
) -> Result<Endpoint> {
    let key = atlify_net::load_or_create_secret_key(key_path)?;
    let mode = relay_mode(local_only, custom_relays);
    bind_lytt_endpoint_with_mode(key, mode, key_path, DEFAULT_LYTT_LAN_PORT).await
}

async fn bind_lytt_endpoint_with_mode(
    key: iroh::SecretKey,
    mode: RelayMode,
    key_path: &Path,
    preferred_port: u16,
) -> Result<Endpoint> {
    // Paired players cache direct addresses. Reuse the previous port even
    // after a conflict, so a restart still works without multicast discovery.
    let port_file = key_path.with_extension("port");
    let previous = std::fs::read_to_string(&port_file)
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|p| *p >= 1024);
    let builder = || {
        // Disabling relays alone still leaves N0's public address publisher active.
        if matches!(mode, RelayMode::Disabled) {
            Endpoint::builder(iroh::endpoint::presets::Minimal)
        } else {
            Endpoint::builder(iroh::endpoint::presets::N0)
        }
        .secret_key(key.clone())
        .relay_mode(mode.clone())
        .alpns(vec![SYNC_ALPN.to_vec()])
        .address_lookup(MdnsAddressLookup::builder())
    };
    let mut bound = None;
    'ports: for port in previous
        .filter(|port| *port != preferred_port)
        .into_iter()
        .chain([preferred_port])
    {
        let addr: std::net::SocketAddr = ([0, 0, 0, 0], port).into();
        // Endpoint::close starts shutdown, but the last clone owns the UDP
        // socket. Give it a short window to drop on an immediate restart.
        let mut delays = [20, 60, 160].into_iter();
        loop {
            match builder().bind_addr(addr)?.bind().await {
                Ok(endpoint) => {
                    bound = Some(endpoint);
                    break 'ports;
                }
                Err(BindError::Sockets { source, .. })
                    if previous == Some(port) && source.kind() == std::io::ErrorKind::AddrInUse =>
                {
                    let Some(ms) = delays.next() else { break };
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                }
                Err(_) => break,
            }
        }
    }
    let endpoint = match bound {
        Some(endpoint) => endpoint,
        None => builder()
            .bind()
            .await
            .context("failed to bind Iroh endpoint")?,
    };
    if let Some(addr) = endpoint
        .bound_sockets()
        .into_iter()
        .find(|addr| addr.is_ipv4())
        && previous != Some(addr.port())
        && let Err(err) = std::fs::write(port_file, addr.port().to_string())
    {
        log::warn!("could not remember the local sync port: {err}");
    }
    Ok(endpoint)
}

fn dial_target(mut addr: EndpointAddr, direct_only: bool) -> EndpointAddr {
    if direct_only {
        // Drop stale relay hints from stored addresses and remote pairing tickets.
        // An empty address set allows local mDNS to discover the peer.
        addr.addrs.retain(|a| matches!(a, TransportAddr::Ip(_)));
    }
    addr
}

enum ConnectionEvent {
    Connected,
    Heartbeat,
}

struct LivePeer {
    conn: Connection,
    name: String,
    direct: bool,
    free_bytes: Option<u64>,
    total_bytes: Option<u64>,
    missed_pings: u8,
}

struct NodeInner {
    playback: Mutex<playback::Live>,
    listening: Mutex<listening::Room>,
    library: RwLock<library::Published>,
    remote_catalog: Mutex<Option<Arc<library::Snapshot>>>,
    data_dir: PathBuf,
    storage_root: Option<PathBuf>,
    device_name: String,
    identity: IdentityKeypair,
    endpoint_id: String,
    callback: Arc<dyn StorageCallback>,
    endpoint: RwLock<Option<Endpoint>>,
    lifecycle_lock: AsyncMutex<()>,
    in_flight_rpcs: AtomicUsize,
    direct_only: Mutex<bool>,
    pairing: Mutex<Option<ActivePairing>>,
    peers: Mutex<Vec<PairedPeer>>,
    live: Mutex<HashMap<String, LivePeer>>,
    /// Direct socket address hints populated by `pair_with_ticket` or local tests.
    peer_addr_hints: Mutex<HashMap<String, EndpointAddr>>,
}

struct InFlightGuard(Arc<NodeInner>);

impl InFlightGuard {
    fn enter(inner: &Arc<NodeInner>) -> Self {
        inner.in_flight_rpcs.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(inner))
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.0.in_flight_rpcs.fetch_sub(1, Ordering::Relaxed);
    }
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
            for addr in peer.direct_addrs {
                if !existing.direct_addrs.contains(&addr) {
                    existing.direct_addrs.push(addr);
                }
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
        event: ConnectionEvent,
        endpoint_id: String,
        conn: Connection,
        name: String,
        free_bytes: Option<u64>,
        total_bytes: Option<u64>,
    ) {
        let direct = conn_is_direct(&conn);
        let observed_ips: Vec<String> = conn
            .paths()
            .iter()
            .filter_map(|p| match p.remote_addr() {
                TransportAddr::Ip(sa) => Some(sa.to_string()),
                _ => None,
            })
            .collect();
        if !observed_ips.is_empty() {
            let mut peers = self.peers.lock().unwrap();
            if let Some(p) = peers.iter_mut().find(|p| p.endpoint_id == endpoint_id) {
                let mut changed = false;
                for ip in observed_ips {
                    if !p.direct_addrs.contains(&ip) {
                        p.direct_addrs.push(ip);
                        changed = true;
                    }
                }
                if p.direct_addrs.len() > 8 {
                    let keep_from = p.direct_addrs.len() - 8;
                    p.direct_addrs.drain(..keep_from);
                    changed = true;
                }
                if changed {
                    self.save_peers(&peers);
                }
            }
        }
        let count = {
            let mut live = self.live.lock().unwrap();
            live.retain(|_, lp| lp.conn.close_reason().is_none());
            let prev = live.get(&endpoint_id);
            // Only the current connection may refresh its heartbeat. A reply
            // from an older path can arrive after the peer has restarted.
            if matches!(event, ConnectionEvent::Heartbeat)
                && prev.is_none_or(|p| p.conn.stable_id() != conn.stable_id())
            {
                return;
            }
            let merged_free = free_bytes.or_else(|| prev.and_then(|p| p.free_bytes));
            let merged_total = total_bytes.or_else(|| prev.and_then(|p| p.total_bytes));
            let merged_name = if name.trim().is_empty() {
                prev.map(|p| p.name.clone())
                    .unwrap_or_else(|| "Lytt device".to_string())
            } else {
                name
            };
            live.insert(
                endpoint_id,
                LivePeer {
                    conn,
                    name: merged_name,
                    direct,
                    free_bytes: merged_free,
                    total_bytes: merged_total,
                    missed_pings: 0,
                },
            );
            live.len()
        };
        self.callback.on_connection_changed(count);
    }

    fn remove_live_if_same(&self, endpoint_id: &str, stable_id: usize) {
        let count = {
            let mut live = self.live.lock().unwrap();
            if live
                .get(endpoint_id)
                .is_some_and(|lp| lp.conn.stable_id() == stable_id)
                && let Some(lp) = live.remove(endpoint_id)
            {
                lp.conn.close(0u32.into(), b"stale");
            }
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
                playback: Default::default(),
                listening: Mutex::new(listening::Room::open(&data_dir)?),
                library: Default::default(),
                remote_catalog: Default::default(),
                data_dir,
                storage_root,
                device_name: device_name.into(),
                identity,
                endpoint_id,
                callback,
                endpoint: RwLock::new(None),
                lifecycle_lock: AsyncMutex::new(()),
                in_flight_rpcs: AtomicUsize::new(0),
                direct_only: Mutex::new(false),
                pairing: Mutex::new(None),
                peers: Mutex::new(peers),
                live: Mutex::new(HashMap::new()),
                peer_addr_hints: Mutex::new(HashMap::new()),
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
            self.inner.remote_catalog.lock().unwrap().take();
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
        let _guard = self.inner.lifecycle_lock.lock().await;
        self.stop_locked().await;
        *self.inner.direct_only.lock().unwrap() = direct_only;
        let mode = relay_mode(direct_only, None);
        let mode_label = match &mode {
            RelayMode::Disabled => "direct-only".to_string(),
            RelayMode::Default => "n0-default".to_string(),
            RelayMode::Staging => "n0-staging".to_string(),
            RelayMode::Custom(map) => {
                let urls: Vec<String> = map
                    .urls::<Vec<_>>()
                    .into_iter()
                    .map(|u| u.to_string())
                    .collect();
                format!("custom({})", urls.join(","))
            }
        };
        let key = atlify_net::load_or_create_secret_key(&self.inner.key_path())?;
        let ep =
            bind_lytt_endpoint_with_mode(key, mode, &self.inner.key_path(), DEFAULT_LYTT_LAN_PORT)
                .await?;
        let peer_count = self.inner.peers.lock().unwrap().len();
        log::info!(
            "lytt-sync started: id={} mode={} paired_peers={}",
            self.inner.endpoint_id,
            mode_label,
            peer_count
        );
        self.spawn_endpoint_tasks(ep);
        Ok(self.status())
    }

    fn spawn_endpoint_tasks(&self, ep: Endpoint) {
        *self.inner.endpoint.write().unwrap() = Some(ep.clone());

        // Accept loop for incoming pairing and RPC connections.
        let inner_accept = Arc::clone(&self.inner);
        let ep_accept = ep.clone();
        tokio::spawn(ep_accept.closed().run_until(async move {
            while let Some(incoming) = ep_accept.accept().await {
                let inner_conn = Arc::clone(&inner_accept);
                tokio::spawn(async move {
                    match incoming.await {
                        Ok(conn) => serve_connection(inner_conn, conn, true).await,
                        Err(err) => log::warn!("lytt-sync incoming handshake failed: {err:#}"),
                    }
                });
            }
        }));

        // Cancel the entire task on close, including relay startup and active
        // dials. A notification between interval ticks can otherwise be missed.
        let inner_dial = Arc::clone(&self.inner);
        let ep_dial = ep;
        tokio::spawn(ep_dial.closed().run_until(async move {
            if !*inner_dial.direct_only.lock().unwrap() {
                let _ = tokio::time::timeout(Duration::from_secs(4), ep_dial.online()).await;
                let relays: Vec<String> =
                    ep_dial.addr().relay_urls().map(|u| u.to_string()).collect();
                log::info!("lytt-sync endpoint online: home_relays={relays:?}");
            }
            let mut interval = tokio::time::interval(MAINTAIN_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                maintain_peer_connections(&inner_dial, &ep_dial).await;
            }
        }));
    }

    /// Restarts the endpoint with a new `direct_only` relay policy.
    pub async fn set_direct_only(&self, direct_only: bool) -> Result<SyncStatus> {
        self.start(direct_only).await
    }

    /// Notifies the Iroh 1.7 endpoint that the host network interface changed (Android Wi-Fi/cellular).
    pub async fn network_change(&self) {
        let ep = self.inner.endpoint.read().unwrap().clone();
        if let Some(ep) = ep {
            ep.network_change().await;
        }
    }

    /// Cleanly shuts down the Iroh endpoint and clears live connections.
    pub async fn stop(&self) {
        let _guard = self.inner.lifecycle_lock.lock().await;
        self.stop_locked().await;
    }

    async fn stop_locked(&self) {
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
        self.pair_with_ticket_and_addr(raw_ticket, None).await
    }

    async fn pair_with_ticket_and_addr(
        &self,
        raw_ticket: &str,
        explicit_addr: Option<EndpointAddr>,
    ) -> Result<PairedPeer> {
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

        let target = if let Some(addr) = explicit_addr.clone() {
            addr
        } else {
            let mut addrs = Vec::new();
            if let Some(ref relay_str) = verified.payload.relay_hint
                && let Ok(url) = relay_str.parse::<RelayUrl>()
            {
                addrs.push(TransportAddr::Relay(url));
            }
            EndpointAddr::from_parts(peer_id, addrs)
        };
        let target = dial_target(target, *self.inner.direct_only.lock().unwrap());
        let conn = tokio::time::timeout(
            Duration::from_secs(15),
            ep.connect(target.clone(), SYNC_ALPN),
        )
        .await
        .context("timed out connecting to peer over Iroh")??;

        let resp = tokio::time::timeout(
            PING_TIMEOUT,
            send_rpc(
                &conn,
                &WireRequest::Pair {
                    ticket_secret: verified.payload.secret.clone(),
                    device_name: self.inner.device_name.clone(),
                },
            ),
        )
        .await
        .context("timed out waiting for pairing reply")??;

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
                    direct_addrs: Vec::new(),
                    paired_at_ms: now,
                    last_seen_ms: now,
                };
                self.inner.upsert_peer(peer.clone());
                if let Some(addr) = explicit_addr {
                    self.inner
                        .peer_addr_hints
                        .lock()
                        .unwrap()
                        .insert(peer.endpoint_id.clone(), addr);
                }
                self.inner.record_live(
                    ConnectionEvent::Connected,
                    peer.endpoint_id.clone(),
                    conn.clone(),
                    peer.name.clone(),
                    None,
                    None,
                );
                // Critical: serve incoming RPC streams over this outbound QUIC connection too!
                let inner_srv = Arc::clone(&self.inner);
                tokio::spawn(async move {
                    serve_connection(inner_srv, conn, false).await;
                });
                Ok(peer)
            }
            WireResponse::PairResult {
                accepted: false,
                error,
                ..
            } => {
                conn.close(0u32.into(), b"pair rejected");
                bail!(error.unwrap_or_else(|| "pairing was rejected by peer".to_string()))
            }
            WireResponse::Error(msg) => {
                conn.close(0u32.into(), b"pair error");
                bail!("{msg}")
            }
            other => {
                conn.close(0u32.into(), b"pair unexpected");
                bail!("unexpected pairing reply: {other:?}")
            }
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
        self.dial_primary_peer().await
    }

    async fn dial_primary_peer(&self) -> Result<(String, Connection)> {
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
            .ok_or_else(|| anyhow!("no Phone paired yet"))?;
        let conn = dial_paired_peer(&self.inner, &ep, &peer).await?;
        let resp = tokio::time::timeout(
            PING_TIMEOUT,
            send_rpc(
                &conn,
                &WireRequest::Ping {
                    device_name: self.inner.device_name.clone(),
                },
            ),
        )
        .await
        .context("peer did not answer ping")??;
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
            ConnectionEvent::Connected,
            peer.endpoint_id.clone(),
            conn.clone(),
            name,
            free_bytes,
            total_bytes,
        );
        Ok((peer.endpoint_id, conn))
    }

    /// Sends an RPC to the primary paired peer, automatically reconnecting once if the cached
    /// QUIC connection closed or timed out.
    async fn send_rpc_with_retry(
        &self,
        req: &WireRequest,
        timeout: Duration,
    ) -> Result<WireResponse> {
        let _in_flight = InFlightGuard::enter(&self.inner);
        let (peer_id, conn) = self.active_connection().await?;
        let first_id = conn.stable_id();
        match tokio::time::timeout(timeout, send_rpc(&conn, req)).await {
            Ok(Ok(resp)) => Ok(resp),
            first_err => {
                let reason = match first_err {
                    Ok(Err(e)) => format!("{e:#}"),
                    Err(_) => "timed out waiting for peer reply".to_string(),
                    Ok(Ok(_)) => unreachable!(),
                };
                log::warn!("lytt-sync RPC failed on conn {first_id} ({reason}); redialing once");
                self.inner.remove_live_if_same(&peer_id, first_id);
                let (_, fresh_conn) = self.dial_primary_peer().await?;
                tokio::time::timeout(timeout, send_rpc(&fresh_conn, req))
                    .await
                    .context("timed out waiting for peer reply after reconnect")?
            }
        }
    }

    /// Lists audio & playlist files plus `.kompakt-music-state.json` on the paired peer over Iroh.
    pub async fn rpc_list_files(
        &self,
    ) -> Result<(Vec<RemoteAudioFile>, Option<String>, StorageStats)> {
        match self
            .send_rpc_with_retry(&WireRequest::ListFiles, METADATA_RPC_TIMEOUT)
            .await?
        {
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
        let req = WireRequest::PutFile {
            rel_path: rel_path.to_string(),
            bytes,
        };
        match self.send_rpc_with_retry(&req, TRANSFER_RPC_TIMEOUT).await? {
            WireResponse::Ok => Ok(()),
            WireResponse::Error(e) => bail!("{e}"),
            other => bail!("unexpected PutFile reply: {other:?}"),
        }
    }

    /// Deletes one file on the paired peer over Iroh QUIC.
    pub async fn rpc_delete_file(&self, rel_path: &str) -> Result<()> {
        let req = WireRequest::DeleteFile {
            rel_path: rel_path.to_string(),
        };
        match self.send_rpc_with_retry(&req, METADATA_RPC_TIMEOUT).await? {
            WireResponse::Ok => Ok(()),
            WireResponse::Error(e) => bail!("{e}"),
            other => bail!("unexpected DeleteFile reply: {other:?}"),
        }
    }

    /// Reads one file (e.g. `.kompakt-music-state.json`) from the paired peer over Iroh QUIC.
    pub async fn rpc_get_file(&self, rel_path: &str) -> Result<Option<Vec<u8>>> {
        let req = WireRequest::GetFile {
            rel_path: rel_path.to_string(),
        };
        match self.send_rpc_with_retry(&req, METADATA_RPC_TIMEOUT).await? {
            WireResponse::FileData { found: true, bytes } => Ok(Some(bytes)),
            WireResponse::FileData { found: false, .. } => Ok(None),
            WireResponse::Error(e) => bail!("{e}"),
            other => bail!("unexpected GetFile reply: {other:?}"),
        }
    }
}

fn conn_is_direct(conn: &Connection) -> bool {
    conn.paths().iter().any(|p| p.is_selected() && p.is_ip())
}

async fn dial_paired_peer(
    inner: &Arc<NodeInner>,
    ep: &Endpoint,
    peer: &PairedPeer,
) -> Result<Connection> {
    let hint = inner
        .peer_addr_hints
        .lock()
        .unwrap()
        .get(&peer.endpoint_id)
        .cloned();
    let direct_only = *inner.direct_only.lock().unwrap();
    if let Some(hint) = hint {
        let hint = dial_target(hint, direct_only);
        let conn = tokio::time::timeout(Duration::from_secs(12), ep.connect(hint, SYNC_ALPN))
            .await
            .context("peer dial timed out")??;
        let inner_srv = Arc::clone(inner);
        let conn_srv = conn.clone();
        tokio::spawn(async move {
            serve_connection(inner_srv, conn_srv, false).await;
        });
        return Ok(conn);
    }

    let peer_id: EndpointId = peer
        .endpoint_id
        .parse()
        .map_err(|e| anyhow!("invalid paired endpoint id: {e}"))?;
    if !direct_only {
        let _ = tokio::time::timeout(Duration::from_secs(3), ep.online()).await;
    }

    // Attempt 1: bare EndpointId uses configured discovery (only mDNS in direct mode). Passing any
    // non-empty TransportAddr list causes Iroh 1.7 to skip AddressLookup.
    let first_attempt = tokio::time::timeout(
        Duration::from_secs(12),
        ep.connect(EndpointAddr::new(peer_id), SYNC_ALPN),
    )
    .await;
    let conn = match first_attempt {
        Ok(Ok(conn)) => conn,
        other => {
            let last_err = match other {
                Ok(Err(e)) => anyhow!("discovery dial failed: {e:#}"),
                Err(_) => anyhow!("discovery dial timed out"),
                Ok(Ok(_)) => unreachable!(),
            };
            // Attempt 2: try cached direct LAN addresses (works even in direct-only mode when
            // multicast mDNS is blocked) plus relay hints when relays are enabled.
            let mut fallback_addrs: Vec<TransportAddr> = Vec::new();
            for raw_ip in &peer.direct_addrs {
                if let Ok(sa) = raw_ip.parse::<std::net::SocketAddr>() {
                    let ta = TransportAddr::Ip(sa);
                    if !fallback_addrs.contains(&ta) {
                        fallback_addrs.push(ta);
                    }
                }
            }
            if !direct_only {
                if let Some(ref r) = peer.relay_url
                    && let Ok(url) = r.parse::<RelayUrl>()
                {
                    let ta = TransportAddr::Relay(url);
                    if !fallback_addrs.contains(&ta) {
                        fallback_addrs.push(ta);
                    }
                }
                for url in ep.addr().relay_urls() {
                    let ta = TransportAddr::Relay(url.clone());
                    if !fallback_addrs.contains(&ta) {
                        fallback_addrs.push(ta);
                    }
                }
            }
            if fallback_addrs.is_empty() {
                return Err(last_err);
            }
            let fallback_addr = EndpointAddr::from_parts(peer_id, fallback_addrs);
            tokio::time::timeout(
                Duration::from_secs(10),
                ep.connect(fallback_addr, SYNC_ALPN),
            )
            .await
            .with_context(|| format!("fallback dial timed out (after {last_err:#})"))??
        }
    };

    // Always serve incoming streams over outbound connections too so either peer can initiate RPCs.
    let inner_srv = Arc::clone(inner);
    let conn_srv = conn.clone();
    tokio::spawn(async move {
        serve_connection(inner_srv, conn_srv, false).await;
    });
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
            // Never disturb or time out an active connection while an RPC/file transfer is in flight.
            if inner.in_flight_rpcs.load(Ordering::Relaxed) > 0 {
                continue;
            }
            match tokio::time::timeout(
                PING_TIMEOUT,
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
                        ConnectionEvent::Heartbeat,
                        peer.endpoint_id.clone(),
                        conn,
                        device_name,
                        free_bytes,
                        total_bytes,
                    );
                }
                err => {
                    log::warn!(
                        "lytt-sync heartbeat ping to {} failed: {:?}",
                        peer.name,
                        err
                    );
                    // Require two consecutive missed pings (or an already-closed connection)
                    // before tearing down a live peer session.
                    let should_close = conn.close_reason().is_some() || {
                        let mut live = inner.live.lock().unwrap();
                        if let Some(lp) = live
                            .get_mut(&peer.endpoint_id)
                            .filter(|lp| lp.conn.stable_id() == conn.stable_id())
                        {
                            lp.missed_pings = lp.missed_pings.saturating_add(1);
                            lp.missed_pings >= 2
                        } else {
                            true
                        }
                    };
                    if should_close && inner.in_flight_rpcs.load(Ordering::Relaxed) == 0 {
                        conn.close(0u32.into(), b"ping timeout");
                        let _ = inner.prune_closed();
                    }
                }
            }
            continue;
        }
        match dial_paired_peer(inner, ep, &peer).await {
            Ok(conn) => {
                match tokio::time::timeout(
                    PING_TIMEOUT,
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
                        let direct = conn_is_direct(&conn);
                        log::info!(
                            "lytt-sync connected to {} ({}) via {}",
                            device_name,
                            peer.endpoint_id,
                            if direct { "direct" } else { "relay" }
                        );
                        inner.touch_peer_seen(&peer.endpoint_id, Some(&device_name));
                        inner.record_live(
                            ConnectionEvent::Connected,
                            peer.endpoint_id.clone(),
                            conn,
                            device_name,
                            free_bytes,
                            total_bytes,
                        );
                    }
                    other => {
                        log::warn!(
                            "lytt-sync initial ping to {} failed: {:?}",
                            peer.name,
                            other
                        );
                        conn.close(0u32.into(), b"init ping failed");
                    }
                }
            }
            Err(err) => {
                log::warn!(
                    "lytt-sync could not reach {} ({}): {err:#}",
                    peer.name,
                    peer.endpoint_id
                );
            }
        }
    }
}

async fn serve_connection(inner: Arc<NodeInner>, conn: Connection, inbound: bool) {
    let remote_id = conn.remote_id().to_string();
    if inbound && inner.is_paired(&remote_id) {
        let peer_name = inner
            .peers
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.endpoint_id == remote_id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Lytt device".to_string());
        inner.touch_peer_seen(&remote_id, None);
        // A sleeping or restarted player can dial back while the old QUIC
        // connection is still awaiting a timeout. Route new requests to this
        // authenticated connection and let existing streams finish.
        inner.record_live(
            ConnectionEvent::Connected,
            remote_id.clone(),
            conn.clone(),
            peer_name,
            None,
            None,
        );
    }

    while let Ok((send, recv)) = conn.accept_bi().await {
        let inner_req = Arc::clone(&inner);
        let remote_req = remote_id.clone();
        let conn_req = conn.clone();
        // Handle every bidirectional stream concurrently so a large PutFile never blocks Ping/ListFiles.
        tokio::spawn(async move {
            handle_bi_stream(inner_req, remote_req, conn_req, send, recv).await;
        });
    }
    let _ = inner.prune_closed();
}

async fn handle_bi_stream(
    inner: Arc<NodeInner>,
    remote_id: String,
    conn: Connection,
    mut send: SendStream,
    mut recv: RecvStream,
) {
    let Ok(bytes) = read_frame(&mut recv).await else {
        return;
    };
    let Ok(req) = decode_request(&bytes) else {
        if let Ok(out) = encode_response(&WireResponse::Error("bad request".into())) {
            let _ = write_frame(&mut send, &out).await;
            let _ = send.finish();
        }
        return;
    };
    let resp = dispatch_request_async(inner, remote_id, conn, req).await;
    if let Ok(out) = encode_response(&resp) {
        let _ = write_frame(&mut send, &out).await;
        let _ = send.finish();
    }
}

async fn dispatch_request_async(
    inner: Arc<NodeInner>,
    remote_id: String,
    conn: Connection,
    req: WireRequest,
) -> WireResponse {
    match req {
        WireRequest::PlayerControl(body) => listening::receive(&inner, &remote_id, body).await,
        WireRequest::Listening { .. }
        | WireRequest::Storage { .. }
        | WireRequest::RemoveDownload { .. }
        | WireRequest::ListFiles
        | WireRequest::PutFile { .. }
        | WireRequest::DeleteFile { .. }
        | WireRequest::GetFile { .. }
        | WireRequest::Catalog { .. }
        | WireRequest::AudioPart { .. } => {
            if !inner.is_paired(&remote_id) {
                return WireResponse::Error("device is not paired".into());
            }
            tokio::task::spawn_blocking(move || dispatch_request(&inner, &remote_id, &conn, req))
                .await
                .unwrap_or_else(|e| WireResponse::Error(format!("storage task failed: {e}")))
        }
        other => dispatch_request(&inner, &remote_id, &conn, other),
    }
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
                direct_addrs: Vec::new(),
                paired_at_ms: now,
                last_seen_ms: now,
            });
            inner.record_live(
                ConnectionEvent::Connected,
                remote_id.to_string(),
                conn.clone(),
                clean_name,
                None,
                None,
            );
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
                WireRequest::PlayerControl(_) => WireResponse::Error("Use live connection".into()),
                WireRequest::Listening { known } => listening::snapshot(inner, remote_id, known),
                WireRequest::Playback { claim } => {
                    if inner.snapshot_status().active_peer_id.as_deref() != Some(remote_id) {
                        return WireResponse::Error("player is no longer active".into());
                    }
                    inner.playback.lock().unwrap().respond(claim)
                }
                WireRequest::Storage { .. } | WireRequest::RemoveDownload { .. } => {
                    storage::request(inner, remote_id, other).unwrap_or_else(|_| {
                        WireResponse::Error(
                            "Check the connection, permissions and latest storage settings".into(),
                        )
                    })
                }
                WireRequest::ListFiles => handle_list_files(inner),
                WireRequest::PutFile { rel_path, bytes } => {
                    handle_put_file(inner, &rel_path, &bytes)
                }
                WireRequest::DeleteFile { rel_path } => handle_delete_file(inner, &rel_path),
                WireRequest::GetFile { rel_path } => handle_get_file(inner, &rel_path),
                WireRequest::Catalog { offset, revision } => inner
                    .library
                    .read()
                    .unwrap()
                    .page(offset as usize, revision),
                WireRequest::AudioPart {
                    rel_path,
                    index,
                    version,
                } => audio::serve(inner, &rel_path, index, version)
                    .unwrap_or_else(|_| WireResponse::Error("Audio unavailable or changed".into())),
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
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            return WireResponse::Error(
                "Phone denied storage access — enable All Files Access in Lytt Settings on your phone"
                    .into(),
            );
        }
        return WireResponse::Error(format!("create parent dir failed: {e}"));
    }
    let tmp = target.with_extension("lytt.tmp");
    if let Err(e) = std::fs::write(&tmp, bytes) {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            return WireResponse::Error(
                "Phone denied storage write — enable All Files Access in Lytt Settings on your phone"
                    .into(),
            );
        }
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

    #[tokio::test]
    async fn direct_restarts_reuse_the_fallback_port() -> Result<()> {
        let data = tempfile::tempdir()?;
        let path = data.path().join("iroh_node.key");
        let key = iroh::SecretKey::generate();
        let occupied = std::net::UdpSocket::bind("0.0.0.0:0")?;
        let preferred = occupied.local_addr()?.port();
        // A lasting conflict must still allow startup on a new port.
        std::fs::write(path.with_extension("port"), preferred.to_string())?;
        let open =
            || bind_lytt_endpoint_with_mode(key.clone(), RelayMode::Disabled, &path, preferred);
        let port = |ep: &Endpoint| {
            ep.bound_sockets()
                .into_iter()
                .find(|a| a.is_ipv4())
                .unwrap()
                .port()
        };
        let first = open().await?;
        let fallback = port(&first);
        assert_ne!(preferred, fallback);
        first.close().await;
        // The dial task can still hold the last endpoint clone when the
        // player starts again. The UDP port is busy until that task exits.
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            drop(first);
        });
        // Keep the address the phone remembers even if the preferred port
        // becomes free while the computer is asleep.
        drop(occupied);
        let next = open().await?;
        release.await?;
        assert_eq!(port(&next), fallback);
        next.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn immediate_stop_releases_background_tasks() -> Result<()> {
        let data = tempfile::tempdir()?;
        let node = LyttSyncNode::open(data.path(), None, "Phone", Arc::new(NoopStorageCallback))?;
        let inner = Arc::downgrade(&node.inner);
        node.start(true).await?;
        // Stop before the spawned tasks get a chance to start waiting.
        node.stop().await;
        drop(node);
        tokio::time::timeout(Duration::from_secs(3), async {
            while inner.strong_count() != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        Ok(())
    }

    #[tokio::test]
    async fn direct_only_keeps_only_lan_discovery() {
        let data = tempfile::tempdir().unwrap();
        let key = iroh::SecretKey::generate();
        let endpoint = bind_lytt_endpoint_with_mode(
            key,
            RelayMode::Disabled,
            &data.path().join("iroh_node.key"),
            DEFAULT_LYTT_LAN_PORT,
        )
        .await
        .unwrap();
        assert_eq!(endpoint.address_lookup().unwrap().len(), 1);
        assert!(endpoint.addr().relay_urls().next().is_none());
        endpoint.close().await;
    }

    #[test]
    fn direct_only_ignores_relay_hints() {
        let id = iroh::SecretKey::generate().public();
        let relay = TransportAddr::Relay("https://example.invalid".parse().unwrap());
        let ip = TransportAddr::Ip(([127, 0, 0, 1], 9000).into());
        let addr = EndpointAddr::from_parts(id, [relay.clone(), ip.clone()]);
        assert_eq!(dial_target(addr.clone(), false), addr);
        assert_eq!(dial_target(addr, true), EndpointAddr::from_parts(id, [ip]));
        let relay_only = EndpointAddr::from_parts(id, [relay]);
        assert_eq!(dial_target(relay_only, true), EndpointAddr::new(id));
    }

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

    struct RecordingCallback {
        changed: Mutex<Vec<String>>,
    }

    impl StorageCallback for RecordingCallback {
        fn on_files_changed(&self, rel_path: &str) {
            self.changed.lock().unwrap().push(rel_path.to_string());
        }

        fn storage_stats(&self) -> StorageStats {
            StorageStats {
                free_bytes: Some(8 * 1024 * 1024 * 1024),
                total_bytes: Some(32 * 1024 * 1024 * 1024),
            }
        }
    }

    async fn start_local_node(node: &LyttSyncNode) -> EndpointAddr {
        let _guard = node.inner.lifecycle_lock.lock().await;
        node.stop_locked().await;
        let key = atlify_net::load_or_create_secret_key(&node.inner.key_path()).unwrap();
        let ep = Endpoint::builder(iroh::endpoint::presets::Minimal)
            .secret_key(key)
            .alpns(vec![SYNC_ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let addr = ep.addr();
        node.spawn_endpoint_tasks(ep);
        addr
    }

    #[tokio::test]
    async fn fresh_inbound_connection_replaces_a_stale_route_for_audio() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let open = |name: &str| {
            LyttSyncNode::open(
                dir.path().join(name),
                None,
                name,
                Arc::new(NoopStorageCallback),
            )
        };
        let phone = open("Phone")?;
        let old = open("Computer")?;
        let phone_addr = start_local_node(&phone).await;
        let addr = start_local_node(&old).await;
        let ticket = old.begin_pairing(120)?;
        phone
            .pair_with_ticket_and_addr(&ticket.ticket, Some(addr))
            .await?;
        let (_, stale) = phone.active_connection().await?;
        assert!(phone.catalog().await?.1.is_empty());

        // The old process has gone away from the user's perspective but
        // the phone has yet to time it out. The computer dials back first.
        let fresh = open("Computer")?;
        assert_eq!(old.endpoint_id(), fresh.endpoint_id());
        let path = dir.path().join("note.wav");
        std::fs::write(&path, [42; 200])?;
        let listing = fresh.publish(vec![library::Local {
            path,
            title: "Note".into(),
            artist: String::new(),
            secs: None,
            category: 0,
            relative: None,
        }])?;
        start_local_node(&fresh).await;
        let ep = fresh.inner.endpoint.read().unwrap().clone().unwrap();
        let incoming = ep.connect(phone_addr, SYNC_ALPN).await?;
        tokio::spawn(serve_connection(
            fresh.inner.clone(),
            incoming.clone(),
            false,
        ));
        let ping = WireRequest::Ping {
            device_name: "Computer".into(),
        };
        assert!(matches!(
            send_rpc(&incoming, &ping).await?,
            WireResponse::Pong { .. }
        ));
        assert!(stale.close_reason().is_none());
        phone.inner.record_live(
            ConnectionEvent::Heartbeat,
            old.endpoint_id(),
            stale,
            "Computer".into(),
            None,
            None,
        );
        let (_, tracks) = phone.catalog().await?;
        assert_eq!(tracks.len(), 1);
        let shared = format!("Shared/{}", library::name(&listing[0].1));
        let mut audio = phone.open_audio(&shared).await?;
        assert_eq!(audio.part(0).await?, [42; 200]);
        old.stop().await;
        fresh.stop().await;
        phone.stop().await;
        Ok(())
    }

    #[test]
    fn paired_catalog_is_bidirectional_and_downloads_are_per_device() -> Result<()> {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
        );
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("phone");
        let storage = dir.path().join("sd");
        std::fs::create_dir_all(storage.join("Music"))?;
        let phone = LyttSyncNode::open(
            &root,
            Some(storage.clone()),
            "Phone",
            Arc::new(NoopStorageCallback),
        )?;
        let desktop = LyttSyncNode::open(
            dir.path().join("desktop"),
            None,
            "Computer",
            Arc::new(NoopStorageCallback),
        )?;
        let data = vec![6; 1_600_000];
        let original = dir.path().join("original.wav");
        let local = storage.join("Music/Recording.wav");
        std::fs::write(&original, &data)?;
        std::fs::write(&local, [8; 1000])?;
        let track = |path: &Path, title: &str| library::Local {
            path: path.into(),
            title: title.into(),
            artist: "Field notes".into(),
            secs: Some(10),
            category: 0,
            relative: None,
        };
        let registration = desktop.publish(vec![track(&original, "One")])?;
        let id = &registration[0].1.id;
        let addr = rt.block_on(start_local_node(&desktop));
        rt.block_on(start_local_node(&phone));
        let ticket = desktop.begin_pairing(120)?;
        rt.block_on(phone.pair_with_ticket_and_addr(&ticket.ticket, Some(addr)))?;
        let mut local_plan = phone.storage_plan(false)?;
        assert!(!local_plan.manageable);
        let mut pending = rt.block_on(desktop.peer_storage(None))?;
        pending.automatic = true;
        assert!(rt.block_on(desktop.peer_storage(Some(pending))).is_err());
        local_plan.manageable = true;
        let mut stale = local_plan.clone();
        stale.pairing.push_str("-old");
        assert!(phone.set_storage(&stale).is_err());
        assert!(!phone.storage_plan(false)?.manageable);
        let mut granted = phone.set_storage(&local_plan)?;
        let mut update = rt.block_on(desktop.peer_storage(None))?;
        assert!(!granted.pairing.is_empty() && update.pairing.is_empty());
        granted.pairing.clear();
        assert_eq!(granted, update);
        update.limit_mib = 512;
        update.automatic = true;
        let changed = rt.block_on(desktop.peer_storage(Some(update.clone())))?;
        assert!(rt.block_on(desktop.peer_storage(Some(update))).is_err());
        let mut persisted = phone.storage_plan(false)?;
        persisted.pairing.clear();
        assert_eq!(changed, persisted);
        assert!(changed.automatic && changed.limit_mib == 512);
        let playing = Playing {
            id: id.clone(),
            position_ms: 5090,
            duration_ms: 10000,
            playing: true,
            offered: false,
        };
        assert!(!desktop.publish_playback(Some(playing.clone())));
        assert_eq!(
            rt.block_on(phone.peer_playback(None))?,
            Some(playing.clone())
        );
        {
            use listening::{Control, EpisodeCard, Lineup};
            let other = "b".repeat(64);
            let mut queue = Lineup {
                items: vec![id.clone(), other.clone()],
                manual: 1,
                name: "Music".into(),
                original: vec![other.clone()],
                repeat: 2,
                shuffle: true,
            };
            desktop.edit_lineup(queue.clone())?;
            desktop.like(id, true)?;
            desktop.publish_episodes(vec![EpisodeCard {
                id: other.clone(),
                title: "Test episode".into(),
                show: "A show".into(),
                secs: 60,
                published: 1,
                status: "available".into(),
            }]);
            let stream = listening::StreamInfo {
                id: id.clone(),
                source: "heim".into(),
                ranges: vec![(0, 258_000), (380_000, 730_000)],
            };
            let categories = std::collections::BTreeMap::from([(id.clone(), 1)]);
            desktop.publish_categories(categories.clone());
            desktop.publish_stream(Some(stream.clone()));
            let first = rt.block_on(phone.listening(0))?;
            assert_eq!(first.categories, Some(categories));
            assert_eq!(first.stream.as_ref().unwrap().ranges, stream.ranges);
            assert_eq!(first.queue, Some(queue.clone()));
            assert!(first.likes.unwrap()[id]);
            assert_eq!(first.episodes.unwrap()[0].id, other);
            assert_eq!(first.now, Some(playing.clone()));
            let next = rt.block_on(phone.listening(first.revision))?;
            assert!(next.queue.is_none() && next.likes.is_none() && next.episodes.is_none());
            assert!(next.categories.is_none() && next.stream.is_some());
            desktop.publish_categories(Default::default());
            desktop.publish_stream(Some(listening::StreamInfo {
                id: other.clone(),
                ..stream
            }));
            let reset = rt.block_on(phone.listening(next.revision))?;
            assert!(reset.categories.unwrap().is_empty());
            assert!(reset.stream.is_none(), "Discard an old track's ranges");
            queue.manual = 2;
            queue.shuffle = false;
            queue.repeat = 0;
            phone.edit_lineup(queue.clone())?;
            phone.like(id, false)?;
            desktop.like(&other, true)?;
            let from_phone = rt.block_on(desktop.listening(0))?;
            assert_eq!(from_phone.queue, Some(queue));
            let merged = from_phone.likes.unwrap();
            assert!(!merged[id] && merged[&other]);
            assert_eq!(rt.block_on(phone.listening(0))?.likes.unwrap(), merged);
            let mut command = Control {
                kind: "seek".into(),
                position: 2000,
                token: first.token + 1,
                ..Default::default()
            };
            assert!(
                rt.block_on(phone.command(&first.peer, command.clone()))
                    .is_err()
            );
            assert!(desktop.next_control().is_none());
            command.token = first.token;
            let reply = rt.block_on(async {
                let sender = phone.command(&first.peer, command);
                let receiver = async {
                    for _ in 0..80 {
                        if let Some((serial, action)) = desktop.next_control() {
                            assert_eq!(action.position, 2000);
                            assert!(desktop.next_control().is_none());
                            desktop.complete_control(serial, true);
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    panic!("player never received the command");
                };
                tokio::join!(sender, receiver).0
            })?;
            assert_eq!(reply, Some(playing.clone()));
        }
        assert!(rt.block_on(phone.peer_playback(Some("other"))).is_err());
        assert!(!desktop.publish_playback(Some(playing.clone())));
        assert_eq!(
            rt.block_on(phone.peer_playback(Some(id)))?,
            Some(playing.clone())
        );
        assert!(desktop.publish_playback(Some(playing.clone())));
        assert!(rt.block_on(phone.peer_playback(None))?.is_none());
        phone.publish_playback(Some(playing.clone()));
        rt.block_on(desktop.peer_playback(Some(id)))?;
        let mut switched = playing.clone();
        switched.id = "a".repeat(64);
        assert!(!phone.publish_playback(Some(switched)));
        let app = mobile::Library::new(&root);
        let refresh = || -> Result<serde_json::Value> {
            Ok(serde_json::from_str(&app.update(
                &phone,
                &rt,
                vec![track(&local, "Two")],
                false,
            )?)?)
        };
        let cards = refresh()?;
        assert_eq!(cards["tracks"][0]["computer"], true);
        assert_eq!(cards["tracks"][0]["downloaded"], false);
        let path = PathBuf::from(cards["tracks"][0]["path"].as_str().unwrap());
        let (_, rows) = rt.block_on(desktop.catalog())?;
        assert_eq!(rows[0].title, "Two");
        let cached = desktop
            .inner
            .remote_catalog
            .lock()
            .unwrap()
            .clone()
            .unwrap();
        assert_eq!(rt.block_on(desktop.catalog())?.1, rows);
        assert!(Arc::ptr_eq(
            &cached,
            desktop
                .inner
                .remote_catalog
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
        ));
        let mut stream = app.open(&phone, rt.clone(), id)?;
        assert_eq!(stream.read_at(1_400_000, 11)?, [6; 11]);
        assert_eq!(stream.read_at(0, 7)?, [6; 7]);
        assert!(!path.exists());
        app.save(&phone, rt.clone(), id)?;
        assert_eq!(refresh()?["tracks"][0]["downloaded"], true);
        assert_eq!(std::fs::read(&path)?, data);
        assert!(
            rt.block_on(desktop.remove_peer_download("not-a-track", &changed))
                .is_err()
        );
        assert!(path.is_file());
        let mut other = changed.clone();
        other.device.push_str("-other");
        assert!(
            rt.block_on(desktop.remove_peer_download(id, &other))
                .is_err()
        );
        phone.publish_playback(Some(playing.clone()));
        assert!(
            rt.block_on(desktop.remove_peer_download(id, &changed))
                .is_err()
        );
        assert!(path.is_file());
        phone.publish_playback(None);
        rt.block_on(desktop.remove_peer_download(id, &changed))?;
        assert!(!path.exists() && original.exists() && local.exists());
        assert!(phone.excluded_downloads()?.contains(id));
        app.save(&phone, rt.clone(), id)?;
        assert!(!phone.excluded_downloads()?.contains(id));
        let mut revoke = changed.clone();
        revoke.manageable = false;
        phone.set_storage(&revoke)?;
        assert!(
            rt.block_on(desktop.remove_peer_download(id, &changed))
                .is_err()
        );
        assert!(path.exists());
        // A newly available copy invalidates the computer's cached revision.
        assert_eq!(rt.block_on(desktop.catalog())?.1.len(), 2);
        app.remove(&phone, &rt, id)?;
        assert!(!path.exists());
        assert_eq!(refresh()?["tracks"][0]["downloaded"], false);
        app.save(&phone, rt.clone(), id)?;
        rt.block_on(phone.stop());
        rt.block_on(desktop.stop());
        let card = &refresh()?["tracks"][0];
        assert_eq!(card["computer"], false);
        assert_eq!(card["downloaded"], true);
        assert_eq!(app.open(&phone, rt.clone(), id)?.read_at(1200, 1)?, [6]);
        assert!(app.remove(&phone, &rt, id).is_err());
        assert_eq!(std::fs::read(&path)?, data);
        assert_eq!(std::fs::read(original)?, data);
        Ok(())
    }

    #[tokio::test]
    async fn phone_pairs_desktop_then_desktop_pushes_large_file_with_concurrent_pings() {
        let desktop_dir = tempfile::tempdir().unwrap();
        let phone_dir = tempfile::tempdir().unwrap();
        let phone_storage = tempfile::tempdir().unwrap();
        let phone_cb = Arc::new(RecordingCallback {
            changed: Mutex::new(Vec::new()),
        });

        let desktop = LyttSyncNode::open(
            desktop_dir.path(),
            None,
            "Desktop",
            Arc::new(NoopStorageCallback),
        )
        .unwrap();
        let phone = LyttSyncNode::open(
            phone_dir.path(),
            Some(phone_storage.path().to_path_buf()),
            "Phone",
            phone_cb.clone(),
        )
        .unwrap();

        let desktop_addr = start_local_node(&desktop).await;
        let phone_addr = start_local_node(&phone).await;

        // Real-world flow: Desktop shows QR, Phone scans it (outbound conn from Phone -> Desktop).
        let session = desktop.begin_pairing(120).unwrap();
        let paired = phone
            .pair_with_ticket_and_addr(&session.ticket, Some(desktop_addr.clone()))
            .await
            .unwrap();
        assert_eq!(paired.name, "Desktop");

        // Give Desktop direct address hint for redial tests (Minimal preset has no DNS/relay).
        desktop
            .inner
            .peer_addr_hints
            .lock()
            .unwrap()
            .insert(phone.endpoint_id(), phone_addr.clone());

        // Both players can use the same connection. The phone sees catalog
        // metadata before it needs a copy and never receives a desktop path.
        let local = desktop_dir.path().join("private-name.wav");
        let body = vec![7u8; 1_600_000];
        std::fs::write(&local, &body).unwrap();
        let registered = desktop
            .publish(vec![library::Local {
                path: local.clone(),
                title: "Morning".into(),
                artist: "Field".into(),
                secs: Some(14),
                category: 0,
                relative: None,
            }])
            .unwrap();
        let token = library::name(&registered[0].1);
        let (_, rows) = phone.catalog().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].relative, None);
        assert_eq!(rows[0].title, "Morning");
        assert!(phone.open_audio("Shared/private-name.wav").await.is_err());
        let mut stream = phone.open_audio(&format!("Shared/{token}")).await.unwrap();
        assert_eq!(stream.part(2).await.unwrap()[0], 7);
        std::fs::write(&local, b"changed").unwrap();
        assert!(stream.part(1).await.is_err());
        // Immediately list files on Phone over the SAME connection Phone initiated!
        let (files, _state, stats) = desktop.rpc_list_files().await.unwrap();
        assert!(files.is_empty());
        assert_eq!(stats.free_bytes, Some(8 * 1024 * 1024 * 1024));

        // Transfer a 4 MiB payload while firing concurrent Ping RPCs on the exact same connection.
        let payload: Vec<u8> = (0..(4 * 1024 * 1024)).map(|i| (i % 251) as u8).collect();
        let expected_hash = hash_audio_bytes(&payload);
        let rel = "Podcasts/All-In/2026-12-31 Episode.mp3";

        let desktop_ping = desktop.clone();
        let ping_task = tokio::spawn(async move {
            for _ in 0..5 {
                let (_, conn) = desktop_ping.active_connection().await.unwrap();
                let resp = send_rpc(
                    &conn,
                    &WireRequest::Ping {
                        device_name: "Desktop".into(),
                    },
                )
                .await
                .unwrap();
                assert!(matches!(resp, WireResponse::Pong { .. }));
            }
        });

        desktop.rpc_put_file(rel, payload).await.unwrap();
        ping_task.await.unwrap();

        let written = std::fs::read(phone_storage.path().join(rel)).unwrap();
        assert_eq!(hash_audio_bytes(&written), expected_hash);
        assert!(phone_cb.changed.lock().unwrap().iter().any(|p| p == rel));

        // List again and verify the file shows up, then delete it.
        let (files_after, _, _) = desktop.rpc_list_files().await.unwrap();
        assert_eq!(files_after.len(), 1);
        assert_eq!(files_after[0].rel_path, rel);
        let mut remote = desktop.open_audio(rel).await.unwrap();
        assert_eq!(remote.size(), written.len() as u64);
        let chunk = atlify_heim::files::PART_BYTES;
        assert_eq!(remote.part(3).await.unwrap(), written[3 * chunk..4 * chunk]);
        assert_eq!(remote.part(0).await.unwrap(), written[..chunk]);
        assert!(remote.part(8).await.is_err());
        assert!(
            desktop
                .open_audio("Music/.kompakt-music-state.json")
                .await
                .is_err()
        );
        assert!(desktop.open_audio("Music/../secret.mp3").await.is_err());
        std::fs::write(phone_storage.path().join(rel), b"replacement").unwrap();
        assert!(remote.part(1).await.is_err());

        desktop.rpc_delete_file(rel).await.unwrap();
        assert!(!phone_storage.path().join(rel).exists());

        // Now force-close the cached connection and verify automatic redial + retry succeeds!
        {
            let live = desktop.inner.live.lock().unwrap();
            for lp in live.values() {
                lp.conn.close(0u32.into(), b"simulated drop");
            }
        }
        let recovery_rel = "Music/Singles/recovered.mp3";
        desktop
            .rpc_put_file(recovery_rel, b"recovered-audio-bytes".to_vec())
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(phone_storage.path().join(recovery_rel)).unwrap(),
            b"recovered-audio-bytes"
        );
        // Verify rpc_get_file reads fresh bytes back over Iroh.
        let fetched = desktop.rpc_get_file(recovery_rel).await.unwrap();
        assert_eq!(
            fetched.as_deref(),
            Some(b"recovered-audio-bytes".as_slice())
        );

        desktop.stop().await;
        phone.stop().await;
    }
}
