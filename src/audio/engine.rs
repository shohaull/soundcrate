//! Audio playback engine with monophonic triggering and Monitor device selection.

use crate::audio::decoder::{
    AudioDecodeError, CachedClip, ClipCache, PreparedAudio, StreamingHandle, TARGET_CHANNELS,
    TARGET_SAMPLE_RATE, prepare_audio,
};
use crate::crate_store::SoundId;
use miniaudio::{
    Context, ContextConfig, Device, DeviceConfig, DeviceId, DeviceType, Format, FramesMut,
};
use std::path::Path;
use std::sync::{Arc, Mutex};
use thiserror::Error;
use tracing::{info, warn};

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

/// Single-sound playback engine targeting a selectable **Monitor** output device.
pub struct AudioEngine {
    context: Option<Context>,
    device: Option<Device>,
    selected_device_name: Option<String>,
    device_error: Option<String>,
    inner: Arc<Mutex<PlaybackInner>>,
    cache: ClipCache,
}

impl AudioEngine {
    /// Initializes the audio context and opens the requested (or default) **Monitor** device.
    ///
    /// If no audio output backend is available (e.g. headless environments), returns a degraded
    /// engine with `device_error()` populated rather than failing startup.
    pub fn new(initial_volume: f32, preferred_device: Option<&str>) -> Self {
        let inner = Arc::new(Mutex::new(PlaybackInner::new(initial_volume)));
        let mut ctx_cfg = ContextConfig::new();
        let _ = ctx_cfg.pulse_mut().set_application_name("SoundCrate");

        let context = match Context::new(&[], Some(&ctx_cfg)) {
            Ok(ctx) => Some(ctx),
            Err(err) => {
                warn!(error = %err, "failed to initialize miniaudio context");
                return Self {
                    context: None,
                    device: None,
                    selected_device_name: preferred_device.map(ToOwned::to_owned),
                    device_error: Some(format!("audio backend unavailable: {err}")),
                    inner,
                    cache: ClipCache::default(),
                };
            }
        };

        let mut engine = Self {
            context,
            device: None,
            selected_device_name: None,
            device_error: None,
            inner,
            cache: ClipCache::default(),
        };

        if let Err(err) = engine.set_output_device(preferred_device) {
            warn!(error = %err, "failed to open preferred audio device, falling back to default");
            if preferred_device.is_some()
                && let Err(fallback_err) = engine.set_output_device(None)
            {
                engine.device_error = Some(fallback_err.to_string());
            } else {
                engine.device_error = Some(err.to_string());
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
        let Some(context) = &self.context else {
            return Vec::new();
        };

        let mut devices = Vec::new();
        if let Err(err) = context.with_playback_devices(|playback_devs| {
            for (idx, dev) in playback_devs.iter().enumerate() {
                devices.push(OutputDeviceInfo {
                    name: dev.name().to_owned(),
                    is_default: idx == 0,
                });
            }
        }) {
            warn!(error = %err, "failed to enumerate playback devices");
        }
        devices
    }

    /// Switches the **Monitor** playback output to `device_name` (or system default when `None`).
    pub fn set_output_device(&mut self, device_name: Option<&str>) -> Result<(), AudioEngineError> {
        let Some(context) = self.context.clone() else {
            return Err(AudioEngineError::BackendInit(
                "audio context not initialized".to_owned(),
            ));
        };

        let device_id = match device_name {
            Some(target_name) => {
                let mut found: Option<DeviceId> = None;
                context
                    .with_playback_devices(|playback_devs| {
                        for dev in playback_devs {
                            if dev.name() == target_name {
                                found = Some(dev.id().clone());
                                break;
                            }
                        }
                    })
                    .map_err(|e| AudioEngineError::DeviceOpen(e.to_string()))?;

                Some(
                    found
                        .ok_or_else(|| AudioEngineError::DeviceNotFound(target_name.to_owned()))?,
                )
            }
            None => None,
        };

        // Drop the previous device before opening the replacement so exclusive/shared handles release cleanly.
        if let Some(old_dev) = self.device.take() {
            let _ = old_dev.stop();
        }

        let device = open_playback_device(context, device_id, Arc::clone(&self.inner))?;
        self.device = Some(device);
        self.selected_device_name = device_name.map(ToOwned::to_owned);
        self.device_error = None;
        info!(device = ?self.selected_device_name, "opened monitor playback device");
        Ok(())
    }

    /// Triggers playback of `path` from the beginning, immediately stopping any active **Sound**.
    pub fn play(&mut self, sound_id: SoundId, path: &Path) -> Result<(), AudioEngineError> {
        if self.device.is_none() {
            return Err(AudioEngineError::DeviceOpen(
                self.device_error
                    .clone()
                    .unwrap_or_else(|| "no audio output device open".to_owned()),
            ));
        }

        let prepared = prepare_audio(path, &mut self.cache)?;
        let source = match prepared {
            PreparedAudio::Cached(clip) => ActiveSource::Cached {
                clip,
                cursor_frame: 0,
            },
            PreparedAudio::Streaming(stream) => ActiveSource::Streaming(stream),
        };

        if let Ok(mut guard) = self.inner.lock() {
            guard.clear();
            guard.active_sound_id = Some(sound_id);
            guard.source = Some(source);
            guard.status = PlaybackStatus::Playing;
        }
        Ok(())
    }

    pub fn pause(&self) {
        if let Ok(mut guard) = self.inner.lock()
            && guard.status == PlaybackStatus::Playing
        {
            guard.status = PlaybackStatus::Paused;
        }
    }

    pub fn resume(&self) {
        if let Ok(mut guard) = self.inner.lock()
            && guard.status == PlaybackStatus::Paused
            && guard.source.is_some()
        {
            guard.status = PlaybackStatus::Playing;
        }
    }

    pub fn toggle_pause(&self) {
        if let Ok(mut guard) = self.inner.lock() {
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
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear();
        }
    }

    pub fn seek(&self, position_ms: u64) {
        if let Ok(mut guard) = self.inner.lock() {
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
        if let Ok(mut guard) = self.inner.lock() {
            guard.master_volume = volume.clamp(0.0, 1.0);
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> PlaybackSnapshot {
        let Ok(guard) = self.inner.lock() else {
            return PlaybackSnapshot {
                status: PlaybackStatus::Stopped,
                active_sound_id: None,
                position_ms: 0,
                duration_ms: 0,
                stream_error: None,
            };
        };

        let (position_ms, duration_ms, stream_error) = match &guard.source {
            Some(ActiveSource::Cached { clip, cursor_frame }) => {
                let pos =
                    (*cursor_frame as u64).saturating_mul(1000) / u64::from(TARGET_SAMPLE_RATE);
                (pos, clip.duration_ms, None)
            }
            Some(ActiveSource::Streaming(stream)) => stream.snapshot(),
            None => (0, 0, None),
        };

        PlaybackSnapshot {
            status: guard.status,
            active_sound_id: guard.active_sound_id.clone(),
            position_ms,
            duration_ms,
            stream_error,
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
        if let Some(dev) = self.device.take() {
            let _ = dev.stop();
        }
    }
}

fn open_playback_device(
    context: Context,
    device_id: Option<DeviceId>,
    inner: Arc<Mutex<PlaybackInner>>,
) -> Result<Device, AudioEngineError> {
    let mut config = DeviceConfig::new(DeviceType::Playback);
    config.set_sample_rate(TARGET_SAMPLE_RATE);
    config.playback_mut().set_format(Format::F32);
    config.playback_mut().set_channels(TARGET_CHANNELS as u32);
    config.playback_mut().set_device_id(device_id);

    config.set_data_callback(move |_device, output: &mut FramesMut, _input| {
        let samples = output.as_samples_mut::<f32>();
        if let Ok(mut guard) = inner.try_lock() {
            guard.render_audio(samples);
        } else {
            samples.fill(0.0);
        }
    });

    let device = Device::new(Some(context), &config)
        .map_err(|e| AudioEngineError::DeviceOpen(e.to_string()))?;
    device
        .start()
        .map_err(|e| AudioEngineError::DeviceOpen(e.to_string()))?;
    Ok(device)
}
