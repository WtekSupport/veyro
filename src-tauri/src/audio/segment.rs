use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct AudioSegment {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
    pub duration_ms: u64,
}

impl AudioSegment {
    pub fn new(samples: Vec<f32>, sample_rate: u32, channels: u16) -> Self {
        let channels = channels.max(1);
        let duration_ms = if sample_rate == 0 {
            0
        } else {
            let frames = samples.len() as u64 / channels as u64;
            (frames * 1000) / sample_rate as u64
        };

        Self {
            samples,
            sample_rate,
            channels,
            duration_ms,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Pad trailing silence so decoders with a minimum window (e.g. whisper ≥ 1 s) still run.
    pub fn pad_to_min_duration_ms(&self, min_ms: u64) -> Self {
        if min_ms == 0 || self.duration_ms >= min_ms || self.sample_rate == 0 {
            return self.clone();
        }
        let need_ms = min_ms.saturating_sub(self.duration_ms);
        let channels = self.channels.max(1) as u64;
        let rate = self.sample_rate as u64;
        let extra_frames = need_ms.saturating_mul(rate).saturating_add(999) / 1000;
        let extra_samples = extra_frames.saturating_mul(channels) as usize;
        if extra_samples == 0 {
            return self.clone();
        }
        let mut samples = self.samples.clone();
        samples.extend(std::iter::repeat_n(0.0f32, extra_samples));
        Self::new(samples, self.sample_rate, self.channels)
    }

    /// Inclusive start, exclusive end in milliseconds on this segment's timeline.
    pub fn clip_ms(&self, start_ms: u64, end_ms: u64) -> Self {
        if self.sample_rate == 0 || self.samples.is_empty() {
            return Self::new(Vec::new(), self.sample_rate, self.channels);
        }
        let end_ms = end_ms.max(start_ms);
        let channels = self.channels.max(1) as u64;
        let rate = self.sample_rate as u64;
        let frame_samples = channels;
        let total_frames = self.samples.len() as u64 / frame_samples;
        let start_frame = (start_ms.saturating_mul(rate) / 1000).min(total_frames);
        let end_frame = (end_ms.saturating_mul(rate) / 1000).min(total_frames).max(start_frame);
        let start_index = (start_frame * frame_samples) as usize;
        let end_index = (end_frame * frame_samples) as usize;
        Self::new(
            self.samples[start_index..end_index].to_vec(),
            self.sample_rate,
            self.channels,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_extends_short_clip_to_min_duration() {
        let short = AudioSegment::new(vec![0.1; 16_000 * 7 / 10], 16_000, 1);
        assert_eq!(short.duration_ms, 700);
        let padded = short.pad_to_min_duration_ms(1000);
        assert!(padded.duration_ms >= 1000);
        assert_eq!(&padded.samples[..short.samples.len()], short.samples.as_slice());
    }
}
