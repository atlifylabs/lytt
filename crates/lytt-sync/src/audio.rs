//! Bounded, seekable reads of local tracks on a paired player.
//! One playback stays pinned to one phone, path and file revision.
use super::*;
use anyhow::ensure;
use atlify_heim::files::{MAX_FILE, PART_BYTES};
use lytt_proto::AudioVersion;
use std::io::{Read, Seek, SeekFrom};

fn check_path(path: &str) -> Result<()> {
    ensure!(
        path.len() <= 4096
            && !path.contains(['\\', ':', '\0'])
            && !path
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == ".."),
        "invalid path"
    );
    let ext = Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(
        matches!(
            ext.as_str(),
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "mp4" | "alac"
        ),
        "not an audio track"
    );
    Ok(())
}

pub(crate) fn revision(file: &std::fs::File) -> Result<AudioVersion> {
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && (1..=MAX_FILE).contains(&meta.len()),
        "invalid size"
    );
    Ok(AudioVersion {
        size: meta.len(),
        modified_ns: meta
            .modified()?
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .try_into()?,
    })
}
pub(super) fn serve(
    inner: &NodeInner,
    path: &str,
    index: u32,
    expected: Option<AudioVersion>,
) -> Result<WireResponse> {
    check_path(path)?;
    if let Some(name) = path.strip_prefix("Shared/") {
        let (file, published) = inner.library.read().unwrap().open(name)?;
        ensure!(expected.is_none_or(|v| v == published), "changed track");
        return part(file, index, Some(published));
    }
    let root = inner
        .storage_root
        .as_deref()
        .context("not sharing a library")?;
    let target = sanitize_storage_path(root, path)?;
    let mut parent = root.to_owned();
    for part in path.split('/') {
        parent.push(part);
        ensure!(
            !parent.symlink_metadata()?.is_symlink(),
            "linked files aren't shared"
        );
    }
    part(std::fs::File::open(target)?, index, expected)
}

fn part(
    mut file: std::fs::File,
    index: u32,
    expected: Option<AudioVersion>,
) -> Result<WireResponse> {
    let version = revision(&file)?;
    ensure!(expected.is_none_or(|v| v == version), "track changed");
    let start = u64::from(index) * PART_BYTES as u64;
    ensure!(start < version.size, "past end");
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0; (version.size - start).min(PART_BYTES as u64) as usize];
    file.read_exact(&mut bytes)?;
    ensure!(revision(&file)? == version, "track changed");
    Ok(WireResponse::AudioPart { version, bytes })
}

pub struct PeerAudio {
    node: LyttSyncNode,
    peer: String,
    rel_path: String,
    version: AudioVersion,
    first: Option<Vec<u8>>,
}
impl PeerAudio {
    pub fn size(&self) -> u64 {
        self.version.size
    }
    pub async fn part(&mut self, index: usize) -> Result<Vec<u8>> {
        if index == 0
            && let Some(bytes) = self.first.take()
        {
            return Ok(bytes);
        }
        let (version, bytes) = self
            .node
            .request_audio(
                &self.peer,
                &self.rel_path,
                index.try_into()?,
                Some(self.version),
            )
            .await?;
        ensure!(version == self.version, "track changed");
        Ok(bytes)
    }
}
impl LyttSyncNode {
    /// A suspended peer can leave its connection looking alive for a full
    /// RPC timeout. Only shorten startup when a recently synced home has a copy.
    pub async fn try_peer_audio(&self, path: &str, home_available: bool) -> Result<PeerAudio> {
        let open = self.open_audio(path);
        if home_available {
            tokio::time::timeout(std::time::Duration::from_secs(3), open).await?
        } else {
            open.await
        }
    }
    pub async fn open_audio(&self, path: &str) -> Result<PeerAudio> {
        check_path(path)?;
        let peer = self.status().active_peer_id.context("Player offline")?;
        let (version, bytes) = self.request_audio(&peer, path, 0, None).await?;
        Ok(PeerAudio {
            node: self.clone(),
            peer,
            rel_path: path.into(),
            version,
            first: Some(bytes),
        })
    }
    async fn request_audio(
        &self,
        peer: &str,
        path: &str,
        index: u32,
        version: Option<AudioVersion>,
    ) -> Result<(AudioVersion, Vec<u8>)> {
        let _guard = InFlightGuard::enter(&self.inner);
        let (id, conn) = self.active_connection().await?;
        ensure!(
            peer == id && self.inner.is_paired(&id),
            "paired player changed"
        );
        let request = WireRequest::AudioPart {
            rel_path: path.into(),
            index,
            version,
        };
        let response =
            tokio::time::timeout(METADATA_RPC_TIMEOUT, send_rpc(&conn, &request)).await??;
        let WireResponse::AudioPart { version, bytes } = response else {
            bail!("phone did not return audio")
        };
        let start = u64::from(index) * PART_BYTES as u64;
        ensure!(
            version.size <= MAX_FILE
                && start < version.size
                && bytes.len() as u64 == (version.size - start).min(PART_BYTES as u64),
            "partial audio"
        );
        Ok((version, bytes))
    }
}
