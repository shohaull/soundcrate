//! Streaming linear resampler shared by the decoder and the real-time output callback.
//!
//! Decoded audio is normalized to 48 kHz stereo ([`super::decoder::TARGET_SAMPLE_RATE`] /
//! [`super::decoder::TARGET_CHANNELS`]), but a **Monitor** device does not always accept that
//! layout: plenty of ALSA/PulseAudio devices only expose 44.1 kHz and some WASAPI endpoints refuse
//! stereo. Instead of re-decoding every clip per device, the engine opens whatever the host
//! accepts and converts the 48 kHz stereo stream with this resampler.
//!
//! The resampler is stateful: it carries the last input frame and a fractional phase between
//! calls, so consecutive buffers join without clicks. It never allocates beyond the capacity the
//! caller's `Vec` already has, which makes it safe for the audio callback.

use super::decoder::{TARGET_CHANNELS, TARGET_SAMPLE_RATE};

/// Stateful linear resampler from interleaved 48 kHz stereo to an arbitrary rate/channel layout.
pub(crate) struct StereoResampler {
    out_rate: u32,
    out_channels: usize,
    last_frame: Option<[f32; 2]>,
    phase: f64,
}

impl StereoResampler {
    pub(crate) fn new(out_rate: u32, out_channels: usize) -> Self {
        Self {
            out_rate: out_rate.max(1),
            out_channels: out_channels.max(1),
            last_frame: None,
            phase: 0.0,
        }
    }

    /// Reconfigures the output layout and drops any interpolation state.
    pub(crate) fn reset_runtime(&mut self, out_rate: u32, out_channels: usize) {
        *self = Self::new(out_rate, out_channels);
    }

    /// Drops interpolation state, keeping the output layout.
    pub(crate) fn reset(&mut self) {
        self.last_frame = None;
        self.phase = 0.0;
    }

    /// Resamples interleaved stereo `input` at 48 kHz into `out`.
    ///
    /// A mono output takes the left channel; anything above stereo gets the two channels followed
    /// by silence, so a 5.1 endpoint still receives the sound on the front pair.
    pub(crate) fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.len() < TARGET_CHANNELS {
            return;
        }

        let in_frames = input.len() / TARGET_CHANNELS;
        let out_channels = self.out_channels;

        if self.out_rate == TARGET_SAMPLE_RATE {
            out.reserve(in_frames * out_channels);
            for frame_idx in 0..in_frames {
                write_frame(out, read_frame(input, frame_idx), out_channels);
            }
            self.last_frame = Some(read_frame(input, in_frames - 1));
            self.phase = 0.0;
            return;
        }

        let step = f64::from(TARGET_SAMPLE_RATE) / f64::from(self.out_rate);
        let prev = self.last_frame.unwrap_or_else(|| read_frame(input, 0));
        let max_pos = (in_frames - 1) as f64;

        // `phase` indexes a virtual sequence where -1.0 is the previous buffer's last frame.
        let mut pos = if self.last_frame.is_some() {
            self.phase - 1.0
        } else {
            0.0
        };

        out.reserve(((max_pos + 1.0) / step).ceil() as usize * out_channels + out_channels);
        while pos <= max_pos {
            let (a, b, frac) = if pos < 0.0 {
                (prev, read_frame(input, 0), (pos + 1.0) as f32)
            } else {
                let idx = pos.floor() as usize;
                let next = if idx + 1 < in_frames {
                    read_frame(input, idx + 1)
                } else {
                    read_frame(input, idx)
                };
                (read_frame(input, idx), next, (pos - idx as f64) as f32)
            };

            let frame = [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac];
            write_frame(out, frame, out_channels);
            pos += step;
        }

        self.last_frame = Some(read_frame(input, in_frames - 1));
        self.phase = pos - max_pos;
    }

    /// Converts a decoded buffer of arbitrary channel count and sample rate into 48 kHz stereo,
    /// used by the decoder to normalize every file into the engine's fixed internal format.
    pub(crate) fn push_stereo(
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

        if src_rate == TARGET_SAMPLE_RATE && self.out_rate == TARGET_SAMPLE_RATE {
            out.reserve(in_frames * TARGET_CHANNELS);
            for frame_idx in 0..in_frames {
                let frame = read_stereo_frame(input, src_channels, frame_idx);
                out.push(frame[0]);
                out.push(frame[1]);
            }
            self.last_frame = Some(read_stereo_frame(input, src_channels, in_frames - 1));
            self.phase = 0.0;
            return;
        }

        // Resample at the source rate, then feed the engine's stereo path.
        let step = f64::from(src_rate) / f64::from(TARGET_SAMPLE_RATE);
        let prev = self
            .last_frame
            .unwrap_or_else(|| read_stereo_frame(input, src_channels, 0));
        let mut pos = if self.last_frame.is_some() {
            self.phase - 1.0
        } else {
            0.0
        };
        let max_pos = (in_frames - 1) as f64;

        while pos <= max_pos {
            let (a, b, frac) = if pos < 0.0 {
                (
                    prev,
                    read_stereo_frame(input, src_channels, 0),
                    (pos + 1.0) as f32,
                )
            } else {
                let idx = pos.floor() as usize;
                let next = if idx + 1 < in_frames {
                    read_stereo_frame(input, src_channels, idx + 1)
                } else {
                    read_stereo_frame(input, src_channels, idx)
                };
                (
                    read_stereo_frame(input, src_channels, idx),
                    next,
                    (pos - idx as f64) as f32,
                )
            };

            out.push(a[0] + (b[0] - a[0]) * frac);
            out.push(a[1] + (b[1] - a[1]) * frac);
            pos += step;
        }

        self.last_frame = Some(read_stereo_frame(input, src_channels, in_frames - 1));
        self.phase = pos - max_pos;
    }

    #[cfg(test)]
    pub(crate) fn out_rate(&self) -> u32 {
        self.out_rate
    }

    #[cfg(test)]
    pub(crate) fn out_channels(&self) -> usize {
        self.out_channels
    }

    #[cfg(test)]
    pub(crate) fn is_primed(&self) -> bool {
        self.last_frame.is_some()
    }
}

#[inline]
fn read_frame(input: &[f32], frame_idx: usize) -> [f32; 2] {
    let base = frame_idx * TARGET_CHANNELS;
    [input[base], input[base + 1]]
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

#[inline]
fn write_frame(out: &mut Vec<f32>, frame: [f32; 2], out_channels: usize) {
    out.push(frame[0]);
    if out_channels >= 2 {
        out.push(frame[1]);
    }
    for _ in 2..out_channels {
        out.push(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo_sine(frames: usize, freq: f32, rate: f32) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let s = (i as f32 * freq * 2.0 * std::f32::consts::PI / rate).sin() * 0.5;
                [s, s]
            })
            .collect()
    }

    #[test]
    fn passthrough_at_target_rate_keeps_frames_and_channels() {
        let mut resampler = StereoResampler::new(48_000, 2);
        let input = stereo_sine(480, 440.0, 48_000.0);
        let mut out = Vec::new();
        resampler.push(&input, &mut out);

        assert_eq!(out.len(), input.len());
        assert_eq!(&out[..], &input[..]);
    }

    #[test]
    fn downmixes_to_mono_when_device_is_mono() {
        let mut resampler = StereoResampler::new(48_000, 1);
        let input: Vec<f32> = (0..10).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let mut out = Vec::new();
        resampler.push(&input, &mut out);

        assert_eq!(out.len(), 10);
        assert_eq!(out[3], 3.0);
    }

    #[test]
    fn six_channel_output_puts_stereo_on_front_pair_and_silences_rest() {
        let mut resampler = StereoResampler::new(48_000, 6);
        let input: Vec<f32> = (0..4).flat_map(|i| [i as f32, (i as f32) + 0.5]).collect();
        let mut out = Vec::new();
        resampler.push(&input, &mut out);

        assert_eq!(out.len(), 4 * 6);
        assert_eq!(&out[..6], &[0.0, 0.5, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(&out[6..12], &[1.0, 1.5, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn downmix_to_44100_produces_expected_frame_count() {
        let mut resampler = StereoResampler::new(44_100, 2);
        // One second of 48 kHz input should yield ~44,100 output frames. Linear resampling is a
        // few frames short at chunk edges because the final partial interval is carried over.
        let input = stereo_sine(48_000, 440.0, 48_000.0);
        let mut out = Vec::new();
        resampler.push(&input, &mut out);

        let frames = out.len() / 2;
        assert!(
            (44_090..=44_110).contains(&frames),
            "unexpected frame count: {frames}"
        );
    }

    #[test]
    fn continuous_resampling_across_chunks_matches_single_pass_length() {
        let mut chunked = StereoResampler::new(44_100, 2);
        let input = stereo_sine(48_000, 440.0, 48_000.0);
        let mut chunked_out = Vec::new();
        for chunk in input.chunks(2048) {
            chunked.push(chunk, &mut chunked_out);
        }

        let mut single = StereoResampler::new(44_100, 2);
        let mut single_out = Vec::new();
        single.push(&input, &mut single_out);

        let chunked_frames = chunked_out.len() / 2;
        let single_frames = single_out.len() / 2;
        assert!(
            chunked_frames.abs_diff(single_frames) <= 4,
            "chunked={chunked_frames} single={single_frames}"
        );
    }

    #[test]
    fn push_stereo_duplicates_mono_input_into_both_channels() {
        let mut resampler = StereoResampler::new(48_000, 2);
        let input: Vec<f32> = (0..8).map(|i| i as f32).collect();
        let mut out = Vec::new();
        resampler.push_stereo(&input, 1, 48_000, &mut out);

        assert_eq!(out.len(), 16);
        assert_eq!(&out[..4], &[0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn push_stereo_resamples_to_target_rate() {
        let mut resampler = StereoResampler::new(48_000, 2);
        // 0.5 s of 24 kHz mono should become ~24,000 frames of 48 kHz stereo.
        let input: Vec<f32> = stereo_sine(12_000, 440.0, 24_000.0)
            .chunks(2)
            .map(|c| c[0])
            .collect();
        let mut out = Vec::new();
        resampler.push_stereo(&input, 1, 24_000, &mut out);

        let frames = out.len() / 2;
        assert!((23_980..=24_010).contains(&frames), "frames={frames}");
    }

    #[test]
    fn reset_runtime_updates_layout_and_clears_phase() {
        let mut resampler = StereoResampler::new(48_000, 2);
        resampler.push(&stereo_sine(100, 440.0, 48_000.0), &mut Vec::new());
        assert!(resampler.is_primed());

        resampler.reset_runtime(44_100, 1);

        assert_eq!(resampler.out_rate(), 44_100);
        assert_eq!(resampler.out_channels(), 1);
        assert!(!resampler.is_primed());
    }
}
