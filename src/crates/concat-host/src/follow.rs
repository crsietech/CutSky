// SPDX-License-Identifier: AGPL-3.0-or-later
//! Crop-local follow shots. The input and result keep identical dimensions.
use super::{Crop, crop_frame};
use concat_core::{Frame, Halt};
use concat_vision::{
    faces::{FaceSmoother, Faces},
    point_track::PointTracker,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

/// Subject used to frame a follow shot.
#[derive(Clone, Copy)]
pub enum Follow {
    /// Stabilize a textured point in visible crop coordinates.
    Point(f32, f32),
    /// Center the subject's face.
    Face,
    /// Place the eyes near the upper third.
    Eyes,
}

fn draw(source: &Frame, output: &mut Frame, origin: (u32, u32), anchor: (f32, f32), eyes: bool) {
    let (w, h) = (source.width() as usize, source.height() as usize);
    let stride = output.width() as usize;
    let inv = if eyes { 1.0 / 1.30 } else { 1.0 / 1.25 };
    let x0 = (anchor.0 - 0.5 * inv).clamp(0., 1. - inv) * w as f32;
    let y0 = (anchor.1 - (if eyes { 0.38 } else { 0.5 }) * inv).clamp(0., 1. - inv) * h as f32;
    let pixels = source.pixels();
    let out = output.pixels_mut();
    let columns: Vec<_> = (0..w)
        .map(|x| {
            let u = x0 + x as f32 * inv;
            let l = (u as usize).min(w - 1);
            (l * 4, (l + 1).min(w - 1) * 4, u.fract())
        })
        .collect();
    for y in 0..h {
        let v = y0 + y as f32 * inv;
        let top = (v as usize).min(h - 1);
        let a = top * w * 4;
        let b = (top + 1).min(h - 1) * w * 4;
        let start = ((y + origin.1 as usize) * stride + origin.0 as usize) * 4;
        for (dst, &(l, r, t)) in out[start..start + w * 4].chunks_exact_mut(4).zip(&columns) {
            for c in 0..4 {
                let row =
                    |i: usize| pixels[i + l + c] as f32 * (1. - t) + pixels[i + r + c] as f32 * t;
                dst[c] = (row(a) * (1. - v.fract()) + row(b) * v.fract() + 0.5) as u8;
            }
        }
    }
}

/// Render a tracked crop into a new file, leaving original media untouched.
#[allow(clippy::too_many_arguments)]
pub fn render_follow(
    path: &Path,
    start: f64,
    duration: f64,
    target: &Path,
    kind: Follow,
    crop: Option<Crop>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Halt> {
    let mut point = match kind {
        Follow::Point(x, y) => Some(PointTracker::new(x, y)),
        _ => None,
    };
    let faces = if point.is_none() {
        Some(Faces::new().map_err(Halt::from)?)
    } else {
        None
    };
    let mut smoother = FaceSmoother::new();
    let mut last: Option<(f32, f32)> = None;
    let mut missed = 0;
    let mut index = 0usize;
    let mut moved = false;
    let eyes = matches!(kind, Follow::Eyes);
    let result = crate::face_filters::render_frames(
        path,
        start,
        duration,
        target,
        cancel,
        progress,
        false,
        |out, _| {
            let (input, x, y) = match crop {
                Some(rect) => crop_frame(out, rect),
                None => (out.clone(), 0, 0),
            };
            let anchor = if let Some(detector) = &faces {
                let found = detector.find(&input).map_err(Halt::from)?;
                let tracked = smoother.update(&found);
                let pos = |f: &concat_vision::faces::Face| {
                    if eyes {
                        f.eye_center()
                    } else {
                        (
                            (f.bounds[0] + f.bounds[2]) * 0.5,
                            (f.bounds[1] + f.bounds[3]) * 0.5,
                        )
                    }
                };
                let score = |f: &concat_vision::faces::Face| {
                    if let Some((cx, cy)) = last {
                        let (u, v) = pos(f);
                        (u - cx).hypot(v - cy)
                    } else {
                        -(f.bounds[2] - f.bounds[0]) * (f.bounds[3] - f.bounds[1])
                    }
                };
                tracked
                    .iter()
                    .filter(|f| score(f) < 0.32)
                    .min_by(|a, b| score(a).total_cmp(&score(b)))
                    .map(pos)
            } else {
                // Bound search cost and allow fast motion in full-resolution footage.
                let reduced;
                let patch = if input.width().max(input.height()) > 512 {
                    let longest = input.width().max(input.height());
                    let w = (input.width() * 512 / longest).max(1);
                    let h = (input.height() * 512 / longest).max(1);
                    let mut thumb = Frame::black(w, h);
                    for (i, pixel) in thumb.pixels_mut().chunks_exact_mut(4).enumerate() {
                        let u = i as u32 % w * input.width() / w;
                        let v = i as u32 / w * input.height() / h;
                        let a = ((v * input.width() + u) * 4) as usize;
                        pixel.copy_from_slice(&input.pixels()[a..a + 4]);
                    }
                    reduced = thumb;
                    &reduced
                } else {
                    &input
                };
                let sample = point.as_mut().unwrap().push(index as f64, patch);
                if let Follow::Point(px, py) = kind {
                    moved |=
                        sample.confidence >= 0.2 && (sample.x - px).hypot(sample.y - py) > 0.002;
                }
                (sample.confidence >= 0.2).then_some((sample.x, sample.y))
            };
            index += 1;
            if let Some((cx, cy)) = anchor {
                missed = 0;
                let k = if point.is_some() { 0.85 } else { 0.55 };
                last = Some(last.map_or((cx, cy), |(a, b)| (a + (cx - a) * k, b + (cy - b) * k)));
            } else {
                missed += 1;
                if missed > 12 {
                    return Err(Halt::from(
                        "Target lost. Split near the change and select a clearer subject. Original clip kept.",
                    ));
                }
            }
            if let Some(anchor) = last {
                draw(&input, out, (x, y), anchor, eyes);
            }
            Ok(())
        },
    )?;
    if last.is_none() || (point.is_some() && !moved) {
        let _ = std::fs::remove_file(&result);
        return Err(Halt::from(if point.is_some() {
            "No point motion detected. Mark a moving edge in Select objects."
        } else {
            "No face detected. Try a clearer view."
        }));
    }
    Ok(result)
}
