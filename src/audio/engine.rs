//! Audio playback engine built on `cpal`, with monophonic triggering and **Monitor** selection.
//!
//! # Threading model
//!
//! Decoded audio is normalized to 48 kHz stereo (see [`super::decoder`]). A device does not always
//! accept that layout, so [`EngineShared`] keeps the desired layout and the stream callback
//! adapts to whatever it was actually opened with: [`super::resampler::StereoResampler`] converts
//! between rates/channel counts and [`OutputConverter`] converts `f32` into the host's sample
//! format.
//!
//! The callback must never block, so it uses `try_lock` on the shared playback state. A missed
//! lock renders silence for that buffer instead of stalling the audio thread; the real risk of
//! starvation is removed by keeping every UI-thread critical section short (no decoding happens
//! while the lock is held).

use crate::audio::decoder::{
    AudioDecodeError, CachedClip, ClipCache, PreparedAudio, StreamingHandle, TARGET_CHANNELS,
    TARGET_SAMPLE_RATE, prepare_audio,
};
use crate::audio::resampler::StereoResampler;
use crate::crate_store::SoundId;
use cpal::{
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    SupportedStreamConfig, SupportedStreamConfigRange,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use thiserror::Error;
use tracing::{info, warn};

/// One chunk of interleaved stereo `f32` samples rendered per lock acquisition.
const RENDER_CHUNK_SAMPLES: usize = 1024;

/// Upper bound on the per-thread render buffer (~2 s of 48 kHz stereo audio).
const MAX_SCRATCH_SAMPLES: usize = 48_000 * 2 * 2;

#[derive(Debug, Error)]
pub enum AudioEngineError {
    #[error("failed to initialize audio backend: {0}")]
    BackendInit(String),

    #[error("selected output device '{0}' is unavailable")]
    DeviceNotFound(String),

    #[error("failed to open audio output device: {0}")]
    DeviceOpen(String),

    #[error(transparent)]
    Decode(#[from] AudioDecodeError),
}

/// Playback status of the active **Sound**.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Stopped,
    Playing,
    Paused,
}

/// Information about a system audio output device usable as **Monitor**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

/// Snapshot of current playback state for UI synchronization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackSnapshot {
    pub status: PlaybackStatus,
    pub active_sound_id: Option<SoundId>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub stream_error: Option<String>,
}

enum ActiveSource {
    Cached {
        clip: Arc<CachedClip>,
        cursor_frame: usize,
    },
    Streaming(Arc<StreamingHandle>),
}

struct PlaybackInner {
    status: PlaybackStatus,
    active_sound_id: Option<SoundId>,
    source: Option<ActiveSource>,
    master_volume: f32,
}

impl PlaybackInner {
    fn new(master_volume: f32) -> Self {
        Self {
            status: PlaybackStatus::Stopped,
            active_sound_id: None,
            source: None,
            master_volume: master_volume.clamp(0.0, 1.0),
        }
    }

    fn clear(&mut self) {
        if let Some(ActiveSource::Streaming(stream)) = self.source.take() {
            stream.stop();
        }
        self.status = PlaybackStatus::Stopped;
        self.active_sound_id = None;
    }

    /// Fills `out_samples` with interleaved 48 kHz stereo PCM scaled by the master volume.
    fn render_audio(&mut self, out_samples: &mut [f32]) {
        out_samples.fill(0.0);

        if self.status != PlaybackStatus::Playing {
            return;
        }

        let volume = self.master_volume;
        let Some(source) = &mut self.source else {
            self.status = PlaybackStatus::Stopped;
            self.active_sound_id = None;
            return;
        };

        match source {
            ActiveSource::Cached { clip, cursor_frame } => {
                let start_sample = (*cursor_frame).saturating_mul(TARGET_CHANNELS);
                let remaining = clip.samples.len().saturating_sub(start_sample);
                let to_copy = remaining.min(out_samples.len());
                for (dst, src) in out_samples[..to_copy]
                    .iter_mut()
                    .zip(&clip.samples[start_sample..start_sample + to_copy])
                {
                    *dst = *src * volume;
                }
                *cursor_frame = cursor_frame.saturating_add(to_copy / TARGET_CHANNELS);
                if start_sample + to_copy >= clip.samples.len() {
                    self.clear();
                }
            }
            ActiveSource::Streaming(stream) => {
                let (written, reached_eof) = stream.try_read_interleaved(out_samples);
                for sample in &mut out_samples[..written] {
                    *sample *= volume;
                }
                if reached_eof {
                    self.clear();
                }
            }
        }
    }
}

/// State shared between the engine and the real-time output callback.
struct EngineShared {
    playback: Mutex<PlaybackInner>,
    /// Latest stream error reported by the backend's error callback.
    stream_error: Mutex<Option<String>>,
}

impl EngineShared {
    fn new(master_volume: f32) -> Self {
        Self {
            playback: Mutex::new(PlaybackInner::new(master_volume)),
            stream_error: Mutex::new(None),
        }
    }

    fn set_stream_error(&self, message: String) {
        if let Ok(mut guard) = self.stream_error.try_lock() {
            *guard = Some(message);
        }
    }

    /// Renders 48 kHz stereo PCM into `scratch`, then converts it into `out`.
    ///
    /// `scratch` is the callback's reusable buffer so nothing is allocated per buffer. It is grown
    /// in [`RENDER_CHUNK_SAMPLES`] steps by rendering straight into the tail, which avoids a
    /// temporary per-chunk array on the audio thread's stack.
    fn fill_output<T>(
        &self,
        scratch: &mut Vec<f32>,
        out: &mut [T],
        source_rate: u32,
        channels: usize,
    ) where
        T: Sample + FromSample<f32>,
    {
        let needed = interleaved_len(out.len(), channels);
        scratch.clear();

        // The UI thread may briefly hold this lock (e.g. while seeking). Rendering silence for one
        // buffer is preferable to blocking the audio thread.
        match self.playback.try_lock() {
            Ok(mut guard) => {
                while scratch.len() < needed {
                    let start = scratch.len();
                    let end = (start + RENDER_CHUNK_SAMPLES).min(needed);
                    scratch.resize(end, 0.0);
                    guard.render_audio(&mut scratch[start..end]);
                }
            }
            Err(_) => {
                out.fill(T::from_sample(0.0f32));
                return;
            }
        }

        OutputConverter::convert(scratch, out, source_rate, channels);
    }
}

impl Drop for EngineShared {
    fn drop(&mut self) {
        if let Ok(guard) = self.playback.get_mut() {
            guard.clear();
        }
    }
}

/// Buffer reused by the output callback to avoid allocating in the audio thread.
struct CallbackBuffers {
    converted: Vec<f32>,
}

impl CallbackBuffers {
    fn new() -> Self {
        Self {
            converted: Vec::with_capacity(RENDER_CHUNK_SAMPLES * 4),
        }
    }
}

/// Converts 48 kHz stereo `f32` PCM into the device layout.
///
/// One converter lives in thread-local storage per audio thread, so the resampler's interpolation
/// state survives across callbacks without allocating or sharing between threads.
struct OutputConverter {
    buffers: CallbackBuffers,
    resampler: StereoResampler,
    rate: u32,
    channels: usize,
}

impl OutputConverter {
    fn new(rate: u32, channels: usize) -> Self {
        Self {
            buffers: CallbackBuffers::new(),
            resampler: StereoResampler::new(rate, channels),
            rate,
            channels,
        }
    }

    /// Converts `scratch` (48 kHz stereo) into `out` (device rate/channel layout).
    fn convert<T>(scratch: &[f32], out: &mut [T], rate: u32, channels: usize)
    where
        T: Sample + FromSample<f32>,
    {
        CONVERTER.with(|cell| {
            let mut slot = cell.borrow_mut();
            let converter = slot.get_or_insert_with(|| OutputConverter::new(rate, channels));
            if converter.rate != rate || converter.channels != channels {
                converter.rate = rate;
                converter.channels = channels;
                converter.resampler.reset_runtime(rate, channels);
            }
            converter.run(scratch, out);
        });
    }

    fn run<T>(&mut self, scratch: &[f32], out: &mut [T])
    where
        T: Sample + FromSample<f32>,
    {
        let Self {
            buffers, resampler, ..
        } = self;

        buffers.converted.clear();
        resampler.push(scratch, &mut buffers.converted);

        for (dst, src) in out.iter_mut().zip(buffers.converted.iter()) {
            *dst = T::from_sample(*src);
        }
        // A downsample can be one frame short on the very first buffer; pad rather than repeat
        // stale samples from the previous callback.
        if buffers.converted.len() < out.len() {
            out[buffers.converted.len()..].fill(T::from_sample(0.0f32));
        }
    }
}

thread_local! {
    static CONVERTER: std::cell::RefCell<Option<OutputConverter>> =
        const { std::cell::RefCell::new(None) };
}

#[inline]
fn interleaved_len(frames: usize, channels: usize) -> usize {
    frames * channels.max(1)
}

/// Single-sound playback engine targeting a selectable **Monitor** output device.
pub struct AudioEngine {
    shared: Arc<EngineShared>,
    stream: Option<Stream>,
    selected_device_name: Option<String>,
    device_error: Option<String>,
    cache: ClipCache,
}

impl AudioEngine {
    /// Opens the requested (or default) **Monitor** device.
    ///
    /// If no output device can be opened (e.g. headless environments), returns a degraded engine
    /// with `device_error()` populated rather than failing startup.
    pub fn new(initial_volume: f32, preferred_device: Option<&str>) -> Self {
        let mut engine = Self {
            shared: Arc::new(EngineShared::new(initial_volume)),
            stream: None,
            selected_device_name: None,
            device_error: None,
            cache: ClipCache::default(),
        };

        match engine.set_output_device(preferred_device) {
            Ok(()) => {}
            Err(err) => {
                warn!(error = %err, "failed to open preferred audio device, falling back to default");
                if preferred_device.is_some() {
                    if let Err(fallback_err) = engine.set_output_device(None) {
                        engine.device_error = Some(fallback_err.to_string());
                    }
                } else {
                    engine.device_error = Some(err.to_string());
                }
            }
        }

        engine
    }

    /// Returns any non-fatal backend/device initialization error.
    #[must_use]
    pub fn device_error(&self) -> Option<&str> {
        self.device_error.as_deref()
    }

    /// Returns the currently selected **Monitor** output device name, or `None` for system default.
    #[must_use]
    pub fn selected_device_name(&self) -> Option<&str> {
        self.selected_device_name.as_deref()
    }

    /// Lists available playback devices on the current host.
    #[must_use]
    pub fn list_output_devices(&self) -> Vec<OutputDeviceInfo> {
        let host = cpal::default_host();
        let default_name = host.default_output_device().map(|d| describe_device(&d));

        let Ok(devices) = host.output_devices() else {
            warn!("failed to enumerate output devices");
            return Vec::new();
        };

        devices
            .filter(|device| device.supports_output() || device.default_output_config().is_ok())
            .map(|device| {
                let name = describe_device(&device);
                let is_default = default_name.as_deref() == Some(name.as_str());
                OutputDeviceInfo { name, is_default }
            })
            .collect()
    }

    /// Switches the **Monitor** playback output to `device_name` (or system default when `None`).
    pub fn set_output_device(&mut self, device_name: Option<&str>) -> Result<(), AudioEngineError> {
        let host = cpal::default_host();

        let device = match device_name {
            Some(target) => host
                .output_devices()
                .map_err(|e| AudioEngineError::BackendInit(e.to_string()))?
                .find(|d| describe_device(d) == target)
                .ok_or_else(|| AudioEngineError::DeviceNotFound(target.to_owned()))?,
            None => host
                .default_output_device()
                .ok_or_else(|| AudioEngineError::DeviceNotFound("system default".to_owned()))?,
        };

        // Release the previous stream before opening the next one so exclusive drivers
        // (WASAPI exclusive, ALSA `hw:`) do not report the device as busy.
        if let Some(old_stream) = self.stream.take() {
            let _ = old_stream.pause();
            drop(old_stream);
        }

        let (stream, sample_rate, channels) =
            open_output_stream(&device, Arc::clone(&self.shared))?;
        stream
            .play()
            .map_err(|e| AudioEngineError::DeviceOpen(e.to_string()))?;

        self.stream = Some(stream);
        self.selected_device_name = device_name.map(ToOwned::to_owned);
        self.device_error = None;
        info!(
            device = ?self.selected_device_name,
            sample_rate,
            channels,
            "opened monitor playback stream"
        );
        Ok(())
    }

    /// Triggers playback of `path` from the beginning, immediately stopping any active **Sound**.
    pub fn play(&mut self, sound_id: SoundId, path: &Path) -> Result<(), AudioEngineError> {
        if self.stream.is_none() {
            return Err(AudioEngineError::DeviceOpen(
                self.device_error
                    .clone()
                    .unwrap_or_else(|| "no audio output device open".to_owned()),
            ));
        }

        // Decoding happens before taking the playback lock so the audio callback keeps running.
        let prepared = prepare_audio(path, &mut self.cache)?;
        let source = match prepared {
            PreparedAudio::Cached(clip) => ActiveSource::Cached {
                clip,
                cursor_frame: 0,
            },
            PreparedAudio::Streaming(stream) => ActiveSource::Streaming(stream),
        };

        if let Ok(mut guard) = self.lock_playback() {
            guard.clear();
            guard.active_sound_id = Some(sound_id);
            guard.source = Some(source);
            guard.status = PlaybackStatus::Playing;
        }
        Ok(())
    }

    pub fn pause(&self) {
        if let Ok(mut guard) = self.lock_playback()
            && guard.status == PlaybackStatus::Playing
        {
            guard.status = PlaybackStatus::Paused;
        }
    }

    pub fn resume(&self) {
        if let Ok(mut guard) = self.lock_playback()
            && guard.status == PlaybackStatus::Paused
            && guard.source.is_some()
        {
            guard.status = PlaybackStatus::Playing;
        }
    }

    pub fn toggle_pause(&self) {
        if let Ok(mut guard) = self.lock_playback() {
            match guard.status {
                PlaybackStatus::Playing => guard.status = PlaybackStatus::Paused,
                PlaybackStatus::Paused if guard.source.is_some() => {
                    guard.status = PlaybackStatus::Playing;
                }
                PlaybackStatus::Stopped | PlaybackStatus::Paused => {}
            }
        }
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.lock_playback() {
            guard.clear();
        }
    }

    pub fn seek(&self, position_ms: u64) {
        if let Ok(mut guard) = self.lock_playback() {
            let Some(source) = &mut guard.source else {
                return;
            };
            match source {
                ActiveSource::Cached { clip, cursor_frame } => {
                    let target_frame =
                        (position_ms.saturating_mul(u64::from(TARGET_SAMPLE_RATE)) / 1000) as usize;
                    *cursor_frame = target_frame.min(clip.total_frames());
                }
                ActiveSource::Streaming(stream) => {
                    stream.seek(position_ms);
                }
            }
        }
    }

    pub fn set_master_volume(&self, volume: f32) {
        if let Ok(mut guard) = self.lock_playback() {
            guard.master_volume = volume.clamp(0.0, 1.0);
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> PlaybackSnapshot {
        let Ok(guard) = self.lock_playback() else {
            return PlaybackSnapshot {
                status: PlaybackStatus::Stopped,
                active_sound_id: None,
                position_ms: 0,
                duration_ms: 0,
                stream_error: None,
            };
        };

        let (position_ms, duration_ms) = match &guard.source {
            Some(ActiveSource::Cached { clip, cursor_frame }) => (
                (*cursor_frame as u64).saturating_mul(1000) / u64::from(TARGET_SAMPLE_RATE),
                clip.duration_ms,
            ),
            Some(ActiveSource::Streaming(stream)) => {
                let (pos, dur, _err) = stream.snapshot();
                (pos, dur)
            }
            None => (0, 0),
        };

        let stream_error = self
            .shared
            .stream_error
            .try_lock()
            .ok()
            .and_then(|guard| guard.clone());

        PlaybackSnapshot {
            status: guard.status,
            active_sound_id: guard.active_sound_id.clone(),
            position_ms,
            duration_ms,
            stream_error,
        }
    }

    /// Locks playback state, recovering from a poisoned mutex instead of propagating a panic.
    fn lock_playback(&self) -> Result<MutexGuard<'_, PlaybackInner>, ()> {
        match self.shared.playback.lock() {
            Ok(guard) => Ok(guard),
            Err(poisoned) => Ok(poisoned.into_inner()),
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
        if let Some(stream) = self.stream.take() {
            let _ = stream.pause();
        }
    }
}

/// Best-effort human readable device name, shared by listing and selection so names stay stable.
fn describe_device(device: &Device) -> String {
    device
        .description()
        .map(|description| description.name().to_owned())
        .unwrap_or_else(|_| "Unknown output device".to_owned())
}

fn open_output_stream(
    device: &Device,
    shared: Arc<EngineShared>,
) -> Result<(Stream, u32, usize), AudioEngineError> {
    let supported = choose_output_config(device)?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.config();

    let rate = config.sample_rate;
    let channels = usize::from(config.channels);
    if let Ok(mut err) = shared.stream_error.lock() {
        *err = None;
    }

    let error_shared = Arc::clone(&shared);
    let error_callback = move |err: cpal::Error| {
        warn!(error = %err, "audio output stream error");
        error_shared.set_stream_error(err.to_string());
    };

    let stream = match sample_format {
        SampleFormat::F32 => build_stream::<f32>(device, &config, shared, error_callback),
        SampleFormat::F64 => build_stream::<f64>(device, &config, shared, error_callback),
        SampleFormat::I8 => build_stream::<i8>(device, &config, shared, error_callback),
        SampleFormat::I16 => build_stream::<i16>(device, &config, shared, error_callback),
        SampleFormat::I32 => build_stream::<i32>(device, &config, shared, error_callback),
        SampleFormat::I64 => build_stream::<i64>(device, &config, shared, error_callback),
        SampleFormat::U8 => build_stream::<u8>(device, &config, shared, error_callback),
        SampleFormat::U16 => build_stream::<u16>(device, &config, shared, error_callback),
        SampleFormat::U32 => build_stream::<u32>(device, &config, shared, error_callback),
        SampleFormat::U64 => build_stream::<u64>(device, &config, shared, error_callback),
        other => {
            return Err(AudioEngineError::DeviceOpen(format!(
                "unsupported sample format: {other}"
            )));
        }
    }?;

    Ok((stream, rate, channels))
}

/// Picks the most compatible output configuration for SoundCrate's 48 kHz stereo pipeline.
///
/// Preference order: `f32` (no conversion), then 48 kHz, then the device default rate. Integer
/// formats are accepted as a fallback because some ALSA devices only expose S16/S32.
fn choose_output_config(device: &Device) -> Result<SupportedStreamConfig, AudioEngineError> {
    let default_config = device
        .default_output_config()
        .map_err(|e| AudioEngineError::DeviceOpen(e.to_string()))?;

    let ranges: Vec<SupportedStreamConfigRange> = match device.supported_output_configs() {
        Ok(iter) => iter.collect(),
        Err(err) => {
            warn!(error = %err, "failed to query supported output configs; using device default");
            return Ok(default_config);
        }
    };

    if ranges.is_empty() {
        return Ok(default_config);
    }

    let supports_48k = |range: &SupportedStreamConfigRange| {
        range.min_sample_rate() <= TARGET_SAMPLE_RATE
            && range.max_sample_rate() >= TARGET_SAMPLE_RATE
    };

    // Prefer a format/rate pair that needs neither a rate change nor a sample conversion.
    for prefer_48k in [true, false] {
        for format in [
            SampleFormat::F32,
            SampleFormat::I16,
            SampleFormat::I32,
            SampleFormat::U16,
            SampleFormat::F64,
        ] {
            let candidates: Vec<&SupportedStreamConfigRange> = ranges
                .iter()
                .filter(|r| r.sample_format() == format && (!prefer_48k || supports_48k(r)))
                .collect();
            // Stereo devices first; stereo downmixing is done by the resampler, so mono works but
            // is less faithful.
            let stereo = candidates
                .iter()
                .copied()
                .find(|r| usize::from(r.channels()) >= TARGET_CHANNELS);
            let any = stereo.or_else(|| candidates.first().copied());

            if let Some(range) = any {
                let rate = if prefer_48k {
                    TARGET_SAMPLE_RATE
                } else {
                    default_config.sample_rate()
                };
                return Ok(range.with_sample_rate(rate));
            }
        }
    }

    Ok(default_config)
}

fn build_stream<T>(
    device: &Device,
    config: &StreamConfig,
    shared: Arc<EngineShared>,
    error_callback: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<Stream, AudioEngineError>
where
    T: SizedSample + FromSample<f32>,
{
    let rate = config.sample_rate;
    let channels = usize::from(config.channels);

    device
        .build_output_stream(
            *config,
            move |out: &mut [T], _info: &cpal::OutputCallbackInfo| {
                SCRATCH.with(|cell| {
                    let mut scratch = cell.borrow_mut();
                    shared.fill_output(&mut scratch, out, rate, channels);
                    // A backend reporting an unusually large buffer should not pin that memory
                    // forever after the device is reconfigured.
                    if scratch.capacity() > MAX_SCRATCH_SAMPLES {
                        scratch.shrink_to(MAX_SCRATCH_SAMPLES);
                    }
                });
            },
            error_callback,
            None,
        )
        .map_err(|e| AudioEngineError::DeviceOpen(e.to_string()))
}

thread_local! {
    /// Reusable render buffer for the audio callback on this thread.
    static SCRATCH: std::cell::RefCell<Vec<f32>> =
        std::cell::RefCell::new(Vec::with_capacity(RENDER_CHUNK_SAMPLES * 4));
}
