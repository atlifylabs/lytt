//! Iroh 1.7 peer-to-peer sync & QR pairing engine for Lytt built on `atlify-net` & `atlify-identity`.

use std::path::Path;

use anyhow::Result;
use atlify_identity::{AtlifyTicket, IdentityKeypair, TicketKind, TicketPayload, now_epoch_ms};
use iroh::{Endpoint, RelayMode};
use lytt_proto::{SYNC_ALPN, TrackMeta};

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
    let ticket = AtlifyTicket::decode_and_verify(raw, now_epoch_ms())?;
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
}
