//! One authoritative storage plan per player. Only the current pairing can
//! edit a plan that the receiving device explicitly shared with it.
use super::*;
use anyhow::ensure;
use rusqlite::{Connection as Db, params};
use std::collections::HashSet;

// Keep the original MiB wire field and existing quotas. New choices store a
// rounded MiB key and consistently enforce the exact decimal byte count.
const OLD_LIMITS: [u32; 7] = [256, 512, 1024, 2048, 4096, 8192, 16384];
pub const LIMIT_MB: [u32; 15] = [
    250, 500, 1000, 2000, 3000, 4000, 5000, 6000, 8000, 10000, 15000, 20000, 30000, 50000, 100000,
];
pub fn quota_key(mb: u32) -> u32 {
    (u64::from(mb) * 1_000_000 / MIB) as u32
}
fn valid_limit(key: u32) -> bool {
    OLD_LIMITS.contains(&key) || LIMIT_MB.iter().any(|mb| quota_key(*mb) == key)
}
pub fn quota_bytes(key: u32) -> u64 {
    LIMIT_MB
        .iter()
        .find(|mb| quota_key(**mb) == key)
        .map_or(u64::from(key) * MIB, |mb| u64::from(*mb) * 1_000_000)
}
const MIB: u64 = 1024 * 1024;
impl LyttSyncNode {
    fn plans(&self) -> Result<Db> {
        let db = Db::open(self.inner.data_dir.join("storage.db"))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS plan(single INTEGER PRIMARY KEY, revision INTEGER, automatic INTEGER, mib INTEGER, backup INTEGER, manager TEXT);
        CREATE TABLE IF NOT EXISTS excluded(id TEXT PRIMARY KEY)")?;
        Ok(db)
    }

    // A new pairing to the same identity has to be approved again.
    fn manager(&self) -> Option<String> {
        let peer = self.status().active_peer_id?;
        self.list_paired_peers()
            .into_iter()
            .find(|x| x.endpoint_id == peer)
            .map(|p| format!("{}:{}", peer, p.paired_at_ms))
    }
    pub fn storage_plan(&self, previous_backup: bool) -> Result<StoragePlan> {
        let db = self.plans()?;
        let limit = if self.inner.storage_root.is_some() {
            quota_key(1000)
        } else {
            quota_key(4000)
        };
        db.execute(
            "INSERT OR IGNORE INTO plan VALUES(1,1,0,?1,?2,NULL)",
            params![limit, previous_backup],
        )?;
        self.read_plan(&db, None)
    }
    fn read_plan(&self, db: &Db, remote: Option<&str>) -> Result<StoragePlan> {
        let manager = self.manager();
        if let Some(peer) = remote {
            ensure!(
                self.status().active_peer_id.as_deref() == Some(peer) && self.inner.is_paired(peer)
            );
        }
        let mut plan = db.query_row(
            "SELECT revision,automatic,mib,backup,manager FROM plan WHERE single=1",
            [],
            |r| {
                let allowed: Option<String> = r.get(4)?;
                Ok(StoragePlan {
                    device: self.inner.endpoint_id.clone(),
                    revision: r.get(0)?,
                    automatic: r.get(1)?,
                    limit_mib: r.get(2)?,
                    backup_all: r.get(3)?,
                    manageable: allowed.is_some() && allowed == manager,
                    pairing: if remote.is_none() {
                        manager.clone().unwrap_or_default()
                    } else {
                        String::new()
                    },
                })
            },
        )?;
        if remote.is_none() && manager.is_none() {
            // Offline the local user can still revoke an earlier grant.
            plan.manageable = db.query_row(
                "SELECT manager IS NOT NULL FROM plan WHERE single=1",
                [],
                |r| r.get(0),
            )?;
        }
        Ok(plan)
    }
    pub fn set_storage(&self, p: &StoragePlan) -> Result<StoragePlan> {
        self.write_plan(p, None)
    }
    fn write_plan(&self, p: &StoragePlan, remote: Option<&str>) -> Result<StoragePlan> {
        ensure!(valid_limit(p.limit_mib));
        let mut db = self.plans()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let old = self.read_plan(&tx, remote)?;
        ensure!(
            old.device == p.device && old.revision == p.revision,
            "Storage settings changed"
        );
        ensure!(
            remote.is_none() || (old.manageable && p.manageable),
            "Approval required"
        );
        if p.manageable != old.manageable {
            ensure!(remote.is_none());
            let next = if p.manageable {
                // Consent belongs to the pairing visible before the dialog
                // opened. Never grant it to a replacement connection.
                ensure!(
                    !old.pairing.is_empty() && p.pairing == old.pairing,
                    "Pairing changed"
                );
                Some(old.pairing)
            } else {
                None
            };
            tx.execute("UPDATE plan SET manager=?1 WHERE single=1", [next])?;
        }
        tx.execute(
            "UPDATE plan SET revision=revision+1,automatic=?1,mib=?2,backup=?3 WHERE single=1",
            params![p.automatic, p.limit_mib, p.backup_all],
        )?;
        let result = self.read_plan(&tx, remote)?;
        tx.commit()?;
        Ok(result)
    }
    pub fn exclude_download(&self, id: &str, excluded: bool) -> Result<()> {
        if excluded {
            self.plans()?
                .execute("INSERT OR IGNORE INTO excluded VALUES(?1)", [id])?;
        } else {
            self.plans()?
                .execute("DELETE FROM excluded WHERE id=?1", [id])?;
        }
        Ok(())
    }
    pub fn excluded_downloads(&self) -> Result<HashSet<String>> {
        let db = self.plans()?;
        let mut q = db.prepare("SELECT id FROM excluded")?;
        Ok(q.query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub(super) async fn control(
        &self,
        target: Option<&str>,
        req: WireRequest,
    ) -> Result<WireResponse> {
        let (id, conn) = self.active_connection().await?;
        ensure!(target.is_none_or(|device| device == id), "Player changed");
        ensure!(self.status().active_peer_id.as_ref() == Some(&id) && self.inner.is_paired(&id));
        let res = tokio::time::timeout(Duration::from_secs(10), send_rpc(&conn, &req)).await??;
        ensure!(self.status().active_peer_id.as_ref() == Some(&id) && self.inner.is_paired(&id));
        Ok(res)
    }
    pub async fn peer_storage(&self, update: Option<StoragePlan>) -> Result<StoragePlan> {
        let target = update.as_ref().map(|p| p.device.clone());
        let WireResponse::Storage(p) = self
            .control(target.as_deref(), WireRequest::Storage { update })
            .await?
        else {
            bail!("Storage unavailable")
        };
        ensure!(
            self.status().active_peer_id.as_ref() == Some(&p.device) && valid_limit(p.limit_mib)
        );
        Ok(p)
    }
    pub async fn remove_peer_download(&self, id: &str, p: &StoragePlan) -> Result<()> {
        ensure!(p.manageable && self.status().active_peer_id.as_ref() == Some(&p.device));
        ensure!(matches!(
            self.control(
                Some(&p.device),
                WireRequest::RemoveDownload {
                    id: id.into(),
                    revision: p.revision
                }
            )
            .await?,
            WireResponse::Ok
        ));
        Ok(())
    }
}

pub fn fits(limit_mib: u32, used: u64, size: u64) -> bool {
    size > 0 && size <= quota_bytes(limit_mib).saturating_sub(used)
}

pub(super) fn request(
    inner: &Arc<NodeInner>,
    peer: &str,
    req: WireRequest,
) -> Result<WireResponse> {
    let node = LyttSyncNode {
        inner: inner.clone(),
    };
    match req {
        WireRequest::Storage { update } => Ok(WireResponse::Storage(match update {
            Some(p) => node.write_plan(&p, Some(peer))?,
            None => node.read_plan(&node.plans()?, Some(peer))?,
        })),
        WireRequest::RemoveDownload { id, revision } => {
            let plan = node.read_plan(&node.plans()?, Some(peer))?;
            ensure!(plan.manageable && plan.revision == revision && inner.storage_root.is_some());
            ensure!(!inner.playback.lock().unwrap().using(&id));
            let app = mobile::Library::new(&inner.data_dir);
            let rt = tokio::runtime::Handle::current();
            app.remove_checked(
                &node,
                &id,
                |key| rt.block_on(node.open_audio(key)),
                || {
                    let updated = node.read_plan(&node.plans()?, Some(peer))?;
                    ensure!(
                        updated.manageable
                            && updated.revision == revision
                            && !inner.playback.lock().unwrap().using(&id)
                    );
                    Ok(())
                },
            )?;
            inner.callback.on_files_changed("Shared");
            Ok(WireResponse::Ok)
        }
        _ => bail!("unsupported request"),
    }
}
#[test]
fn decimal_limits_are_exact_and_existing_limits_are_preserved() {
    for mb in LIMIT_MB {
        let bytes = u64::from(mb) * 1_000_000;
        let key = quota_key(mb);
        assert!(!OLD_LIMITS.contains(&key));
        assert!(valid_limit(key));
        assert!(fits(key, bytes - 1, 1));
        assert!(!fits(key, bytes - 1, 2));
    }
    for old in OLD_LIMITS {
        assert_eq!(quota_bytes(old), u64::from(old) * MIB);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn respect_quota_without_overflow() {
        assert!(fits(256, 128 * MIB, 128 * MIB));
        assert!(!fits(256, 128 * MIB, 128 * MIB + 1));
        assert!(!fits(256, u64::MAX, 123));
        assert!(!fits(256, 0, 0));
    }
}
