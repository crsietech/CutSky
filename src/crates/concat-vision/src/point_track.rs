// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Point / patch motion tracking and camera motion tracking built on
//! [`crate::stabilize::track`] (pyramidal Lucas-Kanade optical flow + RANSAC
//! similarity fitting).

use concat_core::frame::Frame;

use crate::stabilize::fit::Similarity;
use crate::stabilize::track::{Gray, Measured, Tracker};

/// One sample of a tracked point in normalized frame coordinates (`0..=1`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointSample {
    /// Seconds from clip start.
    pub at: f64,
    /// Horizontal center (`0` left, `0.5` center, `1` right).
    pub x: f32,
    /// Vertical center (`0` top, `0.5` center, `1` bottom).
    pub y: f32,
    /// Tracking quality (`0..=1`).
    pub confidence: f32,
}

/// One sample of cumulative camera motion relative to the first frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraSample {
    /// Seconds from clip start.
    pub at: f64,
    /// Cumulative shift across (share of frame height).
    pub dx: f64,
    /// Cumulative shift down (share of frame height).
    pub dy: f64,
    /// Cumulative zoom multiplier (`1.0` unchanged).
    pub scale: f64,
    /// Cumulative rotation in degrees (clockwise).
    pub rotation_deg: f64,
}

/// Tracks a single image patch starting at normalized `(x0, y0)` across
/// frames using coarse-to-fine block SSD matching with subpixel refinement.
pub struct PointTracker {
    prev: Option<Gray>,
    x: f32,
    y: f32,
}

impl PointTracker {
    /// Starts tracking around normalized `(x0, y0)` in `0..=1`.
    pub fn new(x0: f32, y0: f32) -> PointTracker {
        PointTracker {
            prev: None,
            x: x0.clamp(0.05, 0.95),
            y: y0.clamp(0.05, 0.95),
        }
    }

    /// Feeds the next frame at `at` seconds and returns the updated point.
    pub fn push(&mut self, at: f64, frame: &Frame) -> PointSample {
        let gray = Gray::of_frame(frame);
        let (w, h) = (gray.width as f32, gray.height as f32);
        let Some(prev) = self.prev.replace(gray.clone()) else {
            return PointSample {
                at,
                x: self.x,
                y: self.y,
                confidence: 1.0,
            };
        };
        if w < 16.0 || h < 16.0 {
            return PointSample {
                at,
                x: self.x,
                y: self.y,
                confidence: 0.0,
            };
        }
        let px = self.x * w;
        let py = self.y * h;
        let patch_r = 7isize;
        let search_r = 16isize;

        let mut best_dx = 0isize;
        let mut best_dy = 0isize;
        // Zero motion wins ties on a flat patch, instead of drifting up-left.
        let mut best_ssd = patch_ssd(&prev, &gray, px, py, 0.0, 0.0, patch_r);
        let mut mean_ssd = 0.0f32;
        let mut tested = 0u32;

        // Coarse search (step 2) then local refine (step 1).
        for dy in (-search_r..=search_r).step_by(2) {
            for dx in (-search_r..=search_r).step_by(2) {
                let ssd = patch_ssd(&prev, &gray, px, py, dx as f32, dy as f32, patch_r);
                mean_ssd += ssd;
                tested += 1;
                if ssd < best_ssd {
                    best_ssd = ssd;
                    best_dx = dx;
                    best_dy = dy;
                }
            }
        }
        for dy in (best_dy - 2)..=(best_dy + 2) {
            for dx in (best_dx - 2)..=(best_dx + 2) {
                let ssd = patch_ssd(&prev, &gray, px, py, dx as f32, dy as f32, patch_r);
                if ssd < best_ssd {
                    best_ssd = ssd;
                    best_dx = dx;
                    best_dy = dy;
                }
            }
        }
        let avg = if tested > 0 { mean_ssd / tested as f32 } else { 1.0 };
        let conf = (1.0 - (best_ssd / avg.max(1.0))).clamp(0.0, 1.0);
        if conf > 0.15 {
            self.x = ((px + best_dx as f32) / w).clamp(0.02, 0.98);
            self.y = ((py + best_dy as f32) / h).clamp(0.02, 0.98);
        }
        PointSample {
            at,
            x: self.x,
            y: self.y,
            confidence: conf,
        }
    }
}

fn patch_ssd(a: &Gray, b: &Gray, cx: f32, cy: f32, dx: f32, dy: f32, r: isize) -> f32 {
    let mut sum = 0.0f32;
    for oy in -r..=r {
        for ox in -r..=r {
            let va = a.sample(cx + ox as f32, cy + oy as f32);
            let vb = b.sample(cx + dx + ox as f32, cy + dy + oy as f32);
            let d = va - vb;
            sum += d * d;
        }
    }
    sum
}

/// Measures cumulative camera motion across frames using the built-in
/// Shi-Tomasi + Lucas-Kanade + RANSAC similarity tracker.
pub struct CameraTracker {
    inner: Tracker,
    total: Similarity,
}

impl Default for CameraTracker {
    fn default() -> Self {
        CameraTracker::new()
    }
}

impl CameraTracker {
    /// Creates a new cumulative camera motion tracker starting at identity.
    pub fn new() -> CameraTracker {
        CameraTracker {
            inner: Tracker::new(),
            total: Similarity::IDENTITY,
        }
    }

    /// Feeds the next frame at `at` seconds and returns cumulative camera motion.
    pub fn push(&mut self, at: f64, frame: &Frame) -> CameraSample {
        let measured = self.inner.push(Gray::of_frame(frame));
        if let Measured::Moved(step) = measured
            && step.is_finite()
        {
            self.total = self.total.then(&step);
        }
        CameraSample {
            at,
            dx: self.total.tx,
            dy: self.total.ty,
            scale: self.total.scale().clamp(0.25, 4.0),
            rotation_deg: self.total.angle().to_degrees().clamp(-180.0, 180.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn textured_frame(w: u32, h: u32, sx: f32, sy: f32) -> Frame {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 - sx;
                let dy = y as f32 - sy;
                let d2 = dx * dx + dy * dy;
                let v = if d2 < 36.0 {
                    240u8
                } else {
                    (((x * 7 + y * 13) % 40) as u8) + 20
                };
                let i = ((y * w + x) * 4) as usize;
                pixels[i] = v;
                pixels[i + 1] = v;
                pixels[i + 2] = v;
                pixels[i + 3] = 255;
            }
        }
        Frame::from_rgba(w, h, pixels).expect("frame")
    }

    #[test]
    fn point_tracker_follows_moving_target() {
        let mut tr = PointTracker::new(0.4, 0.5);
        let f0 = textured_frame(120, 80, 48.0, 40.0);
        let f1 = textured_frame(120, 80, 56.0, 44.0);
        let _ = tr.push(0.0, &f0);
        let s1 = tr.push(0.1, &f1);
        assert!(s1.x > 0.44 && s1.x < 0.50, "expected x ~ 0.467, got {}", s1.x);
        assert!(s1.y > 0.52 && s1.y < 0.58, "expected y ~ 0.55, got {}", s1.y);
    }
}
