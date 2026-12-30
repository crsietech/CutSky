// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Multi-cam audio-sync alignment using normalized onset-energy
//! cross-correlation (100 Hz envelopes, immune to gain differences).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use concat_core::Halt;
use concat_doc::Tick;
use concat_doc::commands::{ClipMove, Command};
use concat_doc::model::{ItemId, Model};
use concat_media::samples::{AudioDecoder, AudioOptions, SampleFormat};

const SAMPLE_RATE: u32 = 16_000;
const ENVELOPE_HZ: usize = 100;
const HOP: usize = SAMPLE_RATE as usize / ENVELOPE_HZ;
const MAX_SYNC_SECONDS: f64 = 600.0;

/// Alignment result for one camera angle relative to the reference clip.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncOffset {
    /// Timeline clip item id to shift.
    pub item: ItemId,
    /// Timeline start shift in seconds (positive means clip starts later).
    pub offset_secs: f64,
    /// Normalized peak correlation (`-1..=1`).
    pub confidence: f32,
}

/// Computes a 100 Hz onset-energy envelope (`|dE/dt|`) from a media file.
pub fn envelope_of(path: &Path, cancel: &AtomicBool) -> Result<Vec<f32>, Halt> {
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
    let max_samples = (SAMPLE_RATE as f64 * MAX_SYNC_SECONDS) as usize;
    let mut buf = Vec::with_capacity(HOP * 64);
    let mut energy = Vec::new();
    let mut total = 0usize;
    while total < max_samples {
        if cancel.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        let Some(chunk) = decoder.next_f32().map_err(|e| Halt::from(e.to_string()))? else {
            break;
        };
        total += chunk.len();
        buf.extend_from_slice(&chunk);
        while buf.len() >= HOP {
            let sq: f32 = buf[..HOP].iter().map(|s| s * s).sum();
            energy.push((sq / HOP as f32).sqrt());
            buf.drain(..HOP);
        }
    }
    Ok(onset_diff(&energy))
}

fn onset_diff(energy: &[f32]) -> Vec<f32> {
    if energy.len() < 2 {
        return Vec::new();
    }
    let mut diff = Vec::with_capacity(energy.len());
    diff.push(0.0);
    for w in energy.windows(2) {
        diff.push((w[1] - w[0]).max(0.0));
    }
    let mean: f32 = diff.iter().sum::<f32>() / diff.len() as f32;
    for v in &mut diff {
        *v -= mean;
    }
    diff
}

/// Finds the lag (in seconds) that shifts `target` to align with `reference`
/// (`reference[t] ≈ target[t - lag]`).
pub fn align_envelopes(reference: &[f32], target: &[f32], max_lag_secs: f64) -> (f64, f32) {
    if reference.len() < 10 || target.len() < 10 {
        return (0.0, 0.0);
    }
    let max_lag = ((max_lag_secs * ENVELOPE_HZ as f64).round() as isize)
        .min((reference.len().max(target.len())) as isize - 10)
        .max(0);
    let mut best_lag = 0isize;
    let mut best_corr = -1.0f32;
    for lag in -max_lag..=max_lag {
        let (r_start, t_start) = if lag >= 0 {
            (lag as usize, 0usize)
        } else {
            (0usize, (-lag) as usize)
        };
        let len = (reference.len().saturating_sub(r_start))
            .min(target.len().saturating_sub(t_start));
        if len < 20 {
            continue;
        }
        let mut dot = 0.0f32;
        let mut nr = 0.0f32;
        let mut nt = 0.0f32;
        for i in 0..len {
            let rv = reference[r_start + i];
            let tv = target[t_start + i];
            dot += rv * tv;
            nr += rv * rv;
            nt += tv * tv;
        }
        let denom = (nr * nt).sqrt();
        if denom <= 1e-6 {
            continue;
        }
        let corr = dot / denom;
        if corr > best_corr {
            best_corr = corr;
            best_lag = lag;
        }
    }
    (best_lag as f64 / ENVELOPE_HZ as f64, best_corr.clamp(-1.0, 1.0))
}

/// Builds a single undoable `Command::MoveClips` aligning all angles to >= 0.
pub fn sync_command(doc: &Model, offsets: &[SyncOffset]) -> Option<Command> {
    if offsets.len() < 2 {
        return None;
    }
    let min_start = offsets
        .iter()
        .map(|o| o.offset_secs)
        .fold(f64::INFINITY, f64::min);
    let mut moves = Vec::with_capacity(offsets.len());
    for o in offsets {
        if doc.items.rows().get(o.item).is_none() {
            continue;
        }
        let aligned = (o.offset_secs - min_start).max(0.0);
        let start = Tick::from_display_seconds(aligned)?;
        moves.push(ClipMove {
            item: o.item,
            start,
            lane: None,
        });
    }
    (!moves.is_empty()).then_some(Command::MoveClips { moves })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_correlation_recovers_known_lag() {
        let mut a = vec![0.0f32; 800];
        let mut b = vec![0.0f32; 800];
        // Synthetic claps at t = 1.0s, 2.3s, 4.1s in A; shifted +0.75s in B.
        for &pos in &[100usize, 230, 410] {
            a[pos] = 1.0;
            a[pos + 1] = 0.5;
            b[pos + 75] = 0.8;
            b[pos + 76] = 0.4;
        }
        let ea = onset_diff(&a);
        let eb = onset_diff(&b);
        let (lag, corr) = align_envelopes(&ea, &eb, 3.0);
        assert!((lag + 0.75).abs() <= 0.02, "expected lag -0.75s, got {lag}");
        assert!(corr > 0.7, "expected high corr, got {corr}");
    }
}
