// SPDX-License-Identifier: AGPL-3.0-or-later
//! Clip-local exposure and independently tracked foreground regions.
use concat_core::{Frame, Halt, Rational};
use concat_media::{DecodeOptions, Decoder, FrameSource};
use concat_vision::{Mask, point_track::PointTracker};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[path = "backdrop_key.rs"]
mod backdrop_key;

#[path = "follow.rs"]
mod follow;
pub use follow::{Follow, render_follow};

/// A video operation applied to a processed copy.
pub enum Tool {
    /// Key the dominant smooth background inside the clip crop.
    Backdrop {
        /// Color distance control.
        tolerance: f32,
    },
    /// Smooth the clip's brightness over time.
    Exposure,
    /// Follow independent point-prompted SlimSAM regions.
    Smart {
        /// Objects to keep.
        points: Vec<(f32, f32)>,
        /// Objects to subtract.
        erase: Vec<(f32, f32)>,
        /// Write transparency instead of dimming.
        cut: bool,
    },
    /// Track color-connected regions independently.
    Subjects {
        /// Normalized points on the first frame.
        points: Vec<(f32, f32)>,
        /// Tracked color patches to subtract after foreground selection.
        erase: Vec<(f32, f32)>,
        /// True for transparent output, false for spotlight.
        cut: bool,
        /// Root mean square RGB distance allowed from each seed.
        tolerance: f32,
        /// Restrict each tracked region to a connected IS-Net foreground.
        ai: bool,
    },
}

/// Decode the frame used to mark objects.
pub fn preview(path: &Path, start: f64) -> Result<Frame, String> {
    let mut d = Decoder::open(
        path,
        &DecodeOptions::default()
            .in_software()
            .threaded(2)
            .starting_at(Rational::approximate(start).unwrap_or(Rational::ZERO)),
    )
    .map_err(|e| e.to_string())?;
    d.next_frame()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Cannot read the first frame".into())
}

type Crop = concat_doc::model::Crop;

pub(crate) fn crop_frame(frame: &Frame, crop: Crop) -> (Frame, u32, u32) {
    let (w, h) = (frame.width(), frame.height());
    let x = ((crop.left * w as f64).round() as u32).min(w - 1);
    let y = ((crop.top * h as f64).round() as u32).min(h - 1);
    let right = (((1.0 - crop.right) * w as f64).round() as u32).clamp(x + 1, w);
    let bottom = (((1.0 - crop.bottom) * h as f64).round() as u32).clamp(y + 1, h);
    let mut out = Frame::black(right - x, bottom - y);
    for (i, row) in out
        .pixels_mut()
        .chunks_exact_mut((right - x) as usize * 4)
        .enumerate()
    {
        let start = ((i + y as usize) * w as usize + x as usize) * 4;
        row.copy_from_slice(&frame.pixels()[start..start + row.len()]);
    }
    (out, x, y)
}

/// The picker and the rendered segmentation share the exact pixel rectangle.
pub fn cropped_preview(path: &Path, start: f64, crop: Option<Crop>) -> Result<Frame, String> {
    let frame = preview(path, start)?;
    Ok(if let Some(rect) = crop {
        crop_frame(&frame, rect).0
    } else {
        frame
    })
}

/// Process the requested source window with the clip renderer.
pub fn render(
    path: &Path,
    start: f64,
    duration: f64,
    target: &Path,
    tool: Tool,
) -> Result<PathBuf, Halt> {
    render_reporting(path, start, duration, target, tool, &mut |_| {})
}

/// Render with frame progress for the preview header.
pub fn render_reporting(
    path: &Path,
    start: f64,
    duration: f64,
    target: &Path,
    tool: Tool,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Halt> {
    render_cropped(path, start, duration, target, tool, None, progress)
}

/// Segment only visible pixels. Keep original source dimensions for the editor transform.
pub fn render_cropped(
    path: &Path,
    start: f64,
    duration: f64,
    target: &Path,
    tool: Tool,
    crop: Option<Crop>,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Halt> {
    let model = if matches!(&tool, Tool::Subjects { ai: true, .. }) {
        use concat_vision::{ModelId, Segmenter, models};
        let dirs = crate::AppDirs::locate().map_err(Halt::from)?;
        let path = models::model_file(&dirs.data, ModelId::Object);
        if !path.is_file() {
            return Err(Halt::from(
                "Install the Object model in Remove background or choose Color.",
            ));
        }
        Some(Segmenter::object(&path).map_err(Halt::from)?)
    } else {
        None
    };
    let mut smart = if matches!(&tool, Tool::Smart { .. }) {
        Some(Smart::new()?)
    } else {
        None
    };
    let mut gain = None;
    let mut tracks = match &tool {
        Tool::Exposure | Tool::Smart { .. } | Tool::Backdrop { .. } => vec![],
        Tool::Subjects { points, erase, .. } => points
            .iter()
            .map(|&(x, y)| Subject::new(x, y))
            .chain(erase.iter().map(|&(x, y)| Subject {
                erase: true,
                ..Subject::new(x, y)
            }))
            .collect(),
    };
    crate::face_filters::render_frames(
        path,
        start,
        duration,
        target,
        &AtomicBool::new(false),
        progress,
        false,
        |source, _| {
            let mut region = crop.map(|rect| crop_frame(source, rect));
            let frame = match region.as_mut() {
                Some((part, _, _)) => part,
                None => &mut *source,
            };
            match &tool {
                Tool::Smart { points, erase, cut } => {
                    smart.as_mut().unwrap().apply(frame, points, erase, *cut)?
                }
                Tool::Backdrop { tolerance } => {
                    let (w, h) = (frame.width() as usize, frame.height() as usize);
                    backdrop_key::key(frame.pixels_mut(), w, h, *tolerance);
                }
                Tool::Exposure => expose(frame, &mut gain),
                Tool::Subjects { cut, tolerance, .. } => {
                    let mask = model
                        .as_ref()
                        .map(|m| m.mask(frame))
                        .transpose()
                        .map_err(Halt::from)?;
                    isolate(frame, &mut tracks, *cut, *tolerance, mask.as_ref())?
                }
            }
            if let Some((part, x, y)) = region {
                let full = source.width() as usize;
                if matches!(
                    &tool,
                    Tool::Backdrop { .. }
                        | Tool::Smart { cut: true, .. }
                        | Tool::Subjects { cut: true, .. }
                ) {
                    source.pixels_mut().fill(0);
                }
                for (i, row) in part
                    .pixels()
                    .chunks_exact(part.width() as usize * 4)
                    .enumerate()
                {
                    let start = ((i + y as usize) * full + x as usize) * 4;
                    source.pixels_mut()[start..start + row.len()].copy_from_slice(row);
                }
            }
            Ok(())
        },
    )
}

// Trim shadows and highlights and smooth exposure changes over time.
pub fn exposure_stops(frame: &Frame) -> f32 {
    let mut hist = [0usize; 256];
    let mut count = 0;
    for p in frame.pixels().chunks_exact(4).step_by(13) {
        if p[3] == 0 {
            continue;
        }
        let y = (54 * p[0] as usize + 183 * p[1] as usize + 19 * p[2] as usize) >> 8;
        hist[y] += 1;
        count += 1;
    }
    if count == 0 {
        return 0.0;
    }
    let mut n = 0;
    let mut sum = 0;
    let mut used = 0;
    for (y, h) in hist.into_iter().enumerate() {
        let keep = (n + h)
            .min(count - count / 10)
            .saturating_sub(n.max(count / 10));
        n += h;
        sum += keep * y;
        used += keep;
    }
    let mean = sum as f32 / used.max(1) as f32;
    let target = if (104.0..=142.0).contains(&mean) {
        1.0
    } else {
        (122.0 / mean.max(1.0)).clamp(0.65, 2.2)
    };
    target.log2()
}

fn expose(frame: &mut Frame, previous: &mut Option<f32>) {
    let target = exposure_stops(frame).exp2();
    let gain = previous.map_or(target, |old| old + 0.08 * (target - old));
    *previous = Some(gain);
    let lut: [u8; 256] = std::array::from_fn(|i| {
        let v = i as f32;
        (v * gain / (1.0 + (gain - 1.0) * v / 255.0))
            .round()
            .clamp(0.0, 255.0) as u8
    });
    for p in frame.pixels_mut().chunks_exact_mut(4) {
        for c in &mut p[..3] {
            *c = lut[*c as usize];
        }
    }
}

struct Subject {
    erase: bool,
    point: PointTracker,
    color: Option<[u8; 4]>,
    acquired: bool,
}
impl Subject {
    fn new(x: f32, y: f32) -> Self {
        Self {
            point: PointTracker::new(x, y),
            erase: false,
            color: None,
            acquired: false,
        }
    }
}

fn isolate(
    frame: &mut Frame,
    tracks: &mut [Subject],
    cut: bool,
    tolerance: f32,
    foreground: Option<&Mask>,
) -> Result<(), Halt> {
    let (fw, fh) = (frame.width(), frame.height());
    let step = fw.max(fh).div_ceil(640).max(1);
    let (w, h) = (fw.div_ceil(step), fh.div_ceil(step));
    let mut small = Frame::black(w, h);
    for y in 0..h {
        for x in 0..w {
            small.set_pixel(x, y, frame.pixel(x * step, y * step).unwrap());
        }
    }
    if tracks.is_empty() {
        return Err(Halt::from("Mark an object first."));
    }
    let erase_only = tracks.iter().all(|t| t.erase);
    let mut mask = Mask::filled(w, h, if erase_only { 255 } else { 0 });
    let limit = tolerance.clamp(5.0, 100.0).powi(2) * 3.0;
    for track in tracks {
        let pt = track.point.push(0.0, &small);
        let x = ((pt.x * w as f32) as u32).min(w - 1);
        let y = ((pt.y * h as f32) as u32).min(h - 1);
        // A subtraction follows only the connected color under its marker.
        // An AI miss on a keep point also falls back to the selected color.
        let foreground = foreground.filter(|m| {
            !track.erase
                && m.sample((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32) >= 0.32
        });
        let seed = *track
            .color
            .get_or_insert_with(|| small.pixel(x, y).unwrap());
        let alpha = |x: u32, y: u32| {
            foreground.map_or(1.0, |m| {
                m.sample((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32)
            })
        };
        let matches = |x, y| {
            if foreground.is_some() {
                return alpha(x, y) >= 0.32;
            }
            let pixel = small.pixel(x, y).unwrap();
            (0..3)
                .map(|i| (pixel[i] as f32 - seed[i] as f32).powi(2))
                .sum::<f32>()
                <= limit
        };
        // Reacquire a moving flat-colour centre near the patch prediction.
        let mut start = None;
        let mut best = u32::MAX;
        for j in y.saturating_sub(18)..=(y + 18).min(h - 1) {
            for i in x.saturating_sub(18)..=(x + 18).min(w - 1) {
                let dist = i.abs_diff(x).pow(2) + j.abs_diff(y).pow(2);
                if dist < best && matches(i, j) {
                    best = dist;
                    start = Some((i, j));
                }
            }
        }
        let Some(pos) = start else {
            if !track.acquired {
                return Err(Halt::from(
                    "Object not found at a marker. Click farther inside or use Color.",
                ));
            }
            continue;
        };
        track.acquired = true;
        let mut todo = vec![pos];
        let mut seen = vec![false; (w * h) as usize];
        let (mut sx, mut sy, mut n) = (0u64, 0u64, 0u64);
        while let Some((i, j)) = todo.pop() {
            if i >= w || j >= h {
                continue;
            }
            let idx = (j * w + i) as usize;
            if std::mem::replace(&mut seen[idx], true) || !matches(i, j) {
                continue;
            }
            mask.bytes_mut()[idx] = if track.erase {
                0
            } else {
                (255.0 * alpha(i, j)).round() as u8
            };
            sx += i as u64;
            sy += j as u64;
            n += 1;
            todo.extend([
                (i.wrapping_sub(1), j),
                (i + 1, j),
                (i, j.wrapping_sub(1)),
                (i, j + 1),
            ]);
        }
        if n > 0 {
            let (cx, cy) = ((sx / n) as u32, (sy / n) as u32);
            if seen[(cy * w + cx) as usize] && matches(cx, cy) {
                track.point = PointTracker::new(cx as f32 / w as f32, cy as f32 / h as f32);
                track.point.push(0.0, &small);
            }
        }
    }
    if mask.bytes().iter().all(|&a| a == 255) && !erase_only {
        return Err(Halt::from(
            "The whole frame was selected. Lower tolerance or mark the background with Remove.",
        ));
    }
    if mask.is_blank() {
        return Err(Halt::from(
            "Tracking lost. Pick a distinct color or raise the tolerance.",
        ));
    }
    apply_mask(frame, &mask.blurred(0.9), cut);
    Ok(())
}

fn apply_mask(frame: &mut Frame, mask: &Mask, cut: bool) {
    let (fw, fh) = (frame.width(), frame.height());
    for (idx, p) in frame.pixels_mut().chunks_exact_mut(4).enumerate() {
        let a = mask.sample(
            ((idx as u32 % fw) as f32 + 0.5) / fw as f32,
            ((idx as u32 / fw) as f32 + 0.5) / fh as f32,
        );
        if cut {
            p[3] = (p[3] as f32 * a).round() as u8;
        } else {
            for c in &mut p[..3] {
                *c = (*c as f32 * (0.3 + 0.7 * a)).round() as u8;
            }
        }
    }
}

struct Region {
    mask: Mask,
    erase: bool,
    missed: u8,
}

struct Smart {
    brush: concat_vision::Brush,
    regions: Vec<Region>,
    previous: Option<Vec<[u8; 3]>>,
    index: usize,
}

impl Smart {
    fn new() -> Result<Self, Halt> {
        use concat_vision::{ModelId, models};
        let dirs = crate::AppDirs::locate().map_err(Halt::from)?;
        let file = |id| models::model_file(&dirs.data, id);
        let enc = file(ModelId::BrushEncoder);
        let dec = file(ModelId::BrushDecoder);
        if !enc.is_file() || !dec.is_file() {
            return Err(Halt::from(
                "Install the Smart Brush models in Remove background or choose Color.",
            ));
        }
        Ok(Self {
            brush: concat_vision::Brush::load(&enc, &dec).map_err(Halt::from)?,
            regions: vec![],
            previous: None,
            index: 0,
        })
    }
    fn apply(
        &mut self,
        frame: &mut Frame,
        points: &[(f32, f32)],
        erase: &[(f32, f32)],
        cut: bool,
    ) -> Result<(), Halt> {
        let refresh = self.index % 6 == 0;
        let embedding = if refresh {
            Some(self.brush.embed(frame).map_err(Halt::from)?)
        } else {
            None
        };
        if self.index == 0 {
            for (&(x, y), remove) in points
                .iter()
                .map(|p| (p, false))
                .chain(erase.iter().map(|p| (p, true)))
            {
                let mask = self
                    .brush
                    .region(embedding.as_ref().unwrap(), &[[x.into(), y.into()]])
                    .map_err(Halt::from)?;
                let size = mask.bytes().iter().filter(|&&v| v >= 128).count();
                if size < 8 || size * 100 > mask.bytes().len() * 97 || mask.sample(x, y) < 0.3 {
                    return Err(Halt::from(
                        "Selection unclear. Click inside the object or try Color.",
                    ));
                }
                self.regions.push(Region {
                    mask,
                    erase: remove,
                    missed: 0,
                });
            }
        }
        let Some(first) = self.regions.first() else {
            return Err(Halt::from("Mark an object first."));
        };
        let (w, h) = (first.mask.width(), first.mask.height());
        let mut rgb = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let p = frame
                    .pixel(x * frame.width() / w, y * frame.height() / h)
                    .unwrap();
                rgb.push([p[0], p[1], p[2]]);
            }
        }
        let mut result = Mask::filled(w, h, if points.is_empty() { 255 } else { 0 });
        for region in &mut self.regions {
            if let Some(prev) = &self.previous {
                translate_region(&mut region.mask, prev, &rgb);
                if let Some(e) = &embedding {
                    if let Some(updated) = self.brush.track(e, &region.mask).map_err(Halt::from)? {
                        region.mask = updated;
                        region.missed = 0;
                    } else {
                        region.missed += 1;
                        if region.missed >= 3 {
                            return Err(Halt::from(
                                "Object left the frame or changed. Split near the change and mark it again.",
                            ));
                        }
                    }
                }
            }
            for (a, &b) in result.bytes_mut().iter_mut().zip(region.mask.bytes()) {
                *a = if region.erase {
                    (*a).min(255 - b)
                } else {
                    (*a).max(b)
                };
            }
        }
        if result.is_blank() {
            return Err(Halt::from(
                "Nothing left after removal. Check the red points.",
            ));
        }
        self.index += 1;
        self.previous = Some(rgb);
        apply_mask(frame, &result.blurred(0.55), cut);
        Ok(())
    }
}

// Estimate translation over the whole selected silhouette. Flat centers
// alone carry little motion information, so include the boundary.
fn translate_region(mask: &mut Mask, old: &[[u8; 3]], new: &[[u8; 3]]) {
    let (w, h) = (mask.width() as i32, mask.height() as i32);
    let samples: Vec<_> = mask
        .bytes()
        .iter()
        .enumerate()
        .filter_map(|(i, &a)| (a >= 128).then_some(i))
        .collect();
    if samples.is_empty() {
        return;
    }
    let stride = samples.len().div_ceil(180);
    let score = |dx: i32, dy: i32| {
        let mut err = 0u32;
        for &i in samples.iter().step_by(stride) {
            let x = i as i32 % w + dx;
            let y = i as i32 / w + dy;
            if x < 0 || y < 0 || x >= w || y >= h {
                err += 300;
                continue;
            }
            let p = new[(y * w + x) as usize];
            for k in 0..3 {
                err += old[i][k].abs_diff(p[k]) as u32;
            }
        }
        err + 2 * (dx.unsigned_abs() + dy.unsigned_abs())
    };
    let mut best = (score(0, 0), 0, 0);
    for step in [4, 1] {
        let (_, cx, cy) = best;
        let r = if step == 4 { 20 } else { 3 };
        for dy in (cy - r..=cy + r).step_by(step) {
            for dx in (cx - r..=cx + r).step_by(step) {
                let cost = score(dx, dy);
                if cost < best.0 {
                    best = (cost, dx, dy);
                }
            }
        }
    }
    let (_, dx, dy) = best;
    if dx == 0 && dy == 0 {
        return;
    }
    let before = mask.clone();
    for (i, v) in mask.bytes_mut().iter_mut().enumerate() {
        let x = i as i32 % w - dx;
        let y = i as i32 / w - dy;
        *v = if x >= 0 && y >= 0 && x < w && y < h {
            before.bytes()[(y * w + x) as usize]
        } else {
            0
        };
    }
}

/// Check the exact first-frame selection against a contrasting checkerboard.
pub fn selection_preview(
    path: &Path,
    start: f64,
    points: &[(f32, f32)],
    erase: &[(f32, f32)],
    crop: Option<Crop>,
) -> Result<Frame, Halt> {
    let mut frame = cropped_preview(path, start, crop).map_err(Halt::from)?;
    Smart::new()?.apply(&mut frame, points, erase, true)?;
    let w = frame.width() as usize;
    for (i, p) in frame.pixels_mut().chunks_exact_mut(4).enumerate() {
        let bg = if (i % w / 24 + i / w / 24) % 2 == 0 {
            50u32
        } else {
            95
        };
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + bg * (255 - a)) / 255) as u8;
        }
        p[3] = 255;
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exposure_preserves_alpha() {
        for v in [45, 120, 200] {
            let mut f = Frame::black(32, 32);
            f.fill([v, v, v, 177]);
            expose(&mut f, &mut None);
            let p = f.pixel(0, 0).unwrap();
            assert_eq!(p[3], 177);
            assert_eq!(p[0].cmp(&v), 120u8.cmp(&v));
        }
    }
    #[test]
    fn connected_mask_only_keeps_marked_component() {
        let mut f = Frame::black(100, 50);
        let mut mask = Mask::filled(100, 50, 0);
        for y in 10..40 {
            for x in 10..40 {
                mask.bytes_mut()[y * 100 + x] = 255;
                mask.bytes_mut()[y * 100 + x + 50] = 255;
            }
        }
        isolate(
            &mut f,
            &mut [Subject::new(0.25, 0.5)],
            true,
            36.0,
            Some(&mask),
        )
        .unwrap();
        assert_eq!(f.pixel(25, 25).unwrap()[3], 255);
        assert_eq!(f.pixel(75, 25).unwrap()[3], 0);
    }
    #[test]
    fn two_moving_regions() {
        let mut t = [Subject::new(0.2, 0.5), Subject::new(0.8, 0.5)];
        for i in 0..8 {
            let mut f = Frame::black(120, 60);
            for y in 20..40 {
                for x in 14..34 {
                    f.set_pixel(x + i * 3, y, [255, 0, 0, 255]);
                    f.set_pixel(x + 72 - i * 3, y, [0, 255, 0, 255]);
                }
            }
            isolate(&mut f, &mut t, true, 35.0, None).unwrap();
            for x in [24 + i * 3, 96 - i * 3] {
                assert_eq!(f.pixel(x, 30).unwrap()[3], 255);
            }
            assert_eq!(f.pixel(60, 30).unwrap()[3], 0);
        }
    }
}

#[test]
#[ignore = "requires a test directory with a two-color input.mp4"]
fn render_window_with_audio() {
    let dir = PathBuf::from(std::env::var_os("CONCAT_OBJECT_TEST").unwrap());
    let input = dir.join("input.mp4");
    let first = preview(&input, 0.2).unwrap();
    assert_eq!(first.width(), 320);
    for (name, tool) in [
        ("light.mp4", Tool::Exposure),
        (
            "spot.mp4",
            Tool::Subjects {
                erase: vec![],
                points: vec![(0.25, 0.5), (0.75, 0.5)],
                cut: false,
                tolerance: 36.0,
                ai: false,
            },
        ),
        (
            "cut.mov",
            Tool::Subjects {
                erase: vec![],
                points: vec![(0.25, 0.5), (0.75, 0.5)],
                cut: true,
                tolerance: 36.0,
                ai: false,
            },
        ),
    ] {
        let output = render(&input, 0.2, 0.5, &dir.join(name), tool).unwrap();
        assert!(concat_media::probe(&output).unwrap().audio.is_some());
        let decoded = preview(&output, 0.1).unwrap();
        if name == "cut.mov" {
            assert!(decoded.pixel(160, 90).unwrap()[3] < 10);
            for x in [80, 240] {
                assert!(decoded.pixel(x, 90).unwrap()[3] > 245);
            }
        }
    }
}

#[test]
#[ignore = "requires installed IS-Net and the two-color test video"]
fn object_tools_installed_model() {
    let dir = PathBuf::from(std::env::var_os("CONCAT_OBJECT_TEST").unwrap());
    let video = dir.join("input.mp4");
    let first = preview(&video, 0.0).unwrap();
    let file = concat_vision::models::model_file(
        &crate::AppDirs::locate().unwrap().data,
        concat_vision::ModelId::Object,
    );
    let mask = concat_vision::Segmenter::object(&file)
        .unwrap()
        .mask(&first)
        .unwrap();
    let i = mask
        .bytes()
        .iter()
        .enumerate()
        .max_by_key(|(_, v)| *v)
        .unwrap()
        .0 as u32;
    let point = (
        (i % mask.width()) as f32 / mask.width() as f32,
        (i / mask.width()) as f32 / mask.height() as f32,
    );
    let out = render(
        &video,
        0.0,
        0.12,
        &dir.join("ai.mov"),
        Tool::Subjects {
            erase: vec![],
            points: vec![point],
            cut: true,
            tolerance: 36.0,
            ai: true,
        },
    )
    .unwrap();
    let decoded = preview(&out, 0.0).unwrap();
    assert!(decoded.pixels().chunks_exact(4).any(|p| p[3] < 10));
    assert!(decoded.pixels().chunks_exact(4).any(|p| p[3] > 200));
}
