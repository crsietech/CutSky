// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Advanced Face Reshaping & Virtual Makeup Studio layered cleanly on top of
//! the existing BlazeFace detector, `FaceSmoother`, `EyeGazeSmoother`, and
//! `face_filters::render_pipeline`.
//!
//! All existing skin retouch & optical-geometry eye-contact routines remain
//! untouched. When `FaceReshape` and `FaceMakeup` are at their neutral
//! defaults (`0.0`), frames pass through **bit-for-bit unchanged**.
//!
//! Warping operates in square pixel coordinates with smoothstep radial
//! falloffs capped inside the face envelope so backgrounds never distort and
//! low-confidence detections (`face.sure < MIN_CONFIDENCE`) fall back safely.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use concat_core::{Frame, Halt};
use concat_vision::faces::Face;

use crate::face_filters::{
    EyeGazeSmoother, SkinRetouch, apply_retouch_inner, face_skin_oval, feature_protect_mask,
    render_pipeline, sample_bilinear, skin_box_bounds,
};

/// Minimum BlazeFace confidence required to apply reshape or makeup.
pub const MIN_CONFIDENCE: f32 = 0.55;

/// Localized BlazeFace-anchored face reshaping controls (`-1.0..=1.0`,
/// neutral default `0.0`). Every control is strictly Jacobian-safe and
/// feathered to zero inside the face boundary so backgrounds stay untouched.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FaceReshape {
    /// Cheek/side inward slimming (`0..=1` positive narrows).
    pub slim: f32,
    /// Overall horizontal face width (`-1` narrower, `+1` wider).
    pub face_width: f32,
    /// Overall vertical face length (`-1` shorter, `+1` longer).
    pub face_length: f32,
    /// Lower jaw taper inward (`0..=1` defines V-line jaw).
    pub jawline: f32,
    /// Vertical chin adjustment (`-1` tucked, `+1` elongated).
    pub chin_length: f32,
    /// Horizontal chin width (`-1` narrower, `+1` wider).
    pub chin_width: f32,
    /// Outer cheekbone lift/sculpt (`-1..=1`).
    pub cheekbone: f32,
    /// Soft mid-cheek fullness (`-1..=1`).
    pub cheek_fullness: f32,
    /// Forehead vertical height adjustment (`-1..=1`).
    pub forehead: f32,
    /// Nose wing width (`-1` slimmer, `+1` wider).
    pub nose_width: f32,
    /// Nose bridge narrowing between eyes (`-1` slimmer, `+1` wider).
    pub nose_bridge: f32,
    /// Nose tip vertical lift (`-1` lowered, `+1` lifted).
    pub nose_tip: f32,
    /// Eye size radial scale (`-1` smaller, `+1` larger).
    pub eye_size: f32,
    /// Horizontal eye spacing (`-1` closer, `+1` wider).
    pub eye_spacing: f32,
    /// Vertical eyebrow position (`-1` lower, `+1` higher).
    pub eyebrow_pos: f32,
    /// Radial lip fullness (`-1` thinner, `+1` fuller).
    pub lip_fullness: f32,
    /// Horizontal mouth width (`-1` narrower, `+1` wider).
    pub mouth_width: f32,
    /// Gentle midline facial symmetry balancing (`0..=1`).
    pub symmetry: f32,
}

impl FaceReshape {
    /// Returns `true` when every reshape control is neutral (`<= 0.004`).
    pub fn is_empty(&self) -> bool {
        let vals = [
            self.slim,
            self.face_width,
            self.face_length,
            self.jawline,
            self.chin_length,
            self.chin_width,
            self.cheekbone,
            self.cheek_fullness,
            self.forehead,
            self.nose_width,
            self.nose_bridge,
            self.nose_tip,
            self.eye_size,
            self.eye_spacing,
            self.eyebrow_pos,
            self.lip_fullness,
            self.mouth_width,
            self.symmetry,
        ];
        vals.iter().all(|v| v.abs() <= 0.004)
    }

    /// Clamps every finite value to `-1.0..=1.0` (NaN/inf become `0.0`).
    pub fn clamped(self) -> Self {
        let c = |v: f32| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
        let p = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        Self {
            slim: p(self.slim),
            face_width: c(self.face_width),
            face_length: c(self.face_length),
            jawline: p(self.jawline),
            chin_length: c(self.chin_length),
            chin_width: c(self.chin_width),
            cheekbone: c(self.cheekbone),
            cheek_fullness: c(self.cheek_fullness),
            forehead: c(self.forehead),
            nose_width: c(self.nose_width),
            nose_bridge: c(self.nose_bridge),
            nose_tip: c(self.nose_tip),
            eye_size: c(self.eye_size),
            eye_spacing: c(self.eye_spacing),
            eyebrow_pos: c(self.eyebrow_pos),
            lip_fullness: c(self.lip_fullness),
            mouth_width: c(self.mouth_width),
            symmetry: p(self.symmetry),
        }
    }
}

/// Virtual makeup presets (separate from existing `RetouchPreset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MakeupPreset {
    /// Sheer natural lip, hint of blush, subtle brow tidy.
    Natural,
    /// Balanced camera-ready foundation, soft contour, defined brows & lash.
    Professional,
    /// Rosy blush, glossy berry lip, warm eyeshadow, crisp highlighter.
    SoftGlam,
    /// Subtle sculpted contour, muted matte lip, defined lash line.
    Cinematic,
}

/// Virtual Makeup controls preserving underlying skin texture, lighting, and
/// natural facial motion. Opacity/intensity sliders span `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceMakeup {
    /// Lipstick opacity (`0..=1`).
    pub lipstick: f32,
    /// Lipstick RGB tint (`0..=1`).
    pub lipstick_color: [f32; 3],
    /// Lower-lip gloss specular highlight (`0..=1`).
    pub lip_gloss: f32,
    /// Cheek blush opacity (`0..=1`).
    pub blush: f32,
    /// Blush RGB tint (`0..=1`).
    pub blush_color: [f32; 3],
    /// Sheer foundation tone-evening wash (`0..=1`).
    pub foundation: f32,
    /// Sculpted cheek/jaw/nose contour shadows (`0..=1`).
    pub contour: f32,
    /// Soft cheekbone/nose-bridge highlighter (`0..=1`).
    pub highlighter: f32,
    /// Upper-eyelid eyeliner darkening (`0..=1`).
    pub eyeliner: f32,
    /// Upper-lid eyeshadow tint (`0..=1`).
    pub eyeshadow: f32,
    /// Eyeshadow RGB tint (`0..=1`).
    pub eyeshadow_color: [f32; 3],
    /// Eyebrow fill/definition (`0..=1`).
    pub eyebrow: f32,
    /// Upper lash-line contrast boost (`0..=1`).
    pub eyelash: f32,
}

impl Default for FaceMakeup {
    fn default() -> Self {
        Self {
            lipstick: 0.0,
            lipstick_color: [0.76, 0.24, 0.28],
            lip_gloss: 0.0,
            blush: 0.0,
            blush_color: [0.85, 0.38, 0.42],
            foundation: 0.0,
            contour: 0.0,
            highlighter: 0.0,
            eyeliner: 0.0,
            eyeshadow: 0.0,
            eyeshadow_color: [0.58, 0.38, 0.34],
            eyebrow: 0.0,
            eyelash: 0.0,
        }
    }
}

impl FaceMakeup {
    /// Builds a realistic preset tuning from `preset`.
    pub fn from_preset(preset: MakeupPreset) -> Self {
        match preset {
            MakeupPreset::Natural => Self {
                lipstick: 0.22,
                lipstick_color: [0.78, 0.34, 0.34],
                lip_gloss: 0.20,
                blush: 0.18,
                blush_color: [0.88, 0.46, 0.46],
                foundation: 0.15,
                eyebrow: 0.20,
                eyelash: 0.15,
                ..Self::default()
            },
            MakeupPreset::Professional => Self {
                lipstick: 0.35,
                lipstick_color: [0.74, 0.28, 0.30],
                lip_gloss: 0.22,
                blush: 0.24,
                blush_color: [0.85, 0.42, 0.42],
                foundation: 0.32,
                contour: 0.26,
                highlighter: 0.22,
                eyeliner: 0.30,
                eyeshadow: 0.18,
                eyeshadow_color: [0.55, 0.40, 0.34],
                eyebrow: 0.35,
                eyelash: 0.32,
            },
            MakeupPreset::SoftGlam => Self {
                lipstick: 0.52,
                lipstick_color: [0.78, 0.22, 0.32],
                lip_gloss: 0.48,
                blush: 0.38,
                blush_color: [0.90, 0.38, 0.48],
                foundation: 0.36,
                contour: 0.34,
                highlighter: 0.45,
                eyeliner: 0.45,
                eyeshadow: 0.42,
                eyeshadow_color: [0.72, 0.44, 0.48],
                eyebrow: 0.42,
                eyelash: 0.45,
            },
            MakeupPreset::Cinematic => Self {
                lipstick: 0.28,
                lipstick_color: [0.64, 0.26, 0.24],
                lip_gloss: 0.10,
                blush: 0.16,
                blush_color: [0.76, 0.38, 0.34],
                foundation: 0.20,
                contour: 0.42,
                highlighter: 0.28,
                eyeliner: 0.36,
                eyeshadow: 0.26,
                eyeshadow_color: [0.42, 0.32, 0.28],
                eyebrow: 0.38,
                eyelash: 0.30,
            },
        }
    }

    /// Returns `true` when every makeup slider is off (`<= 0.004`).
    pub fn is_empty(&self) -> bool {
        self.lipstick <= 0.004
            && self.lip_gloss <= 0.004
            && self.blush <= 0.004
            && self.foundation <= 0.004
            && self.contour <= 0.004
            && self.highlighter <= 0.004
            && self.eyeliner <= 0.004
            && self.eyeshadow <= 0.004
            && self.eyebrow <= 0.004
            && self.eyelash <= 0.004
    }

    /// Clamps every slider and color safely into `0.0..=1.0`.
    pub fn clamped(self) -> Self {
        let p = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let col = |c: [f32; 3]| [p(c[0]), p(c[1]), p(c[2])];
        Self {
            lipstick: p(self.lipstick),
            lipstick_color: col(self.lipstick_color),
            lip_gloss: p(self.lip_gloss),
            blush: p(self.blush),
            blush_color: col(self.blush_color),
            foundation: p(self.foundation),
            contour: p(self.contour),
            highlighter: p(self.highlighter),
            eyeliner: p(self.eyeliner),
            eyeshadow: p(self.eyeshadow),
            eyeshadow_color: col(self.eyeshadow_color),
            eyebrow: p(self.eyebrow),
            eyelash: p(self.eyelash),
        }
    }
}

/// Applies Skin Retouch (existing unchanged pass), Virtual Makeup, and Face
/// Reshape onto `frame` for either all confident faces (`None`) or one
/// selected face (`Some(index)`). Zero-intensity inputs leave the frame
/// **bit-for-bit untouched**.
pub fn apply_beauty_pass(
    frame: &mut Frame,
    faces: &[Face],
    retouch: SkinRetouch,
    reshape: FaceReshape,
    makeup: FaceMakeup,
    face_index: Option<usize>,
) {
    let selected: Vec<Face> = match face_index {
        Some(idx) => faces.get(idx).copied().into_iter().collect(),
        None => faces.to_vec(),
    };
    let confident: Vec<Face> = selected
        .into_iter()
        .filter(|f| f.sure >= MIN_CONFIDENCE)
        .collect();
    if confident.is_empty() {
        return;
    }
    let retouch = retouch.clamped();
    let makeup = makeup.clamped();
    let reshape = reshape.clamped();
    if !retouch.is_empty() {
        apply_retouch_inner(frame, &confident, retouch, None);
    }
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    if w == 0 || h == 0 {
        return;
    }
    if !makeup.is_empty() {
        apply_makeup(frame.pixels_mut(), w, h, &confident, makeup);
    }
    if !reshape.is_empty() {
        apply_reshape(frame.pixels_mut(), w, h, &confident, reshape);
    }
}

/// Renders Skin Retouch + Virtual Makeup + Face Reshape (with optional
/// per-face selection and temporal smoothing) through the existing cache MP4
/// pipeline.
#[allow(clippy::too_many_arguments)]
pub fn render_beauty_studio(
    media_path: &Path,
    start: f64,
    duration: f64,
    retouch: SkinRetouch,
    reshape: FaceReshape,
    makeup: FaceMakeup,
    face_index: Option<usize>,
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Halt> {
    let retouch = retouch.clamped();
    let reshape = reshape.clamped();
    let makeup = makeup.clamped();
    let mut gaze = EyeGazeSmoother::default();
    let mut applied=false;
    let result=render_pipeline(media_path, start, duration, target, cancel, progress, |frame, faces| {
        let selected: Vec<Face> = match face_index {
            Some(idx) => faces.get(idx).copied().into_iter().collect(),
            None => faces.to_vec(),
        };
        let confident: Vec<Face> = selected
            .into_iter()
            .filter(|f| f.sure >= MIN_CONFIDENCE)
            .collect();
        if confident.is_empty() {
            return;
        }
        applied=true;
        if !retouch.is_empty() {
            apply_retouch_inner(frame, &confident, retouch, Some(&mut gaze));
        }
        let (w, h) = (frame.width() as usize, frame.height() as usize);
        if !makeup.is_empty() {
            apply_makeup(frame.pixels_mut(), w, h, &confident, makeup);
        }
        if !reshape.is_empty() {
            apply_reshape(frame.pixels_mut(), w, h, &confident, reshape);
        }
    })?;
    if !applied {
        let _=std::fs::remove_file(&result);
        return Err(Halt::from("The selected face was not detected. Try All faces."));
    }
    Ok(result)
}

/// Applies subtle texture-preserving virtual makeup anchored to BlazeFace
/// landmarks. Never alters pixels outside each face's feathered bounds.
pub(crate) fn apply_makeup(
    px: &mut [u8],
    w: usize,
    h: usize,
    faces: &[Face],
    m: FaceMakeup,
) {
    let wf = w as f32;
    let hf = h as f32;
    for face in faces {
        let b = face.bounds;
        let fw = (b[2] - b[0]).max(0.02);
        let fh = (b[3] - b[1]).max(0.02);
        let (x0, y0, x1, y1) = skin_box_bounds(b, w, h);
        let mid_x = (face.right_eye.0 + face.left_eye.0) * 0.5;
        let eye_dist = face.eye_distance().max(fw * 0.34);

        let cheek_y = face.nose.1 + fh * 0.02;
        let cheeks = [
            (face.nose.0 - fw * 0.25, cheek_y),
            (face.nose.0 + fw * 0.25, cheek_y),
        ];
        let brow_y_off = fh * 0.095;
        let shadow_y_off = fh * 0.048;
        let liner_y_off = fh * 0.022;

        // Average skin chromaticity for natural sheer foundation.
        let mut avg_skin = [0.0f32; 3];
        if m.foundation > 0.004 {
            let mut n = 0.0f32;
            for y in (y0..y1).step_by(3) {
                let yf = y as f32 / hf;
                for x in (x0..x1).step_by(3) {
                    let xf = x as f32 / wf;
                    if face_skin_oval(xf, yf, b) > 0.45 && feature_protect_mask(xf, yf, face) < 0.2 {
                        let i = (y * w + x) * 4;
                        let r = px[i] as f32 / 255.0;
                        let g = px[i + 1] as f32 / 255.0;
                        let bl = px[i + 2] as f32 / 255.0;
                        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * bl;
                        if luma > 0.16 && luma < 0.90 && r >= g {
                            avg_skin[0] += r / luma;
                            avg_skin[1] += g / luma;
                            avg_skin[2] += bl / luma;
                            n += 1.0;
                        }
                    }
                }
            }
            if n >= 6.0 {
                avg_skin[0] /= n;
                avg_skin[1] /= n;
                avg_skin[2] /= n;
            }
        }

        for y in y0..y1 {
            let yf = y as f32 / hf;
            for x in x0..x1 {
                let xf = x as f32 / wf;
                let oval = face_skin_oval(xf, yf, b);
                if oval <= 0.01 {
                    continue;
                }
                let i = (y * w + x) * 4;
                let mut r = px[i] as f32 / 255.0;
                let mut g = px[i + 1] as f32 / 255.0;
                let mut bl = px[i + 2] as f32 / 255.0;
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * bl;
                let protect = feature_protect_mask(xf, yf, face);
                let hair_fade = ((luma - 0.12) / 0.15).clamp(0.0, 1.0);

                // Foundation: sheer tone evening preserving luminance texture.
                if m.foundation > 0.004 && avg_skin[0] > 0.1 {
                    let fm = oval * (1.0 - protect) * hair_fade * m.foundation * 0.40;
                    if fm > 0.005 {
                        r += (avg_skin[0] * luma - r) * fm;
                        g += (avg_skin[1] * luma - g) * fm;
                        bl += (avg_skin[2] * luma - bl) * fm;
                    }
                }

                // Contour: subtle warm-neutral shadow along temples, jaw edges & nose sides.
                if m.contour > 0.004 {
                    let side = ((xf - mid_x).abs() / (fw * 0.46)).clamp(0.0, 1.2);
                    let jaw_w = smoothstep(0.60, 0.95, side) * oval * (1.0 - protect);
                    let nose_side = ((((xf - face.nose.0).abs() - fw * 0.055).abs()) / (fw * 0.04))
                        .clamp(0.0, 1.0);
                    let nose_y = ((yf - (face.right_eye.1 + face.nose.1) * 0.5).abs() / (fh * 0.16))
                        .clamp(0.0, 1.0);
                    let nose_c = (1.0 - nose_side) * (1.0 - nose_y) * 0.45;
                    let cm = (jaw_w * 0.75 + nose_c).clamp(0.0, 1.0) * hair_fade * m.contour * 0.22;
                    if cm > 0.003 {
                        r *= 1.0 - cm * 0.85;
                        g *= 1.0 - cm;
                        bl *= 1.0 - cm * 1.05;
                    }
                }

                // Highlighter: soft specular sheen on nose bridge, upper cheekbones & forehead.
                if m.highlighter > 0.004 {
                    let bridge = ellipse_smooth(xf, yf, face.nose.0, (face.right_eye.1 + face.nose.1) * 0.5, fw * 0.045, fh * 0.12);
                    let fore = ellipse_smooth(xf, yf, mid_x, b[1] - fh * 0.04, fw * 0.14, fh * 0.06);
                    let c_hi = cheeks
                        .iter()
                        .fold(0.0f32, |acc, &(cx, cy)| {
                            acc.max(ellipse_smooth(xf, yf, cx, cy - fh * 0.04, fw * 0.12, fh * 0.05))
                        });
                    let hm = bridge.max(fore * 0.65).max(c_hi * 0.85) * hair_fade * m.highlighter * 0.16;
                    if hm > 0.003 {
                        r += (1.0 - r) * hm * 1.02;
                        g += (1.0 - g) * hm;
                        bl += (1.0 - bl) * hm * 0.94;
                    }
                }

                // Blush: soft rosy warmth over both cheeks.
                if m.blush > 0.004 {
                    let bm = cheeks
                        .iter()
                        .fold(0.0f32, |acc, &(cx, cy)| {
                            acc.max(ellipse_smooth(xf, yf, cx, cy, fw * 0.18, fh * 0.11))
                        })
                        * (1.0 - protect)
                        * hair_fade
                        * m.blush
                        * 0.34;
                    if bm > 0.003 {
                        let [cr, cg, cb] = m.blush_color;
                        // Preserve underlying luminance while shifting chroma softly.
                        let target_l = (0.2126 * cr + 0.7152 * cg + 0.0722 * cb).max(0.05);
                        let scale = (luma / target_l).clamp(0.3, 1.5);
                        r += ((cr * scale).clamp(0.0, 1.0) - r) * bm;
                        g += ((cg * scale).clamp(0.0, 1.0) - g) * bm;
                        bl += ((cb * scale).clamp(0.0, 1.0) - bl) * bm;
                    }
                }

                // Lipstick & Lip Gloss (strictly inside feathered mouth ellipse, skips teeth).
                if m.lipstick > 0.004 || m.lip_gloss > 0.004 {
                    let lm = ellipse_smooth(xf, yf, face.mouth.0, face.mouth.1, fw * 0.21, fh * 0.085);
                    if lm > 0.01 {
                        // Skip bright low-red teeth pixels inside an open mouth.
                        let red_excess = (r - g.max(bl)).max(0.0);
                        let not_teeth = 1.0
                            - ((luma - 0.36) / 0.24).clamp(0.0, 1.0)
                                * (1.0 - (red_excess / 0.14).clamp(0.0, 1.0));
                        let alpha = lm * not_teeth * m.lipstick * 0.50;
                        if alpha > 0.003 {
                            let [cr, cg, cb] = m.lipstick_color;
                            let shade = (luma * 1.35 + 0.15).clamp(0.2, 1.25);
                            r += ((cr * shade).clamp(0.0, 1.0) - r) * alpha;
                            g += ((cg * shade).clamp(0.0, 1.0) - g) * alpha;
                            bl += ((cb * shade).clamp(0.0, 1.0) - bl) * alpha;
                        }
                        if m.lip_gloss > 0.004 {
                            let gloss = ellipse_smooth(
                                xf,
                                yf,
                                face.mouth.0,
                                face.mouth.1 + fh * 0.025,
                                fw * 0.11,
                                fh * 0.022,
                            ) * not_teeth
                                * m.lip_gloss
                                * 0.32;
                            r += (1.0 - r) * gloss;
                            g += (1.0 - g) * gloss;
                            bl += (1.0 - bl) * gloss;
                        }
                    }
                }

                // Eye-area makeup: eyeshadow, eyeliner, eyelash, and eyebrow.
                if m.eyeshadow > 0.004 || m.eyeliner > 0.004 || m.eyelash > 0.004 || m.eyebrow > 0.004 {
                    for &(ex, ey) in &[face.right_eye, face.left_eye] {
                        if m.eyeshadow > 0.004 {
                            let es = ellipse_smooth(xf, yf, ex, ey - shadow_y_off, eye_dist * 0.28, fh * 0.042);
                            if es > 0.01 {
                                let em = es * m.eyeshadow * 0.35;
                                let [cr, cg, cb] = m.eyeshadow_color;
                                r += (cr * (luma + 0.3) - r) * em;
                                g += (cg * (luma + 0.3) - g) * em;
                                bl += (cb * (luma + 0.3) - bl) * em;
                            }
                        }
                        if m.eyeliner > 0.004 || m.eyelash > 0.004 {
                            let line = ellipse_smooth(xf, yf, ex, ey - liner_y_off, eye_dist * 0.24, fh * 0.014);
                            if line > 0.01 {
                                let dark = (m.eyeliner * 0.45 + m.eyelash * 0.35).clamp(0.0, 0.72) * line;
                                r *= 1.0 - dark;
                                g *= 1.0 - dark;
                                bl *= 1.0 - dark;
                            }
                        }
                        if m.eyebrow > 0.004 {
                            let brow = ellipse_smooth(xf, yf, ex, ey - brow_y_off, eye_dist * 0.29, fh * 0.026);
                            if brow > 0.01 {
                                let dark = m.eyebrow * 0.30 * brow;
                                r *= 1.0 - dark;
                                g *= 1.0 - dark;
                                bl *= 1.0 - dark;
                            }
                        }
                    }
                }

                px[i] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
                px[i + 1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
                px[i + 2] = (bl.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}

/// Applies strictly Jacobian-safe inverse warping in square pixel coordinates
/// strictly inside each face's feathered bounding envelope. Background pixels
/// outside stay **bit-for-bit identical**.
pub(crate) fn apply_reshape(
    px: &mut [u8],
    w: usize,
    h: usize,
    faces: &[Face],
    rs: FaceReshape,
) {
    let src = px.to_vec();
    let wf = w as f32;
    let hf = h as f32;
    for face in faces {
        let b = face.bounds;
        let fw_px = ((b[2] - b[0]) * wf).max(16.0);
        let fh_px = ((b[3] - b[1]) * hf).max(16.0);
        let cx = ((b[0] + b[2]) * 0.5) * wf;
        let cy = ((b[1] + b[3]) * 0.5) * hf;
        let re = (face.right_eye.0 * wf, face.right_eye.1 * hf);
        let le = (face.left_eye.0 * wf, face.left_eye.1 * hf);
        let nose = (face.nose.0 * wf, face.nose.1 * hf);
        let mouth = (face.mouth.0 * wf, face.mouth.1 * hf);
        let eye_dist_px = ((le.0 - re.0).powi(2) + (le.1 - re.1).powi(2)).sqrt().max(fw_px * 0.34);

        let x0 = (b[0] * wf - fw_px * 0.14).max(0.0) as usize;
        let y0 = (b[1] * hf - fh_px * 0.28).max(0.0) as usize;
        let x1 = (b[2] * wf + fw_px * 0.14).ceil().min(wf) as usize;
        let y1 = (b[3] * hf + fh_px * 0.12).ceil().min(hf) as usize;

        for y in y0..y1 {
            for x in x0..x1 {
                let fx = x as f32;
                let fy = y as f32;
                // Smooth outer feather guarantees zero seam and zero background warp.
                let ex_n = (fx - cx) / (fw_px * 0.62);
                let ey_n = (fy - (cy - fh_px * 0.08)) / (fh_px * 0.68);
                let env_r = (ex_n * ex_n + ey_n * ey_n).sqrt();
                if env_r >= 1.0 {
                    continue;
                }
                let env = (1.0 - smoothstep(0.65, 1.0, env_r)).clamp(0.0, 1.0);

                let mut sx = fx;
                let mut sy = fy;

                // 1. Face slimming & overall face width / length.
                let dx_c = fx - cx;
                let dy_c = fy - cy;
                if rs.slim > 0.004 || rs.face_width.abs() > 0.004 {
                    let mid_w = smoothstep(0.0, 1.0, 1.0 - ((fy - (cy + fh_px * 0.10)).abs() / (fh_px * 0.45)).clamp(0.0, 1.0));
                    let k = (rs.slim * 0.11 * mid_w - rs.face_width * 0.09) * env;
                    sx += dx_c * k;
                }
                if rs.face_length.abs() > 0.004 {
                    sy -= dy_c * rs.face_length * 0.08 * env;
                }

                // 2. Jawline taper, chin width, and chin length.
                let jaw_y = b[3] * hf - fh_px * 0.16;
                if rs.jawline > 0.004 || rs.chin_width.abs() > 0.004 {
                    let jw = radial_falloff(fx, fy, cx, jaw_y, fw_px * 0.50, fh_px * 0.28);
                    sx += dx_c * (rs.jawline * 0.12 - rs.chin_width * 0.09) * jw;
                }
                if rs.chin_length.abs() > 0.004 {
                    let cw = radial_falloff(fx, fy, cx, b[3] * hf - fh_px * 0.06, fw_px * 0.34, fh_px * 0.20);
                    sy -= (fy - mouth.1).max(0.0) * rs.chin_length * 0.12 * cw;
                }

                // 3. Cheekbone lift & cheek fullness.
                if rs.cheekbone.abs() > 0.004 || rs.cheek_fullness.abs() > 0.004 {
                    for &sign in &[-1.0f32, 1.0f32] {
                        let chx = nose.0 + sign * fw_px * 0.28;
                        let chy = nose.1 + fh_px * 0.02;
                        let w_ch = radial_falloff(fx, fy, chx, chy, fw_px * 0.22, fh_px * 0.18);
                        if w_ch > 0.001 {
                            sy += rs.cheekbone * fh_px * 0.020 * w_ch;
                            sx -= (fx - chx) * rs.cheek_fullness * 0.10 * w_ch;
                            sy -= (fy - chy) * rs.cheek_fullness * 0.06 * w_ch;
                        }
                    }
                }

                // 4. Forehead adjustment.
                if rs.forehead.abs() > 0.004 {
                    let fw_m = radial_falloff(fx, fy, cx, b[1] * hf - fh_px * 0.08, fw_px * 0.44, fh_px * 0.24);
                    sy += rs.forehead * fh_px * 0.032 * fw_m;
                }

                // 5. Nose width, bridge, and tip.
                if rs.nose_width.abs() > 0.004 || rs.nose_tip.abs() > 0.004 {
                    let nw = radial_falloff(fx, fy, nose.0, nose.1, fw_px * 0.18, fh_px * 0.13);
                    sx -= (fx - nose.0) * rs.nose_width * 0.16 * nw;
                    sy += rs.nose_tip * fh_px * 0.022 * nw;
                }
                if rs.nose_bridge.abs() > 0.004 {
                    let by = (re.1 + le.1) * 0.5 + (nose.1 - (re.1 + le.1) * 0.5) * 0.45;
                    let nb = radial_falloff(fx, fy, nose.0, by, fw_px * 0.12, fh_px * 0.14);
                    sx -= (fx - nose.0) * rs.nose_bridge * 0.14 * nb;
                }

                // 6. Eyes: size, spacing, and eyebrow position.
                if rs.eye_size.abs() > 0.004 || rs.eye_spacing.abs() > 0.004 || rs.eyebrow_pos.abs() > 0.004 {
                    for (idx, &(ex, ey)) in [re, le].iter().enumerate() {
                        let ew = radial_falloff(fx, fy, ex, ey, eye_dist_px * 0.30, eye_dist_px * 0.22);
                        if ew > 0.001 {
                            sx -= (fx - ex) * rs.eye_size * 0.16 * ew;
                            sy -= (fy - ey) * rs.eye_size * 0.16 * ew;
                            let dir = if idx == 0 { -1.0 } else { 1.0 };
                            sx -= dir * rs.eye_spacing * eye_dist_px * 0.045 * ew;
                        }
                        if rs.eyebrow_pos.abs() > 0.004 {
                            let bw = radial_falloff(fx, fy, ex, ey - fh_px * 0.09, eye_dist_px * 0.30, fh_px * 0.08);
                            sy += rs.eyebrow_pos * fh_px * 0.022 * bw;
                        }
                    }
                }

                // 7. Lips: fullness & mouth width.
                if rs.lip_fullness.abs() > 0.004 || rs.mouth_width.abs() > 0.004 {
                    let mw = radial_falloff(fx, fy, mouth.0, mouth.1, fw_px * 0.26, fh_px * 0.12);
                    if mw > 0.001 {
                        sx -= (fx - mouth.0) * rs.mouth_width * 0.15 * mw;
                        sy -= (fy - mouth.1) * rs.lip_fullness * 0.16 * mw;
                    }
                }

                // 8. Gentle symmetry pull toward midline (never distorts pose dramatically).
                if rs.symmetry > 0.004 {
                    let eye_mid = (re.0 + le.0) * 0.5;
                    let drift = (eye_mid - cx).clamp(-fw_px * 0.08, fw_px * 0.08);
                    sx += drift * rs.symmetry * 0.35 * env;
                }

                let max_shift = fw_px * 0.06;
                sx = (sx).clamp(fx - max_shift, fx + max_shift).clamp(0.0, wf - 1.0);
                sy = (sy).clamp(fy - max_shift, fy + max_shift).clamp(0.0, hf - 1.0);

                if (sx - fx).abs() < 0.01 && (sy - fy).abs() < 0.01 {
                    continue;
                }
                let sampled = sample_bilinear(&src, w, h, sx, sy);
                let i = (y * w + x) * 4;
                px[i] = (sampled[0] * 255.0).round().clamp(0.0, 255.0) as u8;
                px[i + 1] = (sampled[1] * 255.0).round().clamp(0.0, 255.0) as u8;
                px[i + 2] = (sampled[2] * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn radial_falloff(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let dx = (x - cx) / rx.max(1.0);
    let dy = (y - cy) / ry.max(1.0);
    let r2 = dx * dx + dy * dy;
    if r2 >= 1.0 {
        0.0
    } else {
        let t = 1.0 - r2;
        t * t
    }
}

fn ellipse_smooth(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let dx = (x - cx) / rx.max(0.004);
    let dy = (y - cy) / ry.max(0.004);
    let d = (dx * dx + dy * dy).sqrt();
    let t = (1.0 - d).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face_at(cx: f32, cy: f32, sure: f32) -> Face {
        Face {
            bounds: [cx - 0.14, cy - 0.22, cx + 0.14, cy + 0.22],
            right_eye: (cx - 0.06, cy - 0.06),
            left_eye: (cx + 0.06, cy - 0.06),
            nose: (cx, cy + 0.03),
            mouth: (cx, cy + 0.12),
            sure,
        }
    }

    fn textured_frame(w: u32, h: u32) -> Frame {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                px[i] = (170 + ((x * 3) % 25)) as u8;
                px[i + 1] = (128 + ((y * 5) % 25)) as u8;
                px[i + 2] = (102 + (((x + y) * 2) % 25)) as u8;
                px[i + 3] = 255;
            }
        }
        Frame::from_rgba(w, h, px).expect("frame")
    }

    #[test]
    fn zero_intensity_is_bit_for_bit_identical() {
        let orig = textured_frame(160, 160);
        let mut out = orig.clone();
        let faces = [face_at(0.5, 0.5, 0.92)];
        apply_beauty_pass(
            &mut out,
            &faces,
            SkinRetouch::default(),
            FaceReshape::default(),
            FaceMakeup::default(),
            None,
        );
        assert_eq!(out.pixels(), orig.pixels());
    }

    #[test]
    fn multi_face_selection_and_low_confidence_guard() {
        let orig = textured_frame(240, 160);
        let mut out = orig.clone();
        let faces = [face_at(0.25, 0.5, 0.92), face_at(0.75, 0.5, 0.90)];
        let makeup = FaceMakeup::from_preset(MakeupPreset::SoftGlam);
        let reshape = FaceReshape {
            slim: 0.6,
            eye_size: 0.4,
            ..FaceReshape::default()
        };
        apply_beauty_pass(&mut out, &faces, SkinRetouch::default(), reshape, makeup, Some(1));
        // Left half (Face 0) and corners must remain bit-for-bit untouched.
        for y in 0..160usize {
            for x in 0..110usize {
                let i = (y * 240 + x) * 4;
                assert_eq!(&out.pixels()[i..i + 4], &orig.pixels()[i..i + 4], "left face leaked at ({x},{y})");
            }
        }
        // Right face mouth/cheek must change!
        let rx = (0.75 * 240.0) as usize;
        let ry = (0.62 * 160.0) as usize;
        let ri = (ry * 240 + rx) * 4;
        assert_ne!(&out.pixels()[ri..ri + 3], &orig.pixels()[ri..ri + 3]);

        // Low-confidence face must be skipped completely.
        let mut low = orig.clone();
        apply_beauty_pass(&mut low, &[face_at(0.5, 0.5, 0.25)], SkinRetouch::default(), reshape, makeup, None);
        assert_eq!(low.pixels(), orig.pixels());
    }

    #[test]
    fn all_makeup_presets_are_active_and_keep_background_untouched() {
        let orig = textured_frame(160, 160);
        for preset in [
            MakeupPreset::Natural,
            MakeupPreset::Professional,
            MakeupPreset::SoftGlam,
            MakeupPreset::Cinematic,
        ] {
            let m = FaceMakeup::from_preset(preset);
            assert!(!m.is_empty());
            let mut out = orig.clone();
            apply_beauty_pass(&mut out, &[face_at(0.5, 0.5, 0.9)], SkinRetouch::default(), FaceReshape::default(), m, None);
            assert_eq!(&out.pixels()[0..4], &orig.pixels()[0..4]);
            assert_ne!(out.pixels(), orig.pixels());
        }
    }
}
