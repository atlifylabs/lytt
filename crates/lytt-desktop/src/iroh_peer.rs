//! Iroh 1.7 peer transport adapter for `lytt-core` and high-contrast QR PNG generator.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use image::{GrayImage, Luma};
use lytt_core::device::{PeerTransport, RemoteFile, STORAGE_ROOT};
use lytt_core::{DeviceInfo, DeviceStatus};
use lytt_sync::LyttSyncNode;
use qrcode::{Color, QrCode};

/// Adapts `LyttSyncNode` (async Iroh 1.7 QUIC) to `lytt-core`'s synchronous `PeerTransport`.
pub struct IrohPeerBridge {
    rt: Arc<tokio::runtime::Runtime>,
    node: LyttSyncNode,
    cached_state_json: Mutex<Option<String>>,
}

impl IrohPeerBridge {
    pub fn new(rt: Arc<tokio::runtime::Runtime>, node: LyttSyncNode) -> Self {
        Self {
            rt,
            node,
            cached_state_json: Mutex::new(None),
        }
    }

    fn to_rel_path(remote: &str) -> Result<&str> {
        let stripped = remote
            .strip_prefix(STORAGE_ROOT)
            .unwrap_or(remote)
            .trim_start_matches('/');
        if stripped.is_empty() {
            bail!("empty remote path");
        }
        Ok(stripped)
    }
}

impl PeerTransport for IrohPeerBridge {
    fn connection(&self) -> DeviceStatus {
        let st = self.node.status();
        if st.connected_peers == 0 {
            return DeviceStatus::Disconnected;
        }
        let id = st.active_peer_id.unwrap_or_else(|| "kompakt".to_string());
        let prefix = if st.direct_peers > 0 {
            "iroh:direct:"
        } else {
            "iroh:relay:"
        };
        DeviceStatus::Connected(DeviceInfo {
            serial: format!("{prefix}{id}"),
            model: st.active_peer_name.unwrap_or_else(|| "Kompakt".to_string()),
            free_bytes: st.free_bytes,
            total_bytes: st.total_bytes,
        })
    }

    fn space(&self) -> Result<(Option<u64>, Option<u64>)> {
        let st = self.node.status();
        Ok((st.free_bytes, st.total_bytes))
    }

    fn list_files(&self, dir: &str) -> Result<Vec<RemoteFile>> {
        let prefix = Self::to_rel_path(dir).unwrap_or("");
        let (files, state_json, _) = self.rt.block_on(self.node.rpc_list_files())?;
        if let Ok(mut guard) = self.cached_state_json.lock() {
            *guard = state_json;
        }
        let out = files
            .into_iter()
            .filter(|f| {
                prefix.is_empty()
                    || f.rel_path == prefix
                    || f.rel_path.starts_with(&format!("{prefix}/"))
            })
            .map(|f| RemoteFile {
                path: format!("{STORAGE_ROOT}/{}", f.rel_path),
                size: f.size_bytes,
                modified_at: f.modified_at,
            })
            .collect();
        Ok(out)
    }

    fn read_text(&self, remote: &str) -> Option<String> {
        if let Ok(rel) = Self::to_rel_path(remote)
            && let Ok(Some(bytes)) = self.rt.block_on(self.node.rpc_get_file(rel))
            && let Ok(text) = String::from_utf8(bytes)
            && !text.trim().is_empty()
        {
            if remote.ends_with(".kompakt-music-state.json")
                && let Ok(mut guard) = self.cached_state_json.lock()
            {
                *guard = Some(text.clone());
            }
            return Some(text);
        }
        if remote.ends_with(".kompakt-music-state.json") {
            return self
                .cached_state_json
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .filter(|s| !s.trim().is_empty());
        }
        None
    }

    fn push(&self, local: &Path, remote: &str, cancel: &AtomicBool) -> Result<u64> {
        if cancel.load(Ordering::Relaxed) {
            bail!("transfer cancelled");
        }
        let rel = Self::to_rel_path(remote)?;
        let bytes =
            std::fs::read(local).with_context(|| format!("could not read {}", local.display()))?;
        let size = bytes.len() as u64;
        if cancel.load(Ordering::Relaxed) {
            bail!("transfer cancelled");
        }
        self.rt.block_on(self.node.rpc_put_file(rel, bytes))?;
        Ok(size)
    }

    fn remove(&self, remote: &str) -> Result<()> {
        let rel = Self::to_rel_path(remote)?;
        self.rt.block_on(self.node.rpc_delete_file(rel))
    }
}

/// Renders a crisp monochrome QR PNG with a generous white quiet zone for E-Ink camera scanning.
pub fn render_qr_png(ticket: &str, data_dir: &Path) -> Result<PathBuf> {
    let code = QrCode::new(ticket.as_bytes()).context("encode pairing QR")?;
    let modules = code.width();
    let quiet = 4usize;
    let total = modules + quiet * 2;
    let scale = (260 / total).max(4);
    let side = (total * scale) as u32;

    let mut img = GrayImage::from_pixel(side, side, Luma([255u8]));
    for y in 0..modules {
        for x in 0..modules {
            if code[(x, y)] == Color::Dark {
                let px0 = ((x + quiet) * scale) as u32;
                let py0 = ((y + quiet) * scale) as u32;
                for dy in 0..scale as u32 {
                    for dx in 0..scale as u32 {
                        img.put_pixel(px0 + dx, py0 + dy, Luma([0u8]));
                    }
                }
            }
        }
    }

    if let Ok(entries) = std::fs::read_dir(data_dir) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("pair-qr-"))
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    let path = data_dir.join(format!("pair-qr-{}.png", atlify_identity::now_epoch_ms()));
    img.save(&path).context("save pairing QR PNG")?;
    Ok(path)
}
