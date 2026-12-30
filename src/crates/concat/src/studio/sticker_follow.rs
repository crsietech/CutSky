// SPDX-License-Identifier: AGPL-3.0-or-later
//! Subject positions for sticker attachment, independent of camera zoom limits.
use concat_core::{Halt, Rational};
use concat_footage::tracking::TrackKey;
use concat_media::{DecodeOptions, Decoder, FrameSource};
use concat_vision::faces::{FaceSmoother, Faces};
use std::path::Path;

pub(super) fn face_keys(
    path: &Path,
    start: f64,
    end: f64,
    target: i32,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<TrackKey>, Halt> {
    let mut decoder = Decoder::open(
        path,
        &DecodeOptions::default()
            .in_software()
            .threaded(2)
            .scaled_to(480, 480)
            .starting_at(Rational::approximate(start).unwrap_or(Rational::ZERO)),
    )
    .map_err(|e| Halt::from(e.to_string()))?;
    let detector = Faces::new().map_err(Halt::from)?;
    let mut smoother = FaceSmoother::new();
    let mut reference = None;
    let mut keys = vec![];
    let mut next = 0.0;
    let mut previous: Option<(f32, f32)> = None;
    let mut frame_number = 0;
    let fps = concat_media::probe(path)
        .ok()
        .and_then(|p| p.video)
        .map_or(30., |v| v.frame_rate.fps().as_f64().max(1.));
    while let Some(frame) = decoder
        .next_frame()
        .map_err(|e| Halt::from(e.to_string()))?
    {
        let at = decoder
            .position()
            .map_or(frame_number as f64 / fps, |p| (p.as_f64() - start).max(0.));
        frame_number += 1;
        if at >= end - start {
            break;
        }
        if at + 1e-6 < next {
            continue;
        }
        next = at + 1. / 12.;
        progress((at / (end - start)).clamp(0., 1.) as f32);
        let found = detector.find(&frame).map_err(Halt::from)?;
        let tracked = smoother.update(&found);
        let score = |face: &concat_vision::faces::Face| {
            let (x, y) = face.eye_center();
            previous.map_or(-face.eye_distance(), |(a, b)| (x - a).hypot(y - b))
        };
        let Some(face) = tracked
            .iter()
            .filter(|f| score(f) < 0.3)
            .min_by(|a, b| score(a).total_cmp(&score(b)))
        else {
            continue;
        };
        previous = Some(face.eye_center());
        let [l, t, r, b] = face.bounds;
        let (x, y) = match target {
            1 => face.eye_center(),
            2 => ((l + r) * 0.5, t - (b - t) * 0.12),
            _ => ((l + r) * 0.5, (t + b) * 0.5),
        };
        let dist = face.eye_distance().max(0.001);
        let baseline = *reference.get_or_insert(dist);
        let dx = face.left_eye.0 - face.right_eye.0;
        let dy = face.left_eye.1 - face.right_eye.1;
        keys.push(TrackKey {
            at,
            offset_x: f64::from(x) - 0.5,
            offset_y: f64::from(y) - 0.5,
            scale: f64::from(dist / baseline),
            rotation_deg: f64::from((dy * dx.signum()).atan2(dx.abs()).to_degrees()),
        });
    }
    if keys.is_empty() {
        return Err(Halt::from(
            "No face found under this sticker. Original placement kept.",
        ));
    }
    Ok(keys)
}
