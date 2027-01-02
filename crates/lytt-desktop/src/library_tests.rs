//! End-to-end fixtures use silence generated in memory and disposable profiles.
use crate::catalog::{backup, from_home};
use anyhow::Result;
use atlify_heim::{
    App, Home, Join,
    files::{PART_BYTES, RangeReader},
};
use lytt_core::store::Store;
use rodio::{Decoder, Source};
use std::{
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    net::UdpSocket,
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

fn silence() -> Vec<u8> {
    let n = 44100 * 2 * 18u32;
    let mut body = b"RIFF".to_vec();
    body.extend((n + 36).to_le_bytes());
    body.extend(b"WAVEfmt ");
    body.extend(16u32.to_le_bytes());
    body.extend([1, 0, 1, 0]);
    body.extend(44100u32.to_le_bytes());
    body.extend(88200u32.to_le_bytes());
    body.extend([2, 0, 16, 0]);
    body.extend(b"data");
    body.extend(n.to_le_bytes());
    body.resize(n as usize + 44, 0);
    body
}

#[test]
fn seek_and_decode_a_range_without_a_sound_card() -> Result<()> {
    let wav = silence();
    let len = wav.len() as u64;
    let reader = RangeReader::new(len, move |i| {
        let start = i * PART_BYTES;
        Ok(wav[start..wav.len().min(start + PART_BYTES)].to_vec())
    })?;
    let mut decoder = Decoder::builder()
        .with_data(BufReader::new(reader))
        .with_byte_len(len)
        .build()?;
    assert_eq!(decoder.sample_rate(), 44100);
    assert_eq!(decoder.channels(), 1);
    assert_eq!(decoder.total_duration().unwrap().as_secs(), 18);
    assert_eq!(decoder.next(), Some(0.0));
    decoder
        .try_seek(Duration::from_secs(15))
        .expect("seek in silent WAV fixture");
    assert_eq!(decoder.next(), Some(0.0));
    decoder
        .try_seek(Duration::from_secs(1))
        .expect("seek in silent WAV fixture");
    assert_eq!(decoder.next(), Some(0.0));
    Ok(())
}

#[test]
fn backup_is_not_visible_while_awaiting_acknowledgement() -> Result<()> {
    use lytt_core::library::{TrackInfo, file_stamp};
    let dir = tempfile::tempdir()?;
    let wav = silence();
    let original = dir.path().join("Test.wav");
    std::fs::write(&original, &wav)?;
    let path = dir.path().join("db");
    let db = Store::open(&path)?;
    let id = db.import_track(&dir.path().join("copy"), &original)?;
    let row = db.episode(id)?.unwrap();
    let stamp = file_stamp(row.local_path.as_deref().unwrap())?;
    let digest = blake3::hash(&wav).to_hex();
    let info = TrackInfo {
        category: 0,
        title: "Test",
        artist: "",
        secs: Some(18),
        size: wav.len() as u64,
        digest: digest.as_str(),
    };
    db.remember_backup(&info, b"pending", Some((&row, &stamp)))?;
    assert!(!db.episode(id)?.unwrap().library.stored);
    assert!(db.manifest(id)?.is_none());
    drop(db);
    let db = Store::open(&path)?;
    assert_eq!(db.pending_audio()?.len(), 1);
    db.confirm_audio(info.digest)?;
    assert_eq!(db.manifest(id)?.unwrap(), b"pending");
    assert!(db.pending_audio()?.is_empty());
    assert!(db.episode(id)?.unwrap().library.stored);
    Ok(())
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn command(path: &Path) -> Command {
    let mut cmd = Command::new(std::env::var_os("HEIM_TEST_BIN").expect("set HEIM_TEST_BIN"));
    cmd.env("HEIM_DATA_DIR", path)
        .env_remove("HEIM_SCOPED")
        .env_remove("HEIM_BIND")
        .env_remove("HEIM_LOCAL_ONLY")
        .env_remove("HEIM_QUOTA_MB");
    cmd
}

#[test]
#[ignore = "requires a scoped HEIM_TEST_BIN with file grants"]
fn import_backup_stream_keep_and_reopen_offline() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let node = root.join("node");
    let addr = UdpSocket::bind("127.0.0.1:0")?.local_addr()?;
    let mut server = Daemon(
        command(&node)
            .args([
                "start",
                "--local-only",
                "--bind",
                &addr.to_string(),
                "--scoped",
            ])
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut line = String::new();
    BufReader::new(server.0.stdout.as_mut().unwrap()).read_line(&mut line)?;
    assert!(line.contains("online"));
    let result = command(&node)
        .args(["setup", "--address", &addr.to_string()])
        .output()?;
    assert!(result.status.success());
    let setup = String::from_utf8(result.stdout)?;
    let id = setup.split('/').nth(1).unwrap().parse()?;
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );
    let owner = Home::new(&root.join("owner"), App::Heim);
    let source = Home::new(&root.join("a/audio"), App::LyttMedia);
    let dest = Home::new(&root.join("b/audio"), App::LyttMedia);
    rt.block_on(owner.manager_action("approve", setup.trim().into()))?;
    for client in [&source, &dest] {
        let mut request = Join::new(id, addr)?;
        request.add(client.clone(), false)?;
        rt.block_on(owner.approve_install(&request.qr()?, None))?;
        assert!(rt.block_on(request.poll())?);
        assert!(!client.enabled());
        client.set_enabled(true)?;
    }
    let a = Store::open_in_memory()?;
    let wav = silence();
    let original = root.join("Quiet.wav");
    std::fs::write(&original, &wav)?;
    let track = a.import_track(&root.join("music"), &original)?;
    assert_eq!(a.import_track(&root.join("music"), &original)?, track);
    assert!(!a.episode(track)?.unwrap().library.stored);
    assert_eq!(a.backup_counts()?, (0, 1, 0));
    a.set_category(track, false, Some(2))?;
    assert_eq!(a.episode(track)?.unwrap().audio_category(), 2);
    assert_eq!(rt.block_on(backup(&source, &a, || {}))?.sent, 1);
    assert!(a.episode(track)?.unwrap().library.stored);
    assert_eq!(rt.block_on(backup(&source, &a, || {}))?.sent, 0);
    assert_eq!(a.backup_counts()?, (1, 1, 1));
    a.set_category(track, false, None)?;
    assert_eq!(a.episode(track)?.unwrap().audio_category(), 0);
    drop(a);
    let mobile_dir = root.join("mobile");
    let media_dir = root.join("storage");
    let phone = lytt_sync::LyttSyncNode::open(
        &mobile_dir,
        Some(media_dir.clone()),
        "Phone",
        Arc::new(lytt_sync::NoopStorageCallback),
    )?;
    let app = lytt_sync::mobile::Library::new(&mobile_dir);
    let req: serde_json::Value =
        serde_json::from_str(&app.home.prepare_client(&owner.phone_locator()?)?)?;
    let receipt =
        rt.block_on(owner.manager_action("approve-lytt", req["request"].as_str().unwrap().into()))?;
    rt.block_on(app.home.finish_client(&receipt))?;
    app.home.set_enabled(true)?;
    let tracks: serde_json::Value =
        serde_json::from_str(&app.update(&phone, &rt, vec![], true)?)?;
    let entry = &tracks["tracks"][0];
    assert_eq!(entry["home"], true);
    let key = entry["track"]["id"].as_str().unwrap();
    let saved = Path::new(entry["path"].as_str().unwrap());
    let mut audio = app.open(&phone, rt.clone(), key)?;
    assert_eq!(audio.read_at(0, 4)?, b"RIFF");
    assert_eq!(audio.read_at(1_350_000, 20)?, [0; 20]);
    assert!(!saved.exists());
    let mut updates = Vec::new();
    app.save_with_progress(&phone, rt.clone(), key, |done, total| {
        assert_eq!(total, wav.len() as u64);
        updates.push(done);
    })?;
    assert!(updates.len() > 1 && updates.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(updates.last().copied(), Some(wav.len() as u64));
    assert_eq!(std::fs::read(saved)?, wav);
    let db = root.join("second.db");
    let b = Store::open(&db)?;
    assert_eq!(rt.block_on(backup(&dest, &b, || {}))?.received, 1);
    let e = b.library()?.pop().unwrap();
    assert!(e.local_path.is_none() && e.library.stored);
    assert_eq!(
        e.audio_category(),
        0,
        "An override must not change the backup"
    );
    let raw = b.manifest(e.id)?.unwrap();
    let mut record = lytt_sync::library::Backup::parse(&raw)?;
    let legacy = postcard::to_stdvec(&(
        1_u8,
        &record.title,
        &record.artist,
        &record.ext,
        record.secs,
        &record.file,
    ))?;
    assert_eq!(
        lytt_sync::library::Backup::parse(&legacy)?.listing(),
        record.listing()
    );
    record.category = 2;
    assert_eq!(
        lytt_sync::library::Backup::parse(&record.encode()?)?
            .listing()
            .category,
        2
    );
    assert!(lytt_sync::library::Backup::parse(&[3]).is_err());
    let mut remote = from_home(&dest, rt.clone(), &raw)?;
    assert_eq!(remote.input.seek(SeekFrom::End(-8))?, wav.len() as u64 - 8);
    let mut end = [1; 8];
    remote.input.read_exact(&mut end)?;
    assert_eq!(end, [0; 8]);
    // The byte-range probe left the cursor at EOF. The decoder opens at byte zero.
    remote.input.rewind()?;
    assert!(b.episode(e.id)?.unwrap().local_path.is_none());
    let mut decoder = Decoder::builder()
        .with_data(BufReader::new(remote.input))
        .with_byte_len(remote.size)
        .build()?;
    decoder
        .try_seek(Duration::from_secs(14))
        .expect("seek in silent WAV fixture");
    assert_eq!(decoder.next(), Some(0.0));
    drop(decoder);
    let mut percent = 0;
    from_home(&dest, rt.clone(), &raw)?.keep(&root.join("offline"), &b, &e, |value| {
        assert!(value >= percent);
        percent = value;
    })?;
    assert_eq!(percent, 100);
    b.set_liked(e.id, true)?;
    b.save_position(e.id, 3500, 7000)?;
    b.save_position(e.id, 0, 6999)?;
    // A phone recording also appears on a second computer without an
    // intervening desktop download, even with direct pairing turned off.
    let path = media_dir.join("Music/Recording.wav");
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut copy = wav.clone();
    *copy.last_mut().unwrap() = 1;
    std::fs::write(&path, &copy)?;
    let upload = lytt_sync::library::Local {
        path,
        title: "Recording".into(),
        artist: "Phone".into(),
        secs: Some(18),
        category: 0,
        relative: None,
    };
    let unselected = media_dir.join("Music/Other.wav");
    std::fs::write(&unselected, [8; 16])?;
    let other = lytt_sync::library::Local {
        title: "Unselected".into(),
        path: unselected,
        ..upload.clone()
    };
    let refresh = || -> Result<serde_json::Value> {
        Ok(serde_json::from_str(&app.update(
            &phone,
            &rt,
            vec![upload.clone(), other.clone()],
            true,
        )?)?)
    };
    let catalog = refresh()?;
    assert_eq!(catalog["sources"].as_array().unwrap().len(), 2);
    rt.block_on(backup(&dest, &b, || {}))?;
    assert!(
        b.library()?
            .iter()
            .all(|e| e.title != "Recording" && e.title != "Unselected")
    );
    let id = blake3::hash(&copy).to_hex().to_string();
    assert!(app.backup_track(&phone, &rt, "missing").is_err());
    assert_eq!(catalog["home"], true);
    app.backup_track(&phone, &rt, &id)?;
    app.backup_track(&phone, &rt, &id)?;
    let catalog = refresh()?;
    assert!(
        catalog["sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["backed_up"] == (t["id"] == id))
    );
    rt.block_on(backup(&dest, &b, || {}))?;
    assert!(b.library()?.iter().all(|e| e.title != "Unselected"));
    rt.block_on(backup(&dest, &b, || {}))?;
    let row = b
        .library()?
        .into_iter()
        .find(|e| e.title == "Recording")
        .unwrap();
    assert!(row.local_path.is_none() && row.library.stored);
    let bookmark = format!("audio/{id}");
    assert!(b.playback_paths()?.contains(&bookmark));
    assert!(b.apply_checkpoints(&std::collections::HashMap::from([(
        bookmark,
        lytt_core::PlaybackCheckpoint {
            position_ms: 5067,
            modified_at: 5001,
            last_played_at: 5001,
            listened: false,
        }
    )]))?);
    let music = b.episode(row.id)?.unwrap();
    assert_eq!(music.library.phone_position_ms, 5067);
    assert_eq!(
        music.resume_ms(),
        0,
        "a music checkpoint must not resume a fresh play"
    );
    let mut recording = from_home(&dest, rt.clone(), &b.manifest(row.id)?.unwrap())?;
    recording.input.seek(SeekFrom::End(-1))?;
    let mut value = [0];
    recording.input.read_exact(&mut value)?;
    assert_eq!(value, [1]);
    drop(b);
    drop(server);
    assert_eq!(app.open(&phone, rt.clone(), key)?.read_at(0, 4)?, b"RIFF");
    let b = Store::open(&db)?;
    let e = b
        .library()?
        .into_iter()
        .find(|t| t.title == "Quiet")
        .unwrap();
    assert!(e.library.pinned && e.library.liked);
    assert_eq!(e.library.position_ms, 3500);
    assert_eq!(e.resume_ms(), 0);
    let local = e.local_path.as_ref().unwrap();
    assert_eq!(std::fs::read(local)?, wav);
    let mut offline = Decoder::try_from(std::fs::File::open(local)?)?;
    offline
        .try_seek(Duration::from_millis(e.library.position_ms))
        .expect("seek in silent WAV fixture");
    assert_eq!(offline.next(), Some(0.0));
    assert_eq!(std::fs::read(original)?, wav);
    Ok(())
}

#[test]
fn deletion_only_removes_the_confirmed_library_copy() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("original.wav");
    let library = tmp.path().join("library");
    std::fs::write(&source, silence())?;
    let store = Store::open(&tmp.path().join("lytt.db"))?;
    let id = store.import_track(&library, &source)?;
    let shown = store.episode(id)?.unwrap();
    let copy = shown.local_path.as_ref().unwrap();
    let stamp = lytt_core::library::file_stamp(copy)?;
    assert!(store.delete_single_download(&shown, &stamp, &[]).is_err());
    let roots = &[library];
    assert!(
        store
            .delete_single_download(&shown, "stale", roots)
            .is_err()
    );
    assert!(copy.exists());
    store.delete_single_download(&shown, &stamp, roots)?;
    assert!(!copy.exists());
    assert_eq!(std::fs::read(source)?, silence());
    assert!(store.episode(id)?.is_none());
    Ok(())
}
