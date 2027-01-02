//! BoltFFI 0.32.1 bridge exposing Lytt's Iroh 1.7 peer-to-peer sync engine to Kotlin on Android/Kompakt.

use lytt_sync::mobile::{Library, Reader};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use boltffi::*;
use lytt_sync::{LyttSyncNode, PairedPeer, StorageCallback, StorageStats, SyncStatus};

boltffi::scaffolding!();

#[data]
#[derive(Clone, Debug)]
pub struct LyttFfiError {
    pub message: String,
}

fn ffi_err(e: impl std::fmt::Display) -> LyttFfiError {
    LyttFfiError {
        message: e.to_string(),
    }
}

/// Foreground, user-initiated phone setup. Only the Android UI selects an operation.
#[export]
pub fn phone_home(data_dir: String, action: String, input: String) -> Result<String, LyttFfiError> {
    let (audio, action) = match action.strip_prefix("audio-") {
        Some(a) => (true, a),
        None => (false, action.as_str()),
    };
    if !matches!(action, "start-client" | "confirm-client" | "discard-client") {
        return Err(ffi_err("Unsupported connection request"));
    }
    let root = std::path::Path::new(&data_dir);
    let home = if audio {
        Library::new(root).home
    } else {
        atlify_heim::Home::new(root, atlify_heim::App::Lytt)
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(ffi_err)?
        .block_on(home.phone_action(action, input))
        .map_err(ffi_err)
}

#[data]
#[derive(Clone, Debug)]
pub struct FfiSyncStatus {
    pub running: bool,
    pub endpoint_id: String,
    pub connected_peers: i32,
    pub direct_peers: i32,
    pub direct_only: bool,
    pub pairing_active: bool,
}

impl From<SyncStatus> for FfiSyncStatus {
    fn from(s: SyncStatus) -> Self {
        Self {
            running: s.running,
            endpoint_id: s.endpoint_id,
            connected_peers: s.connected_peers as i32,
            direct_peers: s.direct_peers as i32,
            direct_only: s.direct_only,
            pairing_active: s.pairing_active,
        }
    }
}

#[data]
#[derive(Clone, Debug)]
pub struct FfiPairingSession {
    pub ticket: String,
    pub expires_at_ms: i64,
}

#[data]
#[derive(Clone, Debug)]
pub struct FfiPairedPeer {
    pub endpoint_id: String,
    pub name: String,
    pub paired_at_ms: i64,
    pub last_seen_ms: i64,
}

impl From<PairedPeer> for FfiPairedPeer {
    fn from(p: PairedPeer) -> Self {
        Self {
            endpoint_id: p.endpoint_id,
            name: p.name,
            paired_at_ms: p.paired_at_ms as i64,
            last_seen_ms: p.last_seen_ms as i64,
        }
    }
}

#[data]
#[derive(Copy, Clone, Debug)]
pub struct FfiStorageStats {
    pub free_bytes: i64,
    pub total_bytes: i64,
}

#[export]
pub trait FfiDownloadProgress: Send + Sync {
    fn transferred(&self, done: i64, total: i64);
}

#[export]
pub trait FfiPhoneCallback: Send + Sync {
    fn on_files_changed(&self, rel_path: String);
    fn on_connection_changed(&self, connected_peers: i32);
    fn get_storage_stats(&self) -> FfiStorageStats;
}

struct KotlinStorageBridge {
    cb: Arc<dyn FfiPhoneCallback>,
}

impl StorageCallback for KotlinStorageBridge {
    fn on_files_changed(&self, rel_path: &str) {
        self.cb.on_files_changed(rel_path.to_string());
    }

    fn on_connection_changed(&self, connected_peers: usize) {
        self.cb.on_connection_changed(connected_peers as i32);
    }

    fn storage_stats(&self) -> StorageStats {
        let s = self.cb.get_storage_stats();
        StorageStats {
            free_bytes: (s.free_bytes >= 0).then_some(s.free_bytes as u64),
            total_bytes: (s.total_bytes >= 0).then_some(s.total_bytes as u64),
        }
    }
}

#[export]
pub struct LyttNode {
    home: atlify_heim::Home,
    rt: Arc<tokio::runtime::Runtime>,
    audio: Library,
    streams: Mutex<std::collections::HashMap<i64, Arc<Mutex<Reader>>>>,
    next: std::sync::atomic::AtomicI64,
    node: LyttSyncNode,
}

#[export]
impl LyttNode {
    pub fn publish_stream(&self, json: String) {
        self.node.publish_stream(serde_json::from_str(&json).ok());
    }

    pub fn publish_playback(
        &self,
        id: String,
        position: i64,
        duration: i64,
        playing: bool,
    ) -> bool {
        self.node
            .publish_playback((!id.is_empty()).then_some(lytt_sync::Playing {
                id,
                position_ms: position.max(0) as u64,
                duration_ms: duration.max(position).max(0) as u64,
                playing,
                offered: false,
            }))
    }
    pub fn listening(&self, seen: i64, connected: bool) -> Result<String, LyttFfiError> {
        let view = if connected {
            self.rt
                .block_on(self.node.listening(seen as u64))
                .map_err(ffi_err)?
        } else {
            self.node.local_listening(seen as u64)
        };
        serde_json::to_string(&view).map_err(ffi_err)
    }
    pub fn change_lineup(&self, queue: String) -> Result<(), LyttFfiError> {
        self.node
            .edit_lineup(serde_json::from_str(&queue).map_err(ffi_err)?)
            .map_err(ffi_err)
    }
    pub fn set_like(&self, id: String, liked: bool) -> Result<(), LyttFfiError> {
        self.node.like(&id, liked).map_err(ffi_err)
    }
    pub fn control_player(&self, peer: String, command: String) -> Result<String, LyttFfiError> {
        let action = serde_json::from_str(&command).map_err(ffi_err)?;
        let answer = self
            .rt
            .block_on(self.node.command(&peer, action))
            .map_err(ffi_err)?;
        serde_json::to_string(&answer).map_err(ffi_err)
    }
    pub fn next_control(&self) -> String {
        self.node
            .next_control()
            .and_then(|v| serde_json::to_string(&v).ok())
            .unwrap_or_default()
    }
    pub fn finish_control(&self, serial: i64, ok: bool) {
        self.node.complete_control(serial as u64, ok);
    }
    pub fn peer_playback(&self, claim: String) -> Result<String, LyttFfiError> {
        let remote = self
            .rt
            .block_on(
                self.node
                    .peer_playback((!claim.is_empty()).then_some(claim.as_str())),
            )
            .map_err(ffi_err)?;
        serde_json::to_string(&remote).map_err(ffi_err)
    }
    /// Each update carries the device and revision returned by the last read.
    pub fn storage_plan(
        &self,
        peer: bool,
        initial_backup: bool,
        change: String,
    ) -> Result<String, LyttFfiError> {
        let update = if change.is_empty() {
            None
        } else {
            Some(serde_json::from_str::<lytt_sync::StoragePlan>(&change).map_err(ffi_err)?)
        };
        let plan = if peer {
            self.rt.block_on(self.node.peer_storage(update))
        } else if let Some(next) = update {
            self.node.set_storage(&next)
        } else {
            self.node.storage_plan(initial_backup)
        };
        serde_json::to_string(&plan.map_err(ffi_err)?).map_err(ffi_err)
    }
    pub fn enable_audio(&self, enabled: bool) -> Result<(), LyttFfiError> {
        self.audio.home.set_enabled(enabled).map_err(ffi_err)
    }
    pub fn audio_catalog(&self, local: String, sync: bool) -> Result<String, LyttFfiError> {
        self.audio
            .update(
                &self.node,
                &self.rt,
                serde_json::from_str(&local).map_err(ffi_err)?,
                sync,
            )
            .map_err(ffi_err)
    }
    pub fn backup_audio(&self, id: String) -> Result<(), LyttFfiError> {
        self.audio
            .backup_track(&self.node, &self.rt, &id)
            .map_err(ffi_err)
    }
    pub fn audio_part_bytes(&self) -> i64 {
        atlify_heim::files::PART_BYTES as i64
    }
    pub fn download_audio(
        &self,
        id: String,
        progress: Arc<dyn FfiDownloadProgress>,
    ) -> Result<(), LyttFfiError> {
        self.audio
            .save_with_progress(&self.node, self.rt.clone(), &id, |done, total| {
                progress.transferred(done as i64, total as i64);
            })
            .map_err(ffi_err)
    }
    pub fn remove_download(&self, id: String) -> Result<(), LyttFfiError> {
        self.audio
            .remove(&self.node, &self.rt, &id)
            .map_err(ffi_err)
    }
    pub fn open_track(&self, id: String) -> Result<i64, LyttFfiError> {
        let reader = self
            .audio
            .open(&self.node, self.rt.clone(), &id)
            .map_err(ffi_err)?;
        let key = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.streams
            .lock()
            .unwrap()
            .insert(key, Arc::new(Mutex::new(reader)));
        Ok(key)
    }
    pub fn track_source(&self, key: i64) -> String {
        self.streams
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .map(|reader| reader.lock().unwrap().source().to_string())
            .unwrap_or_default()
    }

    pub fn read_track(&self, key: i64, position: i64, count: i32) -> Result<Vec<u8>, LyttFfiError> {
        let reader = self
            .streams
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or_else(|| ffi_err("closed stream"))?;
        let mut guard = reader.lock().unwrap();
        guard
            .read_at(
                position.try_into().map_err(ffi_err)?,
                count.try_into().map_err(ffi_err)?,
            )
            .map_err(ffi_err)
    }
    pub fn close_track(&self, key: i64) {
        self.streams.lock().unwrap().remove(&key);
    }
    pub fn import_heim(&self, bytes: Vec<u8>) -> Result<String, LyttFfiError> {
        self.home.import(&bytes).map_err(ffi_err)
    }
    pub fn heim_device(&self) -> Result<String, LyttFfiError> {
        if !self.home.configured() {
            return Ok(String::new());
        }
        self.home.device().map_err(ffi_err)
    }
    pub fn heim_enabled(&self) -> bool {
        self.home.enabled()
    }
    pub fn enable_heim(&self, on: bool) -> Result<(), LyttFfiError> {
        self.home.set_enabled(on).map_err(ffi_err)
    }
    pub fn sync_heim(&self, snapshot: String) -> Result<String, LyttFfiError> {
        let local = serde_json::from_str(&snapshot).map_err(ffi_err)?;
        let (report, edits) = self
            .rt
            .block_on(lytt_sync::heim::sync(&self.home, &local, true))
            .map_err(ffi_err)?;
        serde_json::to_string(&(report, edits)).map_err(ffi_err)
    }

    pub fn open(
        data_dir: String,
        storage_root: String,
        device_name: String,
        callback: Arc<dyn FfiPhoneCallback>,
    ) -> Result<Self, LyttFfiError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(ffi_err)?;
        let bridge = Arc::new(KotlinStorageBridge { cb: callback });
        let root = (!storage_root.trim().is_empty()).then(|| PathBuf::from(storage_root));
        let home = atlify_heim::Home::new(std::path::Path::new(&data_dir), atlify_heim::App::Lytt);
        let audio = Library::new(std::path::Path::new(&data_dir));
        let node = LyttSyncNode::open(data_dir, root, device_name, bridge).map_err(ffi_err)?;
        Ok(Self {
            rt: Arc::new(rt),
            node,
            home,
            audio,
            streams: Default::default(),
            next: Default::default(),
        })
    }

    pub fn start_sync_with_mode(&self, direct_only: bool) -> Result<FfiSyncStatus, LyttFfiError> {
        let status = self
            .rt
            .block_on(self.node.start(direct_only))
            .map_err(ffi_err)?;
        Ok(status.into())
    }

    pub fn set_direct_only(&self, direct_only: bool) -> Result<FfiSyncStatus, LyttFfiError> {
        let status = self
            .rt
            .block_on(self.node.set_direct_only(direct_only))
            .map_err(ffi_err)?;
        Ok(status.into())
    }

    pub fn stop_sync(&self) {
        self.rt.block_on(self.node.stop());
    }

    pub fn notify_network_change(&self) {
        self.rt.block_on(self.node.network_change());
    }

    pub fn get_sync_status(&self) -> FfiSyncStatus {
        self.node.status().into()
    }

    pub fn begin_pairing(&self, ttl_secs: i64) -> Result<FfiPairingSession, LyttFfiError> {
        let session = self
            .node
            .begin_pairing(ttl_secs.max(30) as u64)
            .map_err(ffi_err)?;
        Ok(FfiPairingSession {
            ticket: session.ticket,
            expires_at_ms: session.expires_at_ms as i64,
        })
    }

    pub fn cancel_pairing(&self) {
        self.node.cancel_pairing();
    }

    pub fn pair_with_desktop(&self, ticket: String) -> Result<String, LyttFfiError> {
        let peer = self
            .rt
            .block_on(self.node.pair_with_ticket(&ticket))
            .map_err(ffi_err)?;
        Ok(peer.name)
    }

    pub fn list_paired_peers(&self) -> Vec<FfiPairedPeer> {
        self.node
            .list_paired_peers()
            .into_iter()
            .map(Into::into)
            .collect()
    }

    pub fn revoke_peer(&self, endpoint_id: String) -> bool {
        self.node.revoke_peer(&endpoint_id)
    }
}
