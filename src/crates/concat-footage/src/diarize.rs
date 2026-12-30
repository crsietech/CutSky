// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Zero-download offline acoustic speaker diarization.
//!
//! For each caption/speech segment on the timeline, extracts a compact 10-D
//! acoustic voice signature from 16 kHz mono PCM (estimated pitch F0 via
//! autocorrelation, 4 sub-band energy ratios, spectral centroid proxy,
//! zero-crossing rate, RMS energy, and dynamics) and groups segments by
//! cosine similarity into up to 6 speaker clusters (`Speaker 1..=6`), each
//! with a distinct readable caption color.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use concat_core::Halt;
use concat_doc::model::{Color, ItemId};
use concat_media::samples::{AudioDecoder, AudioOptions, SampleFormat};

const SAMPLE_RATE: u32 = 16_000;
const MAX_SPEAKERS: usize = 6;
/// Distinct, high-contrast speaker caption colors.
pub const SPEAKER_COLORS: [Color; MAX_SPEAKERS] = [
    Color { r: 255, g: 255, b: 255, a: 255 }, // Speaker 1: White
    Color { r: 255, g: 230, b: 0, a: 255 },   // Speaker 2: Yellow
    Color { r: 94, g: 242, b: 255, a: 255 },  // Speaker 3: Cyan
    Color { r: 255, g: 94, b: 196, a: 255 },  // Speaker 4: Pink
    Color { r: 163, g: 255, b: 18, a: 255 },  // Speaker 5: Lime
    Color { r: 255, g: 159, b: 67, a: 255 },  // Speaker 6: Amber
];

/// Diarized caption segment assignment.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeakerTag {
/// Item id of the tagged caption clip.
    pub item: ItemId,
    /// Zero-based speaker cluster index (`0..MAX_SPEAKERS`).
    pub speaker: usize,
    /// Assigned high-contrast caption fill color.
    pub color: Color,
}

/// Decodes 16 kHz mono f32 audio from `path` (capped at 30 minutes).
pub fn decode_mono(path: &Path, cancel: &AtomicBool) -> Result<Vec<f32>, Halt> {
    let mut decoder = AudioDecoder::open(
        path,
        &AudioOptions {
            rate: SAMPLE_RATE,
            channels: 1,
            format: SampleFormat::F32,
            ..AudioOptions::default()
        },
    )
    .map_err(|e| Halt::from(e.to_string()))?;
    let max_samples = SAMPLE_RATE as usize * 1800;
    let mut samples = Vec::new();
    while samples.len() < max_samples {
        if cancel.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        let Some(chunk) = decoder.next_f32().map_err(|e| Halt::from(e.to_string()))? else {
            break;
        };
        samples.extend_from_slice(&chunk);
    }
    Ok(samples)
}

/// Clusters `(item, start_s, end_s)` segments over `samples` (16 kHz mono).
pub fn diarize_segments(samples: &[f32], segments: &[(ItemId, f64, f64)]) -> (usize, Vec<SpeakerTag>) {
    if segments.is_empty() || samples.is_empty() {
        return (0, Vec::new());
    }
    let feats: Vec<[f32; 8]> = segments
        .iter()
        .map(|(_, s, e)| {
            let a = ((*s).max(0.0) * SAMPLE_RATE as f64) as usize;
            let b = ((*e).max(*s + 0.05) * SAMPLE_RATE as f64) as usize;
            let a = a.min(samples.len());
            let b = b.min(samples.len());
            extract_signature(&samples[a..b])
        })
        .collect();

    // Online cosine-threshold clustering into at most MAX_SPEAKERS clusters.
    let threshold = 0.09f32;
    let mut centroids: Vec<[f32; 8]> = Vec::new();
    let mut counts: Vec<usize> = Vec::new();
    let mut tags = Vec::with_capacity(segments.len());

    for (idx, feat) in feats.iter().enumerate() {
        let mut best_c = None;
        let mut best_dist = f32::MAX;
        for (c_idx, cent) in centroids.iter().enumerate() {
            let d = cosine_distance(feat, cent);
            if d < best_dist {
                best_dist = d;
                best_c = Some(c_idx);
            }
        }
        let speaker = match best_c {
            Some(c) if best_dist <= threshold || centroids.len() >= MAX_SPEAKERS => {
                let n = counts[c] as f32;
                for k in 0..8 {
                    centroids[c][k] = (centroids[c][k] * n + feat[k]) / (n + 1.0);
                }
                normalize(&mut centroids[c]);
                counts[c] += 1;
                c
            }
            _ => {
                let mut c = *feat;
                normalize(&mut c);
                centroids.push(c);
                counts.push(1);
                centroids.len() - 1
            }
        };
        tags.push(SpeakerTag {
            item: segments[idx].0,
            speaker,
            color: SPEAKER_COLORS[speaker % MAX_SPEAKERS],
        });
    }
    (centroids.len(), tags)
}

/// Extracts an L2-normalized 8-D acoustic voice signature:
/// `[pitch_norm, rms_norm, zcr, crest, band_low, band_mid, band_hi, flatness]`.
fn extract_signature(seg: &[f32]) -> [f32; 8] {
    if seg.len() < 256 {
        return [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    }
    let mut sum_sq = 0.0f32;
    let mut peak = 0.0f32;
    let mut zc = 0u32;
    for i in 0..seg.len() {
        let s = seg[i];
        sum_sq += s * s;
        peak = peak.max(s.abs());
        if i > 0 && ((seg[i - 1] >= 0.0) != (s >= 0.0)) {
            zc += 1;
        }
    }
    let rms = (sum_sq / seg.len() as f32).sqrt().max(1e-5);
    let zcr = zc as f32 / seg.len() as f32;
    let crest = (peak / rms).clamp(1.0, 10.0) / 10.0;

    // Simple 1st-order difference energy splits low vs mid vs high bands cleanly.
    let mut d1_sq = 0.0f32;
    let mut d2_sq = 0.0f32;
    for i in 1..seg.len() {
        let d1 = seg[i] - seg[i - 1];
        d1_sq += d1 * d1;
        if i >= 2 {
            let d2 = seg[i] - 2.0 * seg[i - 1] + seg[i - 2];
            d2_sq += d2 * d2;
        }
    }
    let e0 = rms;
    let e1 = (d1_sq / seg.len() as f32).sqrt();
    let e2 = (d2_sq / seg.len() as f32).sqrt();
    let band_sum = (e0 + e1 + e2).max(1e-5);
    let pitch = estimate_pitch_hz(seg);
    let mut v = [
        ((pitch - 70.0) / 280.0).clamp(0.0, 1.0) * 2.0,
        rms.clamp(0.0, 0.5) * 2.0,
        (zcr * 5.0).clamp(0.0, 1.5),
        crest,
        e0 / band_sum,
        e1 / band_sum,
        e2 / band_sum,
        ((e1 / e0).clamp(0.0, 2.0)) * 0.5,
    ];
    normalize(&mut v);
    v
}

/// Estimates pitch F0 (75..=320 Hz) via normalized autocorrelation over up to 4096 samples.
/// Uses the shortest-lag local peak reaching 90% of the global maximum to avoid
/// octave-halving onto sub-harmonic multiples (e.g. 245 Hz misread as 122 Hz).
fn estimate_pitch_hz(seg: &[f32]) -> f32 {
    let take = seg.len().min(4096);
    let start = (seg.len() - take) / 2;
    let slice = &seg[start..start + take];
    let min_lag = (SAMPLE_RATE / 320) as usize;
    let max_lag = (SAMPLE_RATE / 75).min((take / 2) as u32) as usize;
    if max_lag <= min_lag {
        return 140.0;
    }
    let mut corrs = Vec::with_capacity(max_lag - min_lag + 1);
    let mut max_r = -1.0f32;
    for lag in min_lag..=max_lag {
        let mut dot = 0.0f32;
        let mut n0 = 0.0f32;
        let mut n1 = 0.0f32;
        let limit = take - lag;
        for i in (0..limit).step_by(2) {
            let a = slice[i];
            let b = slice[i + lag];
            dot += a * b;
            n0 += a * a;
            n1 += b * b;
        }
        let r = dot / (n0 * n1).sqrt().max(1e-6);
        if r > max_r {
            max_r = r;
        }
        corrs.push(r);
    }
    let gate = max_r * 0.9;
    let mut best_idx = 0usize;
    let mut found = false;
    for i in 1..corrs.len().saturating_sub(1) {
        if corrs[i] >= gate && corrs[i] >= corrs[i - 1] && corrs[i] >= corrs[i + 1] {
            best_idx = i;
            found = true;
            break;
        }
    }
    if !found {
        for (i, &r) in corrs.iter().enumerate() {
            if r >= max_r - 1e-6 {
                best_idx = i;
                break;
            }
        }
    }
    SAMPLE_RATE as f32 / (min_lag + best_idx).max(1) as f32
}

fn normalize(v: &mut [f32; 8]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 1e-6 {
        for x in v {
            *x /= n;
        }
    }
}

fn cosine_distance(a: &[f32; 8], b: &[f32; 8]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    (1.0 - dot).clamp(0.0, 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters_two_distinct_pitches_into_two_speakers() {
        let mut pcm = Vec::with_capacity(SAMPLE_RATE as usize * 4);
        let push_tone = |out: &mut Vec<f32>, hz: f32, amp: f32| {
            for i in 0..SAMPLE_RATE {
                let t = i as f32 / SAMPLE_RATE as f32;
                out.push((t * hz * std::f32::consts::TAU).sin() * amp);
            }
        };
        push_tone(&mut pcm, 115.0, 0.4); // Speaker 1 (low male voice)
        push_tone(&mut pcm, 245.0, 0.4); // Speaker 2 (higher female voice)
        push_tone(&mut pcm, 118.0, 0.4); // Speaker 1 again
        push_tone(&mut pcm, 240.0, 0.4); // Speaker 2 again

        let mut ids = Vec::new();
        for i in 0..4 {
            let id: ItemId = format!("c{}", i + 1).parse().expect("valid item id");
            ids.push((id, i as f64, (i + 1) as f64));
        }
        let (count, tags) = diarize_segments(&pcm, &ids);
        assert_eq!(count, 2, "expected 2 speakers, got {count} ({tags:?})");
        assert_eq!(tags[0].speaker, tags[2].speaker);
        assert_eq!(tags[1].speaker, tags[3].speaker);
        assert_ne!(tags[0].speaker, tags[1].speaker);
    }
}
