//! Pure-Rust audio probing, decoding, resampling, and hybrid cache/streaming.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;
use thiserror::Error;

pub const TARGET_SAMPLE_RATE: u32 = 48_000;
pub const TARGET_CHANNELS: usize = 2;

const CACHE_MAX_DURATION_MS: u64 = 15_000;
const CACHE_MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
const CACHE_MAX_DECODED_FRAMES: usize = (TARGET_SAMPLE_RATE as usize) * 20;
const CACHE_MEMORY_BUDGET_BYTES: usize = 64 * 1024 * 1024;

const STREAM_HIGH_WATER_FRAMES: usize = (TARGET_SAMPLE_RATE as usize) * 2;
const STREAM_LOW_WATER_FRAMES: usize = TARGET_SAMPLE_RATE as usize;

/// Supported audio extensions for file pickers and drag-and-drop filtering.
pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "ogg", "oga", "flac", "aac", "m4a", "mp4", "aiff", "aif", "caf", "mka", "webm",
];

#[derive(Debug, Error)]
pub enum AudioDecodeError {
    #[error("failed to open audio file '{path}': {source}")]
    OpenFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("unsupported or unreadable audio container: {0}")]
    Probe(String),

    #[error("no playable audio track found in file")]
    NoAudioTrack,

    #[error("unsupported audio codec: {0}")]
    UnsupportedCodec(String),

    #[error("audio stream ended unexpectedly or failed to decode: {0}")]
    Decode(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioMetadata {
    pub duration_ms: Option<u64>,
    pub sample_rate: u32,
    pub channels: usize,
}

/// Returns true if `path` has a recognized audio file extension.
#[must_use]
pub fn is_supported_audio_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SUPPORTED_EXTENSIONS.contains(&lower.as_str())
}

/// Inspects container/track headers to extract duration, sample rate, and channel count.
pub fn probe_audio_metadata(path: &Path) -> Result<AudioMetadata, AudioDecodeError> {
    let opened = open_format_and_track(path)?;
    Ok(opened.metadata)
}

#[derive(Debug, Clone)]
pub struct CachedClip {
    /// Interleaved 48kHz stereo `f32` PCM samples.
    pub samples: Arc<[f32]>,
    pub duration_ms: u64,
}

impl CachedClip {
    #[must_use]
    pub fn total_frames(&self) -> usize {
        self.samples.len() / TARGET_CHANNELS
    }
}

/// LRU cache of short decoded clips kept in memory for zero-latency playback.
pub struct ClipCache {
    max_bytes: usize,
    current_bytes: usize,
    order: VecDeque<PathBuf>,
    entries: HashMap<PathBuf, Arc<CachedClip>>,
}

impl ClipCache {
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            current_bytes: 0,
            order: VecDeque::new(),
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, path: &Path) -> Option<Arc<CachedClip>> {
        let clip = self.entries.get(path)?.clone();
        self.touch(path);
        Some(clip)
    }

    pub fn insert(&mut self, path: PathBuf, clip: Arc<CachedClip>) {
        let clip_bytes = clip.samples.len() * std::mem::size_of::<f32>();
        if clip_bytes > self.max_bytes {
            return;
        }
        if let Some(old) = self.entries.remove(&path) {
            self.current_bytes = self
                .current_bytes
                .saturating_sub(old.samples.len() * std::mem::size_of::<f32>());
            self.order.retain(|p| p != &path);
        }
        while self.current_bytes + clip_bytes > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest) {
                self.current_bytes = self
                    .current_bytes
                    .saturating_sub(evicted.samples.len() * std::mem::size_of::<f32>());
            }
        }
        self.current_bytes += clip_bytes;
        self.order.push_back(path.clone());
        self.entries.insert(path, clip);
    }

    fn touch(&mut self, path: &Path) {
        self.order.retain(|p| p != path);
        self.order.push_back(path.to_path_buf());
    }
}

impl Default for ClipCache {
    fn default() -> Self {
        Self::new(CACHE_MEMORY_BUDGET_BYTES)
    }
}

/// Either an in-memory decoded clip or an active streaming decoder.
pub enum PreparedAudio {
    Cached(Arc<CachedClip>),
    Streaming(Arc<StreamingHandle>),
}

/// Loads `path` into the clip cache if short, or starts a streaming decoder for longer files.
pub fn prepare_audio(
    path: &Path,
    cache: &mut ClipCache,
) -> Result<PreparedAudio, AudioDecodeError> {
    if let Some(cached) = cache.get(path) {
        return Ok(PreparedAudio::Cached(cached));
    }

    let file_len = fs::metadata(path)
        .map_err(|source| AudioDecodeError::OpenFile {
            path: path.to_path_buf(),
            source,
        })?
        .len();

    let opened = open_format_and_track(path)?;
    let should_cache = file_len <= CACHE_MAX_FILE_BYTES
        && opened
            .metadata
            .duration_ms
            .is_some_and(|ms| ms <= CACHE_MAX_DURATION_MS);

    if should_cache {
        match decode_entire_track(opened, CACHE_MAX_DECODED_FRAMES)? {
            DecodeAllResult::Complete(clip) => {
                let arc_clip = Arc::new(clip);
                cache.insert(path.to_path_buf(), arc_clip.clone());
                return Ok(PreparedAudio::Cached(arc_clip));
            }
            DecodeAllResult::ExceededFrameLimit => {
                let reopened = open_format_and_track(path)?;
                let stream = StreamingHandle::spawn(reopened);
                return Ok(PreparedAudio::Streaming(stream));
            }
        }
    }

    let stream = StreamingHandle::spawn(opened);
    Ok(PreparedAudio::Streaming(stream))
}

struct OpenedTrack {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    metadata: AudioMetadata,
}

fn open_format_and_track(path: &Path) -> Result<OpenedTrack, AudioDecodeError> {
    let file = File::open(path).map_err(|source| AudioDecodeError::OpenFile {
        path: path.to_path_buf(),
        source,
    })?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| AudioDecodeError::Probe(e.to_string()))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or(AudioDecodeError::NoAudioTrack)?;

    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or(AudioDecodeError::NoAudioTrack)?;

    let sample_rate = codec_params.sample_rate.unwrap_or(TARGET_SAMPLE_RATE);
    let channels = codec_params
        .channels
        .as_ref()
        .map(|c| c.count())
        .unwrap_or(TARGET_CHANNELS);

    let duration_ms = track
        .duration
        .zip(track.time_base)
        .and_then(|(dur, tb)| tb.calc_duration(dur))
        .and_then(|t| u64::try_from(t.as_millis()).ok())
        .or_else(|| {
            track
                .num_frames
                .filter(|_| sample_rate > 0)
                .map(|frames| frames.saturating_mul(1000) / u64::from(sample_rate))
        });

    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|e| AudioDecodeError::UnsupportedCodec(e.to_string()))?;

    let track_id = track.id;
    Ok(OpenedTrack {
        format,
        decoder,
        track_id,
        metadata: AudioMetadata {
            duration_ms,
            sample_rate,
            channels,
        },
    })
}

enum DecodeAllResult {
    Complete(CachedClip),
    ExceededFrameLimit,
}

fn decode_entire_track(
    mut opened: OpenedTrack,
    max_frames: usize,
) -> Result<DecodeAllResult, AudioDecodeError> {
    let mut scratch: Vec<f32> = Vec::new();
    let mut output: Vec<f32> = Vec::new();
    let mut resampler = StereoResampler::new();

    loop {
        let packet = match opened.format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => break,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => return Err(AudioDecodeError::Decode(err.to_string())),
        };

        if packet.track_id != opened.track_id {
            continue;
        }

        match opened.decoder.decode(&packet) {
            Ok(audio_buf) => {
                let spec = audio_buf.spec();
                let src_rate = spec.rate();
                let src_channels = spec.channels().count().max(1);
                audio_buf.copy_to_vec_interleaved(&mut scratch);
                resampler.push_interleaved(&scratch, src_channels, src_rate, &mut output);

                if output.len() / TARGET_CHANNELS > max_frames {
                    return Ok(DecodeAllResult::ExceededFrameLimit);
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(_)) => break,
            Err(SymphoniaError::ResetRequired) => break,
            Err(err) => return Err(AudioDecodeError::Decode(err.to_string())),
        }
    }

    let total_frames = output.len() / TARGET_CHANNELS;
    let duration_ms = opened.metadata.duration_ms.unwrap_or_else(|| {
        (total_frames as u64).saturating_mul(1000) / u64::from(TARGET_SAMPLE_RATE)
    });

    Ok(DecodeAllResult::Complete(CachedClip {
        samples: Arc::from(output),
        duration_ms,
    }))
}

/// Shared state between a background streaming decode thread and the real-time audio callback.
pub struct StreamSharedState {
    pub pcm: VecDeque<f32>,
    pub eof: bool,
    pub played_frames: u64,
    pub duration_ms: u64,
    pub pending_seek_ms: Option<u64>,
    pub error: Option<String>,
}

pub struct StreamingHandle {
    state: Mutex<StreamSharedState>,
    wake_feeder: Condvar,
    stop_flag: AtomicBool,
}

impl StreamingHandle {
    fn spawn(opened: OpenedTrack) -> Arc<Self> {
        let duration_ms = opened.metadata.duration_ms.unwrap_or(0);
        let handle = Arc::new(Self {
            state: Mutex::new(StreamSharedState {
                pcm: VecDeque::with_capacity(STREAM_HIGH_WATER_FRAMES * TARGET_CHANNELS),
                eof: false,
                played_frames: 0,
                duration_ms,
                pending_seek_ms: None,
                error: None,
            }),
            wake_feeder: Condvar::new(),
            stop_flag: AtomicBool::new(false),
        });

        let worker = Arc::clone(&handle);
        thread::Builder::new()
            .name("soundcrate-stream-decoder".to_owned())
            .spawn(move || worker.run_feeder(opened))
            .ok();

        handle
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        self.wake_feeder.notify_all();
    }

    pub fn seek(&self, position_ms: u64) {
        if let Ok(mut guard) = self.state.lock() {
            guard.pending_seek_ms = Some(position_ms);
            guard.pcm.clear();
            guard.eof = false;
            guard.played_frames = position_ms.saturating_mul(u64::from(TARGET_SAMPLE_RATE)) / 1000;
        }
        self.wake_feeder.notify_all();
    }

    /// Reads up to `out.len()` interleaved stereo samples without blocking.
    /// Returns `(samples_written, reached_eof)`.
    pub fn try_read_interleaved(&self, out: &mut [f32]) -> (usize, bool) {
        let Ok(mut guard) = self.state.try_lock() else {
            return (0, false);
        };

        let available = guard.pcm.len().min(out.len());
        for dst in out.iter_mut().take(available) {
            *dst = guard.pcm.pop_front().unwrap_or(0.0);
        }
        let frames_read = available / TARGET_CHANNELS;
        guard.played_frames = guard.played_frames.saturating_add(frames_read as u64);

        let eof = guard.eof && guard.pcm.is_empty();
        if guard.pcm.len() < STREAM_LOW_WATER_FRAMES * TARGET_CHANNELS && !guard.eof {
            self.wake_feeder.notify_one();
        }
        (available, eof)
    }

    #[must_use]
    pub fn snapshot(&self) -> (u64, u64, Option<String>) {
        let Ok(guard) = self.state.lock() else {
            return (0, 0, None);
        };
        let pos_ms = guard.played_frames.saturating_mul(1000) / u64::from(TARGET_SAMPLE_RATE);
        (pos_ms, guard.duration_ms, guard.error.clone())
    }

    fn run_feeder(self: Arc<Self>, mut opened: OpenedTrack) {
        let mut scratch: Vec<f32> = Vec::new();
        let mut resampled: Vec<f32> = Vec::new();
        let mut resampler = StereoResampler::new();

        while !self.stop_flag.load(Ordering::Acquire) {
            let pending_seek = {
                let mut guard = match self.state.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };

                while !self.stop_flag.load(Ordering::Acquire)
                    && guard.pending_seek_ms.is_none()
                    && (guard.eof || guard.pcm.len() >= STREAM_HIGH_WATER_FRAMES * TARGET_CHANNELS)
                {
                    guard = match self.wake_feeder.wait(guard) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }

                if self.stop_flag.load(Ordering::Acquire) {
                    break;
                }

                guard.pending_seek_ms.take()
            };

            if let Some(seek_ms) = pending_seek {
                let target_time = Time::from_millis_u64(seek_ms);
                match opened.format.seek(
                    SeekMode::Accurate,
                    SeekTo::Time {
                        time: target_time,
                        track_id: Some(opened.track_id),
                    },
                ) {
                    Ok(_) => {
                        opened.decoder.reset();
                        resampler.reset();
                    }
                    Err(err) => {
                        if let Ok(mut guard) = self.state.lock() {
                            guard.error = Some(format!("seek failed: {err}"));
                            guard.eof = true;
                        }
                        continue;
                    }
                }
            }

            let packet = match opened.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    if let Ok(mut guard) = self.state.lock() {
                        guard.eof = true;
                    }
                    continue;
                }
                Err(SymphoniaError::ResetRequired) => {
                    if let Ok(mut guard) = self.state.lock() {
                        guard.eof = true;
                    }
                    continue;
                }
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    if let Ok(mut guard) = self.state.lock() {
                        guard.eof = true;
                    }
                    continue;
                }
                Err(err) => {
                    if let Ok(mut guard) = self.state.lock() {
                        guard.error = Some(err.to_string());
                        guard.eof = true;
                    }
                    continue;
                }
            };

            if packet.track_id != opened.track_id {
                continue;
            }

            match opened.decoder.decode(&packet) {
                Ok(audio_buf) => {
                    let spec = audio_buf.spec();
                    let src_rate = spec.rate();
                    let src_channels = spec.channels().count().max(1);
                    audio_buf.copy_to_vec_interleaved(&mut scratch);
                    resampled.clear();
                    resampler.push_interleaved(&scratch, src_channels, src_rate, &mut resampled);

                    if !resampled.is_empty()
                        && let Ok(mut guard) = self.state.lock()
                        && guard.pending_seek_ms.is_none()
                    {
                        guard.pcm.extend(resampled.iter().copied());
                    }
                }
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(SymphoniaError::IoError(_)) | Err(SymphoniaError::ResetRequired) => {
                    if let Ok(mut guard) = self.state.lock() {
                        guard.eof = true;
                    }
                }
                Err(err) => {
                    if let Ok(mut guard) = self.state.lock() {
                        guard.error = Some(err.to_string());
                        guard.eof = true;
                    }
                }
            }
        }
    }
}

/// Stateful linear resampler converting arbitrary channel count & sample rate into 48kHz stereo.
struct StereoResampler {
    last_frame: Option<[f32; 2]>,
    phase: f64,
}

impl StereoResampler {
    fn new() -> Self {
        Self {
            last_frame: None,
            phase: 0.0,
        }
    }

    fn reset(&mut self) {
        self.last_frame = None;
        self.phase = 0.0;
    }

    fn push_interleaved(
        &mut self,
        input: &[f32],
        src_channels: usize,
        src_rate: u32,
        out: &mut Vec<f32>,
    ) {
        if input.is_empty() || src_channels == 0 || src_rate == 0 {
            return;
        }
        let in_frames = input.len() / src_channels;
        if in_frames == 0 {
            return;
        }

        if src_rate == TARGET_SAMPLE_RATE {
            out.reserve(in_frames * TARGET_CHANNELS);
            for frame_idx in 0..in_frames {
                let [l, r] = read_stereo_frame(input, src_channels, frame_idx);
                out.push(l);
                out.push(r);
            }
            self.last_frame = Some(read_stereo_frame(input, src_channels, in_frames - 1));
            self.phase = 0.0;
            return;
        }

        let step = f64::from(src_rate) / f64::from(TARGET_SAMPLE_RATE);
        let prev = self
            .last_frame
            .unwrap_or_else(|| read_stereo_frame(input, src_channels, 0));

        // Phase is indexed over virtual sequence: [-1] = prev, [0..in_frames] = input
        // We keep phase in [0.0, in_frames as f64) relative to current input start,
        // where negative values interpolate between prev and frame 0.
        let mut pos = self.phase - 1.0;
        if self.last_frame.is_none() {
            pos = 0.0;
        }

        let max_pos = (in_frames - 1) as f64;
        while pos <= max_pos {
            let (f0, f1, frac) = if pos < 0.0 {
                let frac = (pos + 1.0) as f32;
                (prev, read_stereo_frame(input, src_channels, 0), frac)
            } else {
                let idx = pos.floor() as usize;
                let frac = (pos - idx as f64) as f32;
                let a = read_stereo_frame(input, src_channels, idx);
                let b = if idx + 1 < in_frames {
                    read_stereo_frame(input, src_channels, idx + 1)
                } else {
                    a
                };
                (a, b, frac)
            };

            out.push(f0[0] + (f1[0] - f0[0]) * frac);
            out.push(f0[1] + (f1[1] - f0[1]) * frac);
            pos += step;
        }

        self.last_frame = Some(read_stereo_frame(input, src_channels, in_frames - 1));
        self.phase = pos - max_pos;
    }
}

#[inline]
fn read_stereo_frame(input: &[f32], channels: usize, frame_idx: usize) -> [f32; 2] {
    let base = frame_idx * channels;
    if channels == 1 {
        let s = input[base];
        [s, s]
    } else {
        [input[base], input[base + 1]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_test_wav(path: &Path, sample_rate: u32, channels: u16, frames: usize) {
        let mut data = Vec::new();
        let data_bytes = (frames * usize::from(channels) * 2) as u32;
        let riff_size = 36 + data_bytes;
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&riff_size.to_le_bytes());
        data.extend_from_slice(b"WAVE");
        data.extend_from_slice(b"fmt ");
        data.extend_from_slice(&16u32.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes()); // PCM
        data.extend_from_slice(&channels.to_le_bytes());
        data.extend_from_slice(&sample_rate.to_le_bytes());
        let byte_rate = sample_rate * u32::from(channels) * 2;
        data.extend_from_slice(&byte_rate.to_le_bytes());
        let block_align = channels * 2;
        data.extend_from_slice(&block_align.to_le_bytes());
        data.extend_from_slice(&16u16.to_le_bytes());
        data.extend_from_slice(b"data");
        data.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..(frames * usize::from(channels)) {
            let sample = ((i % 100) as i16) * 200;
            data.extend_from_slice(&sample.to_le_bytes());
        }
        fs::write(path, data).unwrap();
    }

    #[test]
    fn probes_and_caches_short_mono_wav_resampled_to_48k_stereo() {
        let mut path = std::env::temp_dir();
        path.push(format!("soundcrate_test_{}.wav", std::process::id()));
        write_test_wav(&path, 24_000, 1, 12_000); // 500ms mono @ 24kHz

        let meta = probe_audio_metadata(&path).unwrap();
        assert_eq!(meta.sample_rate, 24_000);
        assert_eq!(meta.channels, 1);
        assert_eq!(meta.duration_ms, Some(500));

        let mut cache = ClipCache::default();
        let prepared = prepare_audio(&path, &mut cache).unwrap();
        match prepared {
            PreparedAudio::Cached(clip) => {
                assert_eq!(clip.duration_ms, 500);
                // ~24,000 stereo frames at 48kHz = ~48,000 samples
                assert!(clip.total_frames() >= 23_990 && clip.total_frames() <= 24_010);
            }
            PreparedAudio::Streaming(_) => panic!("expected short clip to be cached"),
        }

        // Second call hits cache
        assert!(cache.get(&path).is_some());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn clip_cache_evicts_oldest_when_over_budget() {
        let mut cache = ClipCache::new(400); // 100 f32 samples max
        let c1 = Arc::new(CachedClip {
            samples: Arc::from(vec![0.0; 60]),
            duration_ms: 100,
        });
        let c2 = Arc::new(CachedClip {
            samples: Arc::from(vec![0.0; 60]),
            duration_ms: 100,
        });
        cache.insert(PathBuf::from("/a.wav"), c1);
        cache.insert(PathBuf::from("/b.wav"), c2);

        assert!(cache.get(Path::new("/a.wav")).is_none());
        assert!(cache.get(Path::new("/b.wav")).is_some());
    }

    #[test]
    fn streams_and_seeks_longer_wav_file() {
        let mut path = std::env::temp_dir();
        path.push(format!("soundcrate_stream_test_{}.wav", std::process::id()));
        // 16 seconds at 8kHz mono => > 15s threshold so prepare_audio uses StreamingHandle
        write_test_wav(&path, 8_000, 1, 128_000);

        let mut cache = ClipCache::default();
        let stream = match prepare_audio(&path, &mut cache).unwrap() {
            PreparedAudio::Streaming(s) => s,
            PreparedAudio::Cached(_) => panic!("expected >15s clip to stream"),
        };

        // Wait briefly for feeder thread to fill initial buffer
        let mut buf = vec![0.0f32; 2048];
        let mut read_total = 0usize;
        for _ in 0..50 {
            let (n, _eof) = stream.try_read_interleaved(&mut buf);
            if n > 0 {
                read_total += n;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(read_total > 0, "expected streamed PCM samples");

        stream.seek(8_000);
        let mut post_seek_samples = 0usize;
        for _ in 0..50 {
            let (n, _eof) = stream.try_read_interleaved(&mut buf);
            if n > 0 {
                post_seek_samples += n;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(post_seek_samples > 0, "expected samples after seek");

        let (pos_ms, duration_ms, err) = stream.snapshot();
        assert!(err.is_none(), "unexpected stream error: {err:?}");
        assert_eq!(duration_ms, 16_000);
        assert!(pos_ms >= 8_000);

        stream.stop();
        let _ = fs::remove_file(&path);
    }
}
