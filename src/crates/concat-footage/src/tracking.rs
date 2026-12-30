// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Point/patch motion tracking, full-frame camera motion tracking, and
//! BlazeFace face-follow camera keyframes over a clip's shown source window.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use concat_core::{Halt, Rational};
use concat_doc::Tick;
use concat_doc::commands::{Command, KeyProperty};
use concat_doc::model::{Ease, ItemId, Model};
use concat_media::{DecodeOptions, Decoder, FrameSource};
use concat_vision::faces::{FaceSmoother, Faces};
use concat_vision::point_track::{CameraTracker, PointTracker};

/// Sampling rate for point/camera tracking (frames per second of source).
const SAMPLE_FPS: f64 = 10.0;
const TRACK_SIDE: u32 = 320;

/// One offset/scale/rotation keyframe sample in clip-content time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackKey {
    /// Time in clip-content seconds.
    pub at: f64,
    /// Horizontal offset relative to center.
    pub offset_x: f64,
    /// Vertical offset relative to center.
    pub offset_y: f64,
    /// Scale multiplier (`1.0` unchanged).
    pub scale: f64,
    /// Rotation angle in degrees.
    pub rotation_deg: f64,
}

fn open_window(path: &Path, src_start: f64, side: u32) -> Result<(Decoder, f64), Halt> {
    let fps = concat_media::probe(path)
        .ok()
        .and_then(|info| info.video.map(|v| v.frame_rate.fps().as_f64()))
        .unwrap_or(30.0)
        .clamp(1.0, 240.0);
    let start = Rational::approximate(src_start.max(0.0)).unwrap_or(Rational::ZERO);
    let options = DecodeOptions::default()
        .in_software()
        .threaded(2)
        .scaled_to(side, side)
        .starting_at(start);
    let decoder = Decoder::open(path, &options).map_err(|e| Halt::from(e.to_string()))?;
    Ok((decoder, fps))
}

/// Tracks a point starting at normalized `(x0, y0)` across `[src_start, src_end]`.
pub fn track_point(
    path: &Path,
    src_start: f64,
    src_end: f64,
    x0: f32,
    y0: f32,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<TrackKey>, Halt> {
    let duration = (src_end - src_start).max(0.1);
    let (mut decoder, fps) = open_window(path, src_start, TRACK_SIDE)?;
    let mut tracker = PointTracker::new(x0, y0);
    let mut keys = Vec::new();
    let step = 1.0 / SAMPLE_FPS;
    let mut next_t = 0.0f64;
    let mut idx = 0u64;
    while let Some(frame) = decoder.next_frame().map_err(|e| Halt::from(e.to_string()))? {
        if cancel.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        let abs_t = decoder
            .position()
            .map_or(src_start + idx as f64 / fps, |r| r.as_f64());
        idx += 1;
        let t = (abs_t - src_start).max(0.0);
        if t > duration + 1e-3 {
            break;
        }
        if t + 1e-4 < next_t {
            continue;
        }
        let s = tracker.push(t, &frame);
        keys.push(TrackKey {
            at: t,
            offset_x: f64::from(s.x - x0),
            offset_y: f64::from(s.y - y0),
            scale: 1.0,
            rotation_deg: 0.0,
        });
        next_t = t + step;
        progress((t / duration).clamp(0.0, 1.0) as f32);
    }
    Ok(keys)
}

/// Tracks cumulative camera movement (pan, zoom, roll) across `[src_start, src_end]`.
pub fn track_camera(
    path: &Path,
    src_start: f64,
    src_end: f64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<TrackKey>, Halt> {
    let duration = (src_end - src_start).max(0.1);
    let (mut decoder, fps) = open_window(path, src_start, TRACK_SIDE)?;
    let mut tracker = CameraTracker::new();
    let mut keys = Vec::new();
    let step = 1.0 / SAMPLE_FPS;
    let mut next_t = 0.0f64;
    let mut idx = 0u64;
    while let Some(frame) = decoder.next_frame().map_err(|e| Halt::from(e.to_string()))? {
        if cancel.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        let abs_t = decoder
            .position()
            .map_or(src_start + idx as f64 / fps, |r| r.as_f64());
        idx += 1;
        let t = (abs_t - src_start).max(0.0);
        if t > duration + 1e-3 {
            break;
        }
        if t + 1e-4 < next_t {
            continue;
        }
        let s = tracker.push(t, &frame);
        keys.push(TrackKey {
            at: t,
            offset_x: s.dx.clamp(-1.5, 1.5),
            offset_y: s.dy.clamp(-1.5, 1.5),
            scale: s.scale.clamp(0.5, 2.5),
            rotation_deg: s.rotation_deg.clamp(-45.0, 45.0),
        });
        next_t = t + step;
        progress((t / duration).clamp(0.0, 1.0) as f32);
    }
    Ok(keys)
}

/// Follows the largest BlazeFace face smoothly with adaptive temporal
/// smoothing and damped pan + zoom (`1.25×`).
pub fn track_face_follow(
    path: &Path,
    src_start: f64,
    src_end: f64,
    zoom: f64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<TrackKey>, Halt> {
    track_face_anchor(path, src_start, src_end, zoom, false, cancel, progress)
}

/// CapCut-style Eye-Tracking Camera: locks smoothly onto the midpoint between
/// both BlazeFace eye landmarks, keeping eyes steady near the upper-third line
/// (`y = 0.38`) with adaptive temporal smoothing and damped pan + zoom (`1.3×`).
pub fn track_eye_follow(
    path: &Path,
    src_start: f64,
    src_end: f64,
    zoom: f64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<TrackKey>, Halt> {
    track_face_anchor(path, src_start, src_end, zoom, true, cancel, progress)
}

fn track_face_anchor(
    path: &Path,
    src_start: f64,
    src_end: f64,
    zoom: f64,
    lock_eyes: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<TrackKey>, Halt> {
    let duration = (src_end - src_start).max(0.1);
    let faces = Faces::new().map_err(Halt::from)?;
    let (mut decoder, fps) = open_window(path, src_start, 256)?;
    let mut smoother = FaceSmoother::new();
    let mut keys = Vec::new();
    let target_y = if lock_eyes { 0.38 } else { 0.50 };
    let mut sx = 0.5f64;
    let mut sy = target_y;
    let alpha = 0.34f64;
    let step = if lock_eyes { 1.0 / 10.0 } else { 1.0 / 6.0 };
    let mut next_t = 0.0f64;
    let mut idx = 0u64;
    while let Some(frame) = decoder.next_frame().map_err(|e| Halt::from(e.to_string()))? {
        if cancel.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        let abs_t = decoder
            .position()
            .map_or(src_start + idx as f64 / fps, |r| r.as_f64());
        idx += 1;
        let t = (abs_t - src_start).max(0.0);
        if t > duration + 1e-3 {
            break;
        }
        if t + 1e-4 < next_t {
            continue;
        }
        let detected = faces.find(&frame).unwrap_or_default();
        let tracked = smoother.update(&detected);
        if let Some(face) = tracked.first() {
            let (ax, ay) = if lock_eyes {
                let ec = face.eye_center();
                (f64::from(ec.0), f64::from(ec.1))
            } else {
                (
                    f64::from(face.bounds[0] + face.bounds[2]) * 0.5,
                    f64::from(face.bounds[1] + face.bounds[3]) * 0.5,
                )
            };
            sx += (ax - sx) * alpha;
            sy += (ay - sy) * alpha;
        }
        let max_shift = (zoom - 1.0).max(0.0) * 0.5;
        let ox = ((0.5 - sx) * zoom).clamp(-max_shift, max_shift);
        let oy = ((target_y - sy) * zoom).clamp(-max_shift, max_shift);
        keys.push(TrackKey {
            at: t,
            offset_x: ox,
            offset_y: oy,
            scale: zoom,
            rotation_deg: 0.0,
        });
        next_t = t + step;
        progress((t / duration).clamp(0.0, 1.0) as f32);
    }
    Ok(keys)
}

/// Linear cubic Bézier interpolation for dense motion-tracking keyframes.
const LINEAR: Ease = Ease::Bezier {
    x1: 0.0,
    y1: 0.0,
    x2: 1.0,
    y2: 1.0,
};

/// Converts tracked motion samples into one undoable `Command::Batch` targeting `item`.
pub fn command(
    doc: &Model,
    item: ItemId,
    keys: &[TrackKey],
    include_scale: bool,
    include_rotation: bool,
) -> Option<Command> {
    if keys.is_empty() {
        return None;
    }
    let clip = doc.items.rows().get(item)?;
    let max_t = clip.len.get() as f64 / concat_doc::TICKS_PER_SECOND as f64;
    let mut commands = Vec::with_capacity(keys.len() * 4);
    for key in keys {
        let clamped_s = key.at.clamp(0.0, max_t.max(0.0));
        let at = Tick::from_display_seconds(clamped_s)?;
        commands.push(Command::SetClipKey {
            item,
            property: KeyProperty::OffsetX,
            at,
            value: key.offset_x,
            ease: LINEAR,
        });
        commands.push(Command::SetClipKey {
            item,
            property: KeyProperty::OffsetY,
            at,
            value: key.offset_y,
            ease: LINEAR,
        });
        if include_scale {
            commands.push(Command::SetClipKey {
                item,
                property: KeyProperty::Scale,
                at,
                value: key.scale,
                ease: LINEAR,
            });
        }
        if include_rotation {
            commands.push(Command::SetClipKey {
                item,
                property: KeyProperty::Rotation,
                at,
                value: key.rotation_deg,
                ease: LINEAR,
            });
        }
    }
    Some(Command::Batch { commands })
}
