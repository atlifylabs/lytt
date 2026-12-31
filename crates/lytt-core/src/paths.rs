//! Where Lytt keeps its files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

#[derive(Debug, Clone)]
pub struct Paths {
    /// Database, tools and artwork cache live under here.
    pub data_dir: PathBuf,
    pub db: PathBuf,
    pub tools_dir: PathBuf,
    pub art_dir: PathBuf,
    /// Library location used until the user picks another one.
    pub default_library: PathBuf,
}

impl Paths {
    /// Standard per-user locations. Setting `LYTT_DATA_DIR` (or legacy `FERRY_DATA_DIR`)
    /// moves everything (including the default library) under that folder, which keeps tests
    /// and experiments away from the real profile.
    pub fn discover() -> Result<Self> {
        if let Some(dir) =
            std::env::var_os("LYTT_DATA_DIR").or_else(|| std::env::var_os("FERRY_DATA_DIR"))
        {
            let dir = PathBuf::from(dir);
            let library = dir.join("library");
            let mut paths = Self::at(dir, library)?;
            if let Some(tools) =
                std::env::var_os("LYTT_TOOLS_DIR").or_else(|| std::env::var_os("FERRY_TOOLS_DIR"))
            {
                paths.tools_dir = PathBuf::from(tools);
            }
            return Ok(paths);
        }
        let base = dirs::data_local_dir().context("could not find the local app-data folder")?;
        let library = dirs::audio_dir()
            .or_else(|| dirs::home_dir().map(|home| home.join("Music")))
            .context("could not find the Music folder")?
            .join("Lytt");
        let data_dir = base.join("Lytt");
        let legacy_dir = base.join("Ferry");
        let paths = Self::at(data_dir, library)?;
        migrate_from_ferry(&legacy_dir, &paths);
        Ok(paths)
    }

    pub fn at(data_dir: PathBuf, default_library: PathBuf) -> Result<Self> {
        let paths = Paths {
            db: data_dir.join("lytt.db"),
            tools_dir: data_dir.join("tools"),
            art_dir: data_dir.join("art"),
            data_dir,
            default_library,
        };
        for dir in [&paths.data_dir, &paths.tools_dir, &paths.art_dir] {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("could not create {}", dir.display()))?;
        }
        Ok(paths)
    }
}

/// Non-destructively copy an existing Ferry profile (`ferry.db`, `art/`, `tools/`, `outbox/`)
/// into Lytt's data folder on first launch so subscriptions, playlists, artwork, and helper
/// binaries carry over seamlessly while leaving the legacy Ferry directory intact.
fn migrate_from_ferry(legacy_dir: &Path, dst: &Paths) {
    if dst.db.exists() {
        return;
    }
    let legacy_db = legacy_dir.join("ferry.db");
    if !legacy_db.is_file() {
        return;
    }
    if std::fs::copy(&legacy_db, &dst.db).is_ok() {
        for suffix in ["-wal", "-shm"] {
            let src_sidecar = legacy_dir.join(format!("ferry.db{suffix}"));
            if src_sidecar.is_file() {
                let dst_sidecar = dst.data_dir.join(format!("lytt.db{suffix}"));
                let _ = std::fs::copy(&src_sidecar, &dst_sidecar);
            }
        }
        for folder in ["art", "tools", "outbox"] {
            let src_dir = legacy_dir.join(folder);
            if src_dir.is_dir() {
                let _ = copy_dir_missing(&src_dir, &dst.data_dir.join(folder));
            }
        }
    }
}

fn copy_dir_missing(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_missing(&entry.path(), &to)?;
        } else if ty.is_file() && !to.exists() {
            let _ = std::fs::copy(entry.path(), &to);
        }
    }
    Ok(())
}
