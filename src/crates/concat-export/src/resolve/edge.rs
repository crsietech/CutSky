// SPDX-License-Identifier: AGPL-3.0-or-later
//! Refine uncertain cutout pixels in decoded coordinates, after crop and flips.
use concat_core::frame::Frame;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_boundaries_lose_spill_without_trailing_or_shrinking() {
        for edge in 2..26 {
            let mut source = Frame::black(30, 6);
            source.fill([0, 220, 0, 255]);
            for row in source.pixels_mut().chunks_exact_mut(120) {
                row[edge * 4..edge * 4 + 3].copy_from_slice(&[110, 110, 0]);
                for p in row[(edge + 1) * 4..].chunks_exact_mut(4) {
                    p[..3].copy_from_slice(&[220, 0, 0]);
                }
            }
            let mut out = source.clone();
            for row in out.pixels_mut().chunks_exact_mut(120) {
                for x in 0..edge - 1 {
                    row[x * 4 + 3] = 0;
                }
                row[(edge - 1) * 4 + 3] = 50;
                row[edge * 4 + 3] = 128;
                row[(edge + 1) * 4 + 3] = 190;
            }
            let mut soft = out.clone();
            clean(&source, &mut soft, true);
            clean(&source, &mut out, false);
            for y in 0..6 {
                let x = edge as u32;
                assert!(out.pixel(x - 1, y).unwrap()[3] < 10);
                let p = out.pixel(x, y).unwrap();
                assert!(p[0] > 150 && p[1] < 70 && p[3] == 128);
                assert!(out.pixel(x + 1, y).unwrap()[3] > 220);
                assert_eq!(soft.pixel(x - 1, y).unwrap()[3], 50);
                assert_eq!(soft.pixel(x + 1, y).unwrap()[3], 190);
            }
        }
    }

    #[test]
    fn preserve_thin_strands_translucency_and_ambiguous_colours() {
        let mut source = Frame::black(7, 3);
        source.fill([60, 70, 80, 255]);
        let mut out = source.clone();
        for row in out.pixels_mut().chunks_exact_mut(28) {
            for (p, a) in row.chunks_exact_mut(4).zip([0, 60, 0, 0, 140, 255, 255]) {
                p[3] = a;
            }
        }
        let expected = out.clone();
        clean(&source, &mut out, false);
        assert_eq!(out.pixels(), expected.pixels());
        for row in source.pixels_mut().chunks_exact_mut(28) {
            row[4 * 4 + 3] = 170;
        }
        source.pixels_mut()[4 * 5] = 240;
        let expected = out.clone();
        clean(&source, &mut out, false);
        assert_eq!(out.pixels(), expected.pixels());
    }
}

pub(super) fn clean(source: &Frame, out: &mut Frame, feathered: bool) {
    let w = source.width() as usize;
    let h = source.height() as usize;
    if w < 3 || h < 3 {
        return;
    }
    let rgb = source.pixels();
    let pixels = out.pixels_mut();
    // A frozen alpha plane keeps the result independent of traversal order.
    let alpha: Vec<_> = pixels.chunks_exact(4).map(|p| p[3]).collect();
    // A soft boundary can have a fringe on either side of its mixed pixel.
    let radius = (w.max(h) / 480).clamp(3, 6);
    for (i, dst) in pixels.chunks_exact_mut(4).enumerate() {
        let a = alpha[i];
        if a == 0 || a == 255 || rgb[4 * i + 3] != 255 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        let mut fg = None;
        let mut bg = None;
        // Prefer the nearest reliable colour on each side of the boundary.
        for r in 1..=radius {
            for ny in [y.saturating_sub(r), y, (y + r).min(h - 1)] {
                for nx in [x.saturating_sub(r), x, (x + r).min(w - 1)] {
                    let j = ny * w + nx;
                    if i == j || rgb[4 * j + 3] != 255 {
                        continue;
                    }
                    if alpha[j] >= 246 && fg.is_none() {
                        fg = Some(j * 4);
                    }
                    if alpha[j] <= 9 && bg.is_none() {
                        bg = Some(j * 4);
                    }
                }
            }
            if fg.is_some() && bg.is_some() {
                break;
            }
        }
        let (Some(f), Some(b)) = (fg, bg) else {
            continue;
        };
        // Project the observed colour onto the local background-to-subject
        // line. Reject ambiguous colours and pixels on unrelated textures.
        let mut contrast = 0.;
        let mut dot = 0.;
        let mut energy = 0.;
        for c in 0..3 {
            let delta = rgb[f + c] as f32 - rgb[b + c] as f32;
            let observed = dst[c] as f32 - rgb[b + c] as f32;
            contrast += delta * delta;
            dot += observed * delta;
            energy += observed * observed;
        }
        if contrast < 48. * 48. {
            continue;
        }
        let coverage = (dot / contrast).clamp(0., 1.);
        let residual = (energy - 2. * coverage * dot + coverage * coverage * contrast).max(0.);
        let confidence = (1. - residual / (36. * 36.)).max(0.);
        let original = a as f32 / 255.;
        if !feathered {
            let weight = if coverage < original { 0.85 } else { 0.55 };
            dst[3] =
                ((original + weight * confidence * (coverage - original)) * 255.).round() as u8;
        }
        // Remove the background tint from mixed pixels without changing the
        // requested feather or copying background colour into fine strands.
        let strength = confidence * (1. - coverage) * (coverage * 5.).min(1.) * 0.85;
        for c in 0..3 {
            let v = dst[c] as f32;
            dst[c] = (v + strength * (rgb[f + c] as f32 - v)).round() as u8;
        }
    }
}
