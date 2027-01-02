//! All seeking, decoding and remote reads happen on a worker. The audio
//! callback only drains short, decoded buffers. The queue never owns a file.
use crate::catalog::{Catalog, Track};
use anyhow::{Result, ensure};
use atlify_heim::files::Source as Location;
use lytt_core::{Episode, EpisodeId};
use rodio::{Decoder, OutputStreamBuilder, Sink, Source, buffer::SamplesBuffer};
use std::{
    io::{self, BufReader, Read, Seek, SeekFrom},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Playback {
    sink: Option<Arc<Sink>>,
    cancel: bool,
    paused: bool,
    seek: Option<u64>,
    volume: f32,
    pos: u64,
    total: u64,
    promote: Option<std::path::PathBuf>,
    ready: bool,
    complete: bool,
    failed: bool,
    source: Option<Location>,
}
type Shared = Arc<Mutex<Playback>>;

// Some decoders flatten an I/O error into the end of an iterator. Preserve
// the distinction even for an untagged file with no known duration.
struct PlaybackInput {
    bytes: Box<dyn crate::catalog::Input>,
    state: Shared,
}
impl Read for PlaybackInput {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let promote = {
            let mut state = self.state.lock().unwrap();
            if state.cancel {
                return Ok(0);
            }
            state.promote.take()
        };
        // The decoder keeps its own lookahead. Switch at the underlying
        // byte cursor so neither buffered samples nor the sink restart.
        if let Some(path) = promote
            && let Ok(mut local) = std::fs::File::open(path)
            && let Ok(cursor) = self.bytes.stream_position()
            && local.seek(SeekFrom::Start(cursor)).is_ok()
        {
            self.bytes = Box::new(local);
            self.state.lock().unwrap().source = Some(Location::Local);
        }
        let result = self.bytes.read(buf);
        if result
            .as_ref()
            .is_err_and(|e| e.kind() != io::ErrorKind::Interrupted)
        {
            self.state.lock().unwrap().failed = true;
        }
        result
    }
}
impl Seek for PlaybackInput {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.bytes.seek(from)
    }
}

fn play(track: Track, state: &Shared) -> Result<()> {
    if state.lock().unwrap().cancel {
        return Ok(());
    }
    let mut decoder = Decoder::builder()
        .with_data(BufReader::new(PlaybackInput {
            bytes: track.input,
            state: state.clone(),
        }))
        .with_byte_len(track.size)
        .build()?;
    let channels = decoder.channels();
    let rate = decoder.sample_rate();
    ensure!(
        channels > 0 && channels <= 32 && (1000..=768000).contains(&rate),
        "unsupported audio"
    );
    let frames = ((rate / 10) as usize) * channels as usize;
    let mut stream = OutputStreamBuilder::open_default_stream()?;
    stream.log_on_drop(false);
    let mut sink = Arc::new(Sink::connect_new(stream.mixer()));
    let mut decoded = 0u64;
    let mut base = 0;
    let mut eof = false;
    let mut first = true;
    {
        let mut s = state.lock().unwrap();
        s.source = Some(track.source);
        if let Some(d) = decoder.total_duration() {
            s.total = d.as_millis() as u64;
        }
    }
    loop {
        let seek = {
            let mut s = state.lock().unwrap();
            if s.cancel || s.failed {
                return Ok(());
            }
            if first && s.total > 0 && s.pos >= s.total.saturating_sub(500) {
                s.seek = None;
                s.pos = 0;
            }
            if s.seek.is_none() {
                s.sink = Some(sink.clone());
                sink.set_volume(s.volume);
                if s.paused {
                    sink.pause()
                } else {
                    sink.play()
                }
                // Sink position resets at the start of each short buffer.
                let submitted = decoded * 1000 / (rate as u64 * channels as u64);
                let ahead = (sink.len() as u64) * 100;
                let elapsed = sink.get_pos().as_millis() as u64;
                s.pos = base + submitted.saturating_sub(ahead) + elapsed.min(100);
                s.ready = !sink.empty();
                if eof && sink.empty() {
                    ensure!(
                        decoded > 0 && (s.total == 0 || s.pos + 2000 >= s.total),
                        "audio stopped before the end"
                    );
                    s.complete = true;
                    return Ok(());
                }
            }
            s.seek.take()
        };
        if let Some(to) = seek {
            sink.stop();
            sink = Arc::new(Sink::connect_new(stream.mixer()));
            match decoder.try_seek(Duration::from_millis(to)) {
                Ok(()) => base = to,
                Err(_) if first => base = 0,
                Err(_) => anyhow::bail!("seek failed"),
            }
            first = false;
            decoded = 0;
            eof = false;
            continue;
        }
        first = false;
        if eof || sink.len() >= 12 {
            thread::sleep(Duration::from_millis(18));
            continue;
        }
        let samples: Vec<f32> = decoder.by_ref().take(frames).collect();
        if samples.is_empty() {
            eof = true;
            continue;
        }
        let s = state.lock().unwrap();
        if s.cancel {
            return Ok(());
        }
        if s.seek.is_some() {
            continue;
        }
        if s.paused {
            sink.pause()
        }
        decoded += samples.len() as u64;
        sink.append(SamplesBuffer::new(channels, rate, samples));
    }
}
#[derive(Clone, Default)]
pub struct View {
    pub paused: bool,
    pub buffering: bool,
    pub error: bool,
    pub pos: u64,
    pub total: u64,
    pub source: Option<Location>,
}

pub struct Player {
    pub catalog: Catalog,
    pub queue: Vec<EpisodeId>,
    pub current: Option<Episode>,
    pub repeat: bool,
    pub volume: f32,
    pub view: View,
    active: Option<Shared>,
    saved: Instant,
}
impl Player {
    pub fn new(catalog: Catalog) -> Self {
        let db = catalog.engine.library_store();
        let volume = db
            .note("volume")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(75)
            .min(100) as f32
            / 100.;
        let mut queue: Vec<EpisodeId> = db
            .note("queue")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if !queue.is_empty()
            && let Ok(library) = db.library()
        {
            let live: std::collections::HashSet<_> = library.into_iter().map(|e| e.id).collect();
            queue.retain(|id| live.contains(id));
        }
        Self {
            catalog,
            current: None,
            queue,
            volume,
            repeat: false,
            view: Default::default(),
            active: None,
            saved: Instant::now(),
        }
    }
    pub fn id(&self) -> Option<EpisodeId> {
        self.current.as_ref().map(|e| e.id)
    }
    fn persist(&self) {
        if let Ok(q) = serde_json::to_string(&self.queue) {
            let _ = self.catalog.engine.library_store().set_note("queue", &q);
        }
    }
    fn save(&mut self, pos: u64) {
        if let Some(id) = self.id() {
            let _ = self.catalog.engine.library_store().save_position(
                id,
                pos,
                atlify_identity::now_epoch_ms(),
            );
        }
        self.saved = Instant::now();
    }
    fn stop(&mut self, finished: bool) {
        if let Some(state) = self.active.take() {
            let mut s = state.lock().unwrap();
            s.cancel = true;
            if let Some(sink) = s.sink.take() {
                sink.stop()
            }
            if finished || s.ready || s.pos > 0 {
                self.save(if finished { 0 } else { s.pos });
            }
        }
        self.current = None;
        self.view = View::default();
    }
    /// Release the old sink and its stale position after the phone takes over.
    /// Keep the queue so the desktop can resume from the phone's next update.
    pub fn yield_to_phone(&mut self) {
        self.stop(false);
    }
    pub fn start(&mut self, id: EpisodeId) {
        self.start_at(id, None)
    }
    pub fn continue_at(&mut self, id: EpisodeId, position: u64) {
        if !self.queue.contains(&id) {
            self.queue.push(id);
            self.persist();
        }
        self.start_at(id, Some(position))
    }
    fn start_at(&mut self, id: EpisodeId, position: Option<u64>) {
        self.stop(false);
        let Some(e) = self
            .catalog
            .engine
            .library_store()
            .episode(id)
            .ok()
            .flatten()
        else {
            return;
        };
        let pos = position.unwrap_or_else(|| e.resume_ms());
        let total = e.duration_secs.unwrap_or_default() as u64 * 1000;
        let state = Arc::new(Mutex::new(Playback {
            pos,
            total,
            volume: self.volume,
            seek: (pos != 0).then_some(pos),
            ..Default::default()
        }));
        self.active = Some(state.clone());
        self.view = View {
            pos,
            total,
            buffering: true,
            ..Default::default()
        };
        self.current = Some(e.clone());
        self.saved = Instant::now();
        let catalog = self.catalog.clone();
        thread::spawn(move || {
            if state.lock().unwrap().cancel {
                return;
            }
            if catalog.open(&e).and_then(|t| play(t, &state)).is_err() {
                state.lock().unwrap().failed = true;
            }
        });
    }
    pub fn replace(&mut self, ids: Vec<EpisodeId>, first: EpisodeId) {
        self.queue = ids;
        self.persist();
        self.start(first)
    }
    pub fn refresh_active(&mut self) {
        let (Some(state), Some(current)) = (&self.active, &self.current) else {
            return;
        };
        if current
            .local_path
            .as_ref()
            .is_some_and(|path| path.is_file())
        {
            return;
        }
        if let Some(e) = self.catalog.engine.episode(current.id)
            && e.library.audio_id.is_some()
            && e.library.audio_id == current.library.audio_id
            && let Some(path) = &e.local_path
            && path.is_file()
        {
            state.lock().unwrap().promote = Some(path.clone());
            self.current = Some(e);
        }
    }

    pub fn play_next(&mut self, id: EpisodeId) {
        if self.id() == Some(id) {
            return;
        }
        self.queue.retain(|v| *v != id);
        let index = self
            .id()
            .and_then(|v| self.queue.iter().position(|k| *k == v))
            .map_or(0, |i| i + 1);
        self.queue.insert(index, id);
        self.persist();
    }
    pub fn reorder(&mut self, id: EpisodeId, target: EpisodeId) {
        if reorder(&mut self.queue, id, target) {
            self.persist();
        }
    }
    pub fn move_in_queue(&mut self, id: EpisodeId, dir: isize) {
        if let Some(i) = self.queue.iter().position(|k| *k == id)
            && let Some(j) = i.checked_add_signed(dir)
            && j < self.queue.len()
        {
            self.queue.swap(i, j);
            self.persist();
        }
    }
    pub fn clear_queue(&mut self) {
        let active = self.id();
        self.queue.retain(|id| Some(*id) == active);
        self.persist();
    }
    pub fn enqueue(&mut self, id: EpisodeId) {
        if self.id() != Some(id) {
            self.queue.retain(|track| *track != id);
            self.queue.push(id);
            self.persist();
        }
    }
    pub fn remove(&mut self, id: EpisodeId) {
        if self.id() == Some(id) {
            self.step(1, false);
        }
        self.queue.retain(|k| *k != id);
        self.persist();
    }
    pub fn step(&mut self, dir: isize, ended: bool) {
        let index = self
            .id()
            .and_then(|id| self.queue.iter().position(|k| *k == id));
        let mut next = index.map_or(0, |v| v as isize + dir);
        self.stop(ended);
        for _ in 0..self.queue.len() {
            if self.repeat && ended {
                next = next.rem_euclid(self.queue.len() as isize);
            }
            let Some(&id) = self.queue.get(next as usize) else {
                return;
            };
            if let Ok(Some(e)) = self.catalog.engine.library_store().episode(id)
                && self.catalog.availability(&e).preferred().is_some()
            {
                self.start(id);
                return;
            }
            next += dir;
        }
    }
    pub fn toggle(&mut self) {
        if self.view.error
            && let Some(id) = self.id()
        {
            self.start(id);
            return;
        }
        if let Some(state) = &self.active {
            let mut s = state.lock().unwrap();
            s.paused = !s.paused;
            self.view.paused = s.paused;
            if let Some(sink) = &s.sink {
                if s.paused { sink.pause() } else { sink.play() }
            }
            let pos = s.pos;
            drop(s);
            if self.view.paused {
                self.save(pos)
            }
        } else {
            self.step(1, false)
        }
    }
    pub fn skip_ten(&mut self, forward: bool) {
        let v = &self.view;
        if v.total == 0 || v.error {
            return;
        }
        let pos = if forward {
            v.pos.saturating_add(10_000).min(v.total.saturating_sub(1))
        } else {
            v.pos.saturating_sub(10_000)
        };
        self.seek(pos);
    }

    pub fn seek(&mut self, pos: u64) {
        if let Some(state) = &self.active {
            let mut s = state.lock().unwrap();
            s.seek = Some(pos);
            s.pos = pos;
            self.view.pos = pos;
            s.ready = false;
            if let Some(sink) = &s.sink {
                sink.pause()
            }
        }
    }
    pub fn set_volume(&mut self, value: f32) {
        self.volume = value.clamp(0., 1.);
        if let Some(state) = &self.active {
            let mut s = state.lock().unwrap();
            s.volume = self.volume;
            if let Some(sink) = &s.sink {
                sink.set_volume(self.volume)
            }
        }
    }
    pub fn save_volume(&self) {
        let _ = self
            .catalog
            .engine
            .library_store()
            .set_note("volume", &((self.volume * 100.).round() as u8).to_string());
    }
    pub fn tick(&mut self) -> bool {
        let Some(state) = &self.active else {
            return false;
        };
        let s = state.lock().unwrap();
        if s.complete {
            drop(s);
            self.step(1, true);
            return true;
        }
        if self.view.error
            || (s.paused
                && self.view.paused
                && !s.failed
                && self.view.pos == s.pos
                && self.view.total == s.total)
        {
            return false;
        }
        self.view = View {
            paused: s.paused,
            buffering: !s.ready,
            error: s.failed,
            pos: s.pos,
            total: s.total,
            source: s.source,
        };
        let save = s.failed || (s.ready && self.saved.elapsed() > Duration::from_secs(5));
        drop(s);
        if save {
            self.save(self.view.pos)
        }
        true
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.save_volume();
        self.stop(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlify_heim::files::RangeReader;

    #[test]
    fn a_disconnected_source_never_reports_completion() {
        let state = Shared::default();
        let bytes = RangeReader::new(700_000, |_| {
            Err(io::Error::from(io::ErrorKind::ConnectionAborted))
        })
        .unwrap();
        let mut reader = PlaybackInput {
            bytes: Box::new(bytes),
            state: state.clone(),
        };
        assert!(reader.read_exact(&mut [0u8; 8]).is_err());
        let s = state.lock().unwrap();
        assert!(s.failed && !s.complete);
    }

    #[test]
    fn saved_copy_takes_over_at_the_byte_cursor() {
        let state = Shared::default();
        let mut reader = PlaybackInput {
            bytes: Box::new(io::Cursor::new(b"abcXXX")),
            state: state.clone(),
        };
        let mut buf = [0; 3];
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"abc");
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"abcdef").unwrap();
        state.lock().unwrap().promote = Some(file.path().to_owned());
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"def");
        assert!(state.lock().unwrap().source == Some(Location::Local));
    }

    #[test]
    fn cancel_stops_range_requests() {
        let state = Shared::default();
        state.lock().unwrap().cancel = true;
        let bytes = RangeReader::new(99, |_| panic!("unexpected read")).unwrap();
        let mut reader = PlaybackInput {
            bytes: Box::new(bytes),
            state,
        };
        assert_eq!(reader.read(&mut [0; 8]).unwrap(), 0);
    }
}

// Resolve both IDs on drop. The queue may change while a row is in flight.
fn reorder(queue: &mut Vec<EpisodeId>, id: EpisodeId, target: EpisodeId) -> bool {
    let index = |id| queue.iter().position(|q| *q == id);
    let (Some(from), Some(to)) = (index(id), index(target)) else {
        return false;
    };
    if from == to {
        return false;
    }
    let track = queue.remove(from);
    queue.insert(to, track);
    true
}

#[cfg(test)]
mod queue_tests {
    use super::reorder;
    #[test]
    fn drag_in_both_directions_and_ignore_stale_rows() {
        let mut q = vec![1, 2, 3, 4];
        assert!(reorder(&mut q, 1, 4));
        assert_eq!(q, [2, 3, 4, 1]);
        assert!(reorder(&mut q, 4, 2));
        assert!(!reorder(&mut q, 2, 2));
        assert!(!reorder(&mut q, 5, 1));
        assert!(!reorder(&mut q, 1, 5));
        assert_eq!(q, [4, 2, 3, 1]);
    }
}
