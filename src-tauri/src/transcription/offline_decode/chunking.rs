use crate::audio::segment::AudioSegment;
use crate::settings::{AppSettings, SherpaOnnxLayout};

/// Exported NeMo/GigaAM encoders in sherpa-onnx fail when feature length exceeds ~5000
/// (ONNX broadcast error, e.g. 5000 vs 6279 in self-attention). ~48s at 10ms features is safe.
pub const NEMO_ENCODER_MAX_AUDIO_MS: u64 = 48_000;
/// Overlap between consecutive decode chunks to align text at boundaries.
pub const NEMO_ENCODER_CHUNK_OVERLAP_MS: u64 = 2_000;

pub fn max_offline_audio_ms(settings: &AppSettings) -> u64 {
    let layout = crate::settings::variant_spec(settings.local_stt_variant()).sherpa_layout;
    match layout {
        Some(
            SherpaOnnxLayout::GigaAmTransducerInt8
            | SherpaOnnxLayout::NemoCtcInt8
            | SherpaOnnxLayout::NemoInt8
            | SherpaOnnxLayout::NemoFpOnnx,
        ) => NEMO_ENCODER_MAX_AUDIO_MS,
        Some(SherpaOnnxLayout::Qwen3Int8) => 30_000,
        Some(
            SherpaOnnxLayout::StreamingZipformerEn2023
            | SherpaOnnxLayout::StreamingZipformerRu2024,
        ) => u64::MAX,
        None => u64::MAX,
    }
}

/// Search backward from `nominal_end_ms` to snap chunk cuts onto a quiet pause
/// so words are not split mid-syllable at encoder length limits.
fn find_low_energy_split_ms(
    audio: &AudioSegment,
    offset_ms: u64,
    nominal_end_ms: u64,
) -> u64 {
    const SEARCH_WINDOW_MS: u64 = 4_000;
    const FRAME_MS: u64 = 40;

    let min_end_ms = nominal_end_ms
        .saturating_sub(SEARCH_WINDOW_MS)
        .max(offset_ms + 1_000);
    if nominal_end_ms <= min_end_ms + FRAME_MS {
        return nominal_end_ms;
    }

    let rate = audio.sample_rate as u64;
    let channels = audio.channels.max(1) as usize;
    let frame_samples = ((rate * FRAME_MS) / 1_000) as usize * channels;
    if frame_samples == 0 {
        return nominal_end_ms;
    }

    let mut best_ms = nominal_end_ms;
    let mut best_energy = f32::INFINITY;
    let mut cursor_ms = min_end_ms;
    while cursor_ms + FRAME_MS <= nominal_end_ms {
        let start_idx = ((cursor_ms * rate) / 1_000) as usize * channels;
        let end_idx = (start_idx + frame_samples).min(audio.samples.len());
        if end_idx > start_idx {
            let energy: f32 = audio.samples[start_idx..end_idx]
                .iter()
                .map(|s| s * s)
                .sum::<f32>()
                / (end_idx - start_idx) as f32;
            if energy < best_energy {
                best_energy = energy;
                best_ms = cursor_ms + FRAME_MS / 2;
            }
        }
        cursor_ms += FRAME_MS;
    }
    best_ms
}

pub fn clip_audio_for_offline_decode(audio: &AudioSegment, max_ms: u64) -> Vec<AudioSegment> {
    let max_ms = max_ms.max(1_000);
    if audio.duration_ms <= max_ms {
        return vec![audio.clone()];
    }
    let overlap = NEMO_ENCODER_CHUNK_OVERLAP_MS.min(max_ms / 4);
    let mut out = Vec::new();
    let mut offset_ms = 0u64;
    while offset_ms < audio.duration_ms {
        let nominal_end_ms = (offset_ms + max_ms).min(audio.duration_ms);
        let end_ms = if nominal_end_ms < audio.duration_ms {
            find_low_energy_split_ms(audio, offset_ms, nominal_end_ms)
        } else {
            nominal_end_ms
        };
        let chunk = audio.clip_ms(offset_ms, end_ms);
        if !chunk.is_empty() {
            out.push(chunk);
        }
        if end_ms >= audio.duration_ms {
            break;
        }
        let next_offset = end_ms.saturating_sub(overlap);
        offset_ms = if next_offset <= offset_ms {
            end_ms
        } else {
            next_offset
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::segment::AudioSegment;

    #[test]
    fn splits_long_audio_into_chunks() {
        let rate = 16_000u32;
        let samples = vec![0.01f32; rate as usize * 63];
        let audio = AudioSegment::new(samples, rate, 1);
        let chunks = clip_audio_for_offline_decode(&audio, 48_000);
        assert!(chunks.len() >= 2);
        assert!(chunks.iter().all(|c| c.duration_ms <= 48_000));
    }

    #[test]
    fn snaps_split_to_low_energy_valley() {
        let rate = 16_000u32;
        let mut samples = vec![0.25f32; rate as usize * 60];
        // Carve a 200ms silence valley around 46.0s (inside [44s, 48s] search window).
        let silence_start = rate as usize * 46;
        let silence_end = silence_start + (rate as usize / 5);
        samples[silence_start..silence_end].fill(0.0);
        let audio = AudioSegment::new(samples, rate, 1);
        let chunks = clip_audio_for_offline_decode(&audio, 48_000);
        assert!(chunks.len() >= 2);
        let first_ms = chunks[0].duration_ms;
        assert!(
            (46_000..=46_250).contains(&first_ms),
            "expected split inside silence valley 46.0..46.25s, got {first_ms}ms"
        );
    }
}
