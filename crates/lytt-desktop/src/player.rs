//! Native desktop audio playback powered by `rodio` + `symphonia`.
//! Runs audio decoding and output on a dedicated background thread so the GPUI
//! interface stays responsive on Windows, macOS, and Linux.

use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lytt_core::{Episode, EpisodeId};
use rodio::{Decoder, OutputStream, Sink};

const SPEEDS: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

#[derive(Debug, Clone)]
pub struct NowPlaying {
    pub episode_id: EpisodeId,
    pub title: String,
    pub subtitle: String,
    pub image_path: Option<PathBuf>,
    pub local_path: PathBuf,
    pub duration_secs: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct PlaybackSnapshot {
    pub is_playing: bool,
    pub is_paused: bool,
    pub position_secs: f64,
    pub finished: bool,
    pub error: Option<String>,
}

enum PlayerCmd {
    Play {
        path: PathBuf,
        start_secs: u64,
        speed: f32,
    },
    SetPaused(bool),
    SeekTo(Duration),
    SetSpeed(f32),
    Stop,
}

pub struct DesktopPlayer {
    tx: std::sync::mpsc::Sender<PlayerCmd>,
    shared: Arc<Mutex<PlaybackSnapshot>>,
    pub current: Option<NowPlaying>,
    pub speed: f32,
}

impl DesktopPlayer {
    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<PlayerCmd>();
        let shared = Arc::new(Mutex::new(PlaybackSnapshot::default()));
        let shared_bg = Arc::clone(&shared);

        std::thread::Builder::new()
            .name("lytt-audio".into())
            .spawn(move || audio_loop(rx, shared_bg))
            .expect("spawn audio thread");

        DesktopPlayer {
            tx,
            shared,
            current: None,
            speed: 1.0,
        }
    }

    pub fn play(&mut self, episode: &Episode, path: PathBuf) {
        let start_secs = if episode.listened {
            0
        } else {
            episode.playback_pos_secs as u64
        };
        self.current = Some(NowPlaying {
            episode_id: episode.id,
            title: episode.title.clone(),
            subtitle: episode.by().to_string(),
            image_path: episode.image_path.clone(),
            local_path: path.clone(),
            duration_secs: episode.duration_secs,
        });
        if let Ok(mut s) = self.shared.lock() {
            s.is_playing = true;
            s.is_paused = false;
            s.position_secs = start_secs as f64;
            s.finished = false;
            s.error = None;
        }
        let _ = self.tx.send(PlayerCmd::Play {
            path,
            start_secs,
            speed: self.speed,
        });
    }

    pub fn toggle_pause(&mut self) {
        let snap = self.snapshot();
        if self.current.is_none() {
            return;
        }
        if snap.finished {
            if let Some(cur) = self.current.clone() {
                if let Ok(mut s) = self.shared.lock() {
                    s.is_playing = true;
                    s.is_paused = false;
                    s.position_secs = 0.0;
                    s.finished = false;
                    s.error = None;
                }
                let _ = self.tx.send(PlayerCmd::Play {
                    path: cur.local_path,
                    start_secs: 0,
                    speed: self.speed,
                });
            }
            return;
        }
        let next_paused = !snap.is_paused;
        if let Ok(mut s) = self.shared.lock() {
            s.is_paused = next_paused;
            s.is_playing = !next_paused;
        }
        let _ = self.tx.send(PlayerCmd::SetPaused(next_paused));
    }

    pub fn seek_by(&mut self, delta_secs: i64) {
        let snap = self.snapshot();
        let max_secs = self
            .current
            .as_ref()
            .and_then(|c| c.duration_secs)
            .map(|d| d as f64)
            .unwrap_or(f64::MAX);
        let target = (snap.position_secs + delta_secs as f64).clamp(0.0, max_secs);
        self.seek_to(Duration::from_secs_f64(target));
    }

    pub fn seek_to(&mut self, pos: Duration) {
        if let Ok(mut s) = self.shared.lock() {
            s.position_secs = pos.as_secs_f64();
            s.finished = false;
        }
        let _ = self.tx.send(PlayerCmd::SeekTo(pos));
    }

    pub fn cycle_speed(&mut self) {
        let idx = SPEEDS
            .iter()
            .position(|&s| (s - self.speed).abs() < 0.01)
            .unwrap_or(0);
        self.speed = SPEEDS[(idx + 1) % SPEEDS.len()];
        let _ = self.tx.send(PlayerCmd::SetSpeed(self.speed));
    }

    pub fn stop(&mut self) {
        self.current = None;
        if let Ok(mut s) = self.shared.lock() {
            *s = PlaybackSnapshot::default();
        }
        let _ = self.tx.send(PlayerCmd::Stop);
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.shared.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn is_current(&self, id: EpisodeId) -> bool {
        self.current.as_ref().is_some_and(|c| c.episode_id == id)
    }

    pub fn is_playing_episode(&self, id: EpisodeId) -> bool {
        self.is_current(id) && self.snapshot().is_playing
    }
}

fn audio_loop(rx: std::sync::mpsc::Receiver<PlayerCmd>, shared: Arc<Mutex<PlaybackSnapshot>>) {
    let mut stream_holder: Option<(OutputStream, rodio::OutputStreamHandle)> = None;
    let mut sink: Option<Sink> = None;
    let mut speed: f32 = 1.0;
    let mut base_pos_secs: f64 = 0.0;
    let mut play_started: Option<Instant> = None;

    loop {
        let cmd = rx.recv_timeout(Duration::from_millis(120));
        match cmd {
            Ok(PlayerCmd::Play {
                path,
                start_secs,
                speed: req_speed,
            }) => {
                speed = req_speed;
                if let Some(old) = sink.take() {
                    old.stop();
                }
                if stream_holder.is_none() {
                    match OutputStream::try_default() {
                        Ok(pair) => stream_holder = Some(pair),
                        Err(err) => {
                            if let Ok(mut s) = shared.lock() {
                                s.is_playing = false;
                                s.error = Some(format!("Audio output unavailable: {err}"));
                            }
                            continue;
                        }
                    }
                }
                let Some((_, ref handle)) = stream_holder else {
                    continue;
                };
                match File::open(&path)
                    .map_err(|e| format!("Could not open file: {e}"))
                    .and_then(|file| {
                        Decoder::new(BufReader::new(file))
                            .map_err(|e| format!("Unsupported audio format: {e}"))
                    })
                    .and_then(|source| {
                        Sink::try_new(handle)
                            .map(|sk| (sk, source))
                            .map_err(|e| format!("Audio sink failed: {e}"))
                    }) {
                    Ok((new_sink, source)) => {
                        new_sink.set_speed(speed);
                        new_sink.append(source);
                        if start_secs > 0 {
                            let _ = new_sink.try_seek(Duration::from_secs(start_secs));
                        }
                        new_sink.play();
                        sink = Some(new_sink);
                        base_pos_secs = start_secs as f64;
                        play_started = Some(Instant::now());
                        if let Ok(mut s) = shared.lock() {
                            s.is_playing = true;
                            s.is_paused = false;
                            s.position_secs = base_pos_secs;
                            s.finished = false;
                            s.error = None;
                        }
                    }
                    Err(msg) => {
                        if let Ok(mut s) = shared.lock() {
                            s.is_playing = false;
                            s.is_paused = false;
                            s.error = Some(msg);
                        }
                    }
                }
            }
            Ok(PlayerCmd::SetPaused(paused)) => {
                if let Some(ref sk) = sink {
                    if paused {
                        if let Some(started) = play_started.take() {
                            base_pos_secs += started.elapsed().as_secs_f64() * speed as f64;
                        }
                        sk.pause();
                    } else {
                        sk.play();
                        play_started = Some(Instant::now());
                    }
                }
                if let Ok(mut s) = shared.lock() {
                    s.is_paused = paused;
                    s.is_playing = !paused && sink.is_some();
                    s.position_secs = base_pos_secs;
                }
            }
            Ok(PlayerCmd::SeekTo(pos)) => {
                if let Some(ref sk) = sink {
                    let _ = sk.try_seek(pos);
                    base_pos_secs = pos.as_secs_f64();
                    if !sk.is_paused() {
                        play_started = Some(Instant::now());
                    }
                }
                if let Ok(mut s) = shared.lock() {
                    s.position_secs = pos.as_secs_f64();
                    s.finished = false;
                }
            }
            Ok(PlayerCmd::SetSpeed(next_speed)) => {
                if let Some(started) = play_started {
                    base_pos_secs += started.elapsed().as_secs_f64() * speed as f64;
                    play_started = Some(Instant::now());
                }
                speed = next_speed;
                if let Some(ref sk) = sink {
                    sk.set_speed(speed);
                }
            }
            Ok(PlayerCmd::Stop) => {
                if let Some(old) = sink.take() {
                    old.stop();
                }
                base_pos_secs = 0.0;
                play_started = None;
                if let Ok(mut s) = shared.lock() {
                    *s = PlaybackSnapshot::default();
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }

        // Update elapsed playback position and detect natural track end.
        if let Some(ref sk) = sink {
            if sk.empty() {
                play_started = None;
                sink = None;
                if let Ok(mut s) = shared.lock() {
                    s.is_playing = false;
                    s.is_paused = false;
                    s.finished = true;
                }
            } else if let Some(started) = play_started {
                let current_pos = base_pos_secs + started.elapsed().as_secs_f64() * speed as f64;
                if let Ok(mut s) = shared.lock() {
                    s.position_secs = current_pos;
                }
            }
        }
    }
}
