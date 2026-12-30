// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! BlazeFace-powered CapCut-style face filters (zero extra model download):
//! - **Face Blur (Privacy):** feathered privacy blur over every detected face.
//! - **Face Spotlight:** brightens faces and gently darkens the background.
//! - **Face Smooth (Skin):** edge-preserving bilateral skin smoothing that
//!   protects eyes, eyebrows, and mouth so facial details stay crisp.
//! - **Face & Teeth Whiten:** subtle skin tone brightening + warm yellow cast
//!   reduction, plus targeted teeth whitening inside the mouth landmark region.
//! - **Eye Brighten & Enhance:** radial sclera/iris brightening, crisp
//!   catchlight pop, and subtle enlargement around BlazeFace eye landmarks.
//! - **AI Eye Contact (Fix Gaze):** locates each dark iris centroid inside the
//!   eye socket, guards against closed-eye blinks, and smoothly recenters the
//!   gaze toward the camera lens with C¹ radial warping + subtle catchlight.
//! - **Beauty Combo:** smooth face tracking + bilateral skin smooth + gentle
//!   skin/teeth whiten + eye brighten & subtle enhance in a single pass.
//!
//! Runs MediaPipe BlazeFace (`concat_vision::faces::Faces`) with adaptive
//! velocity-aware smoothing (`FaceSmoother`), encodes a processed MP4 copy
//! inside the project cache, and preserves original audio via FFmpeg muxing.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use concat_core::{Frame, Halt, Rational};
use concat_media::audio::{AudioClip, mix_to_file, mux};
use concat_media::{
    ColorRange, DecodeOptions, Decoder, EncodeOptions, Encoder, FrameSink, FrameSource, RateMode,
    VideoCodec,
};
use concat_vision::faces::{Face, FaceSmoother, Faces};

/// Which face filter to render onto a clip copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceFilter {
    /// Feathered privacy blur over every detected face.
    Blur,
    /// Lift face luminance while softly dimming the background.
    Spotlight,
    /// Edge-preserving bilateral skin smoothing (keeps eyes & lips sharp).
    Smooth,
    /// Skin tone brightening/whitening + targeted teeth whitening.
    Whiten,
    /// Eye brightening, crisp contrast pop, and subtle radial enlargement.
    Eyes,
    /// Gaze correction: recenters off-camera iris/pupil toward the camera lens.
    EyeContact,
    /// Full CapCut-style beauty pass: smooth + whiten + eye brighten/enhance.
    Beauty,
}

/// Individual CapCut-style skin retouch & eye controls (`0.0..=1.0` each),
/// rendered together in a single decode/encode pass.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkinRetouch {
    /// Skin micro-contrast clarity polish (`0..=1`).
    pub clear: f32,
    /// Edge-preserving bilateral skin smoothing (`0..=1`).
    pub smooth: f32,
    /// Midtone skin brightening + yellow cast reduction + teeth lift (`0..=1`).
    pub whitening: f32,
    /// Isolated dark blemish / spot removal (`0..=1`).
    pub blemishes: f32,
    /// Uneven skin tone / redness equalization (`0..=1`).
    pub even: f32,
    /// Healthy cheek warmth & soft highlight fullness (`0..=1`).
    pub plump: f32,
    /// Targeted nasolabial fold softening & shadow lift (`0..=1`).
    pub smile_lines: f32,
    /// Targeted under-eye shadow brightening & peach neutralize (`0..=1`).
    pub dark_circles: f32,
    /// Eye brightening / subtle radial enlargement (`0..=1`).
    pub eye_brighten: f32,
    /// Gaze redirection toward the camera lens (`0..=1`).
    pub eye_contact: f32,
}

/// Named subtle-to-editorial presets for the Retouch studio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetouchPreset {
    /// Very gentle skin smoothing & dark circle lift with preserved texture.
    Natural,
    /// Clean studio creator look with balanced brightness, smooth & clarity.
    Studio,
    /// Moody warm cinema polish preserving texture and gentle contrast.
    Cinematic,
    /// Bright dreamy soft-glow skin lift.
    SoftGlow,
    /// Crisp interview-ready polish with subtle eye contact.
    Professional,
}

impl SkinRetouch {
    /// Builds a realistic preset tuning from `preset`.
    pub fn from_preset(preset: RetouchPreset) -> Self {
        match preset {
            RetouchPreset::Natural => Self {
                clear: 0.15,
                smooth: 0.28,
                whitening: 0.12,
                blemishes: 0.25,
                even: 0.18,
                plump: 0.12,
                smile_lines: 0.15,
                dark_circles: 0.25,
                eye_brighten: 0.12,
                eye_contact: 0.0,
            },
            RetouchPreset::Studio => Self {
                clear: 0.30,
                smooth: 0.48,
                whitening: 0.28,
                blemishes: 0.45,
                even: 0.35,
                plump: 0.22,
                smile_lines: 0.30,
                dark_circles: 0.45,
                eye_brighten: 0.28,
                eye_contact: 0.60,
            },
            RetouchPreset::Cinematic => Self {
                clear: 0.35,
                smooth: 0.32,
                whitening: 0.10,
                blemishes: 0.30,
                even: 0.28,
                plump: 0.18,
                smile_lines: 0.20,
                dark_circles: 0.30,
                eye_brighten: 0.20,
                eye_contact: 0.0,
            },
            RetouchPreset::SoftGlow => Self {
                clear: 0.20,
                smooth: 0.62,
                whitening: 0.42,
                blemishes: 0.50,
                even: 0.40,
                plump: 0.45,
                smile_lines: 0.40,
                dark_circles: 0.55,
                eye_brighten: 0.35,
                eye_contact: 0.40,
            },
            RetouchPreset::Professional => Self {
                clear: 0.28,
                smooth: 0.38,
                whitening: 0.22,
                blemishes: 0.40,
                even: 0.32,
                plump: 0.15,
                smile_lines: 0.28,
                dark_circles: 0.42,
                eye_brighten: 0.25,
                eye_contact: 0.85,
            },
        }
    }

    /// True when every control is essentially off (`<= 0.005`).
    pub fn is_empty(&self) -> bool {
        self.clear <= 0.005
            && self.smooth <= 0.005
            && self.whitening <= 0.005
            && self.blemishes <= 0.005
            && self.even <= 0.005
            && self.plump <= 0.005
            && self.smile_lines <= 0.005
            && self.dark_circles <= 0.005
            && self.eye_brighten <= 0.005
            && self.eye_contact <= 0.005
    }

    /// Clamps every slider safely into `0.0..=1.0` (converting NaN to `0.0`).
    pub fn clamped(self) -> Self {
        let c = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        SkinRetouch {
            clear: c(self.clear),
            smooth: c(self.smooth),
            whitening: c(self.whitening),
            blemishes: c(self.blemishes),
            even: c(self.even),
            plump: c(self.plump),
            smile_lines: c(self.smile_lines),
            dark_circles: c(self.dark_circles),
            eye_brighten: c(self.eye_brighten),
            eye_contact: c(self.eye_contact),
        }
    }
}

impl FaceFilter {
    /// Short slug for cache file names, logs, and status labels.
    pub fn slug(self) -> &'static str {
        match self {
            FaceFilter::Blur => "blur",
            FaceFilter::Spotlight => "spotlight",
            FaceFilter::Smooth => "smooth",
            FaceFilter::Whiten => "whiten",
            FaceFilter::Eyes => "eyes",
            FaceFilter::EyeContact => "eye-contact",
            FaceFilter::Beauty => "beauty",
        }
    }
}

/// Temporally smoothed per-face iris-recentering shift vectors across frames.
#[derive(Clone, Debug, Default)]
pub(crate) struct EyeGazeSmoother {
    /// Per-eye shift in pixels, initialized on the first detection.
    offsets: Vec<((f32, f32), (f32, f32))>,
}

impl EyeGazeSmoother {
    fn smooth_face(
        &mut self,
        idx: usize,
        raw_right: Option<(f32, f32)>,
        raw_left: Option<(f32, f32)>,
    ) -> ((f32, f32), (f32, f32)) {
        if self.offsets.len() <= idx {
            self.offsets.resize(idx + 1, ((0.0, 0.0), (0.0, 0.0)));
        }
        let lerp_pair = |prev: (f32, f32), next: Option<(f32, f32)>| match next {
            Some(n) if prev == (0.0, 0.0) => n,
            Some(n) => {
                // Smooth damping (0.28) kills micro-jitter while keeping gaze natural.
                (prev.0 + (n.0 - prev.0) * 0.28, prev.1 + (n.1 - prev.1) * 0.28)
            }
            // Never carry a previous iris warp over a blink.
            None => (0.0, 0.0),
        };
        let cur = self.offsets[idx];
        let updated = (lerp_pair(cur.0, raw_right), lerp_pair(cur.1, raw_left));
        self.offsets[idx] = updated;
        updated
    }
}

/// Renders a face-filtered copy of `media_path` for `[start, start + duration]`
/// into `target` (`.mp4`) at default strength (`1.0`), preserving audio.
pub fn render(
    media_path: &Path,
    start: f64,
    duration: f64,
    filter: FaceFilter,
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Halt> {
    render_with_strength(media_path, start, duration, filter, 1.0, target, cancel, progress)
}

/// Renders a face-filtered copy with configurable `strength` (`0.1..=1.5`).
#[allow(clippy::too_many_arguments)]
pub fn render_with_strength(
    media_path: &Path,
    start: f64,
    duration: f64,
    filter: FaceFilter,
    strength: f32,
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Halt> {
    render_filter_cropped(media_path,start,duration,filter,strength,target,cancel,progress,None)
}

/// Detect and retouch only the visible portion of a cropped shot.
#[allow(clippy::too_many_arguments)]
pub fn render_filter_cropped(
    media_path:&Path, start:f64, duration:f64, filter:FaceFilter, strength:f32,
    target:&Path, cancel:&AtomicBool, progress:&mut dyn FnMut(f32),
    crop:Option<concat_doc::model::Crop>,
) -> Result<PathBuf,Halt> {
    let strength = if strength.is_finite() { strength.clamp(0.1,1.5) } else { 1.0 };
    let mut gaze_smoother = EyeGazeSmoother::default();
    let mut corrected = false;
    let mut changed = false;
    let mut seen = false;
    let faces = Faces::new().map_err(Halt::from)?;
    let mut smoother = FaceSmoother::new();
    let output = render_frames(media_path,start,duration,target,cancel,progress,false,|out,_|{
        let mut area = crop.map(|c| crate::object_tools::crop_frame(out,c));
        let frame = match &mut area { Some((part,_,_)) => part, None => &mut *out };
        let detections = faces.find(frame).map_err(Halt::from)?;
        seen |= !detections.is_empty();
        let tracked = smoother.update(&detections);
        if tracked.is_empty() { return Ok(()); }
        let original = (!changed).then(||frame.clone());
        if filter == FaceFilter::EyeContact {
            corrected |= apply_eye_contact_tracked(frame, &tracked, strength, &mut gaze_smoother);
        } else {
            apply_filter_with_strength(frame, &tracked, filter, strength);
        }
        if let Some(before)=original { changed = before.pixels()!=frame.pixels(); }
        if let Some((part,x,y))=area {
            let w=out.width() as usize;
            for (i,row) in part.pixels().chunks_exact(part.width() as usize*4).enumerate(){
                let offset=((y as usize+i)*w+x as usize)*4;
                out.pixels_mut()[offset..offset+row.len()].copy_from_slice(row);
            }
        }
        Ok(())
    })?;
    if !seen || (!changed && filter!=FaceFilter::EyeContact) {
        let _ = std::fs::remove_file(&output);
        return Err(Halt::from(if seen {"Filter made no visible change. Original clip kept."} else {"No face detected in the visible area. Original clip kept."}));
    }
    if filter == FaceFilter::EyeContact && !corrected {
        let _ = std::fs::remove_file(&output);
        return Err(Halt::from("No correctable gaze found. Use a closer, well-lit face with visible open eyes. Original clip kept."));
    }
    Ok(output)
}

/// Computes frame count padded by 2 frames so MP4 millisecond timescale rounding
/// and variable-frame-rate phone videos never end shorter than the clip window.
fn padded_target_frames(duration: f64, fps: f64) -> usize {
    (duration * fps).ceil().max(1.0) as usize + 2
}

/// Renders a full CapCut-style `SkinRetouch` pass (all enabled sliders +
/// optional `eye_contact` gaze correction) in a single decode/encode cycle.
#[allow(clippy::too_many_arguments)]
pub fn render_retouch(
    media_path: &Path,
    start: f64,
    duration: f64,
    params: SkinRetouch,
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Halt> {
    let params = params.clamped();
    if params.is_empty() {
        return Err(Halt::from("turn on at least one Skin or Eye contact setting"));
    }
    let mut gaze_smoother = EyeGazeSmoother::default();
    render_pipeline(
        media_path,
        start,
        duration,
        target,
        cancel,
        progress,
        |frame, tracked| {
            apply_retouch_inner(frame, tracked, params, Some(&mut gaze_smoother));
        },
    )
}

/// Shared decode -> BlazeFace track -> `process` -> H.264 encode -> audio mux
/// pipeline. Guarantees explicit handle drops and temp-file cleanup on Windows.
pub(crate) fn render_pipeline(
    media_path: &Path,
    start: f64,
    duration: f64,
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
    mut process: impl FnMut(&mut Frame, &[Face]),
) -> Result<PathBuf, Halt> {
    render_frames(media_path,start,duration,target,cancel,progress,true, |frame, faces| {
        process(frame, faces);
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_frames(
    media_path: &Path, start:f64, duration:f64, target:&Path, cancel:&AtomicBool,
    progress:&mut dyn FnMut(f32), detect:bool,
    mut process: impl FnMut(&mut Frame, &[Face])->Result<(),Halt>,
) -> Result<PathBuf,Halt> {
    let faces = detect.then(Faces::new).transpose().map_err(Halt::from)?;
    let alpha = target.extension().is_some_and(|ext| ext == "mov");
    let mut seen=false;
    let probe = concat_media::probe(media_path).map_err(|e| Halt::from(e.to_string()))?;
    let video = probe
        .video
        .as_ref()
        .ok_or_else(|| Halt::from("media has no video stream"))?;
    let (w, h) = (video.width.max(2) & !1, video.height.max(2) & !1);
    let rate = video.frame_rate;
    let fps = rate.fps().as_f64().clamp(1.0, 120.0);
    let has_audio = probe.audio.is_some();

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Halt::from(e.to_string()))?;
    }
    let temp_video = target.with_extension(if alpha {"video.tmp.mov"} else {"video.tmp.mp4"});
    let temp_audio = target.with_extension("audio.tmp.m4a");
    let start_rat = Rational::approximate(start.max(0.0)).unwrap_or(Rational::ZERO);
    let mut decoder = Decoder::open(
        media_path,
        &DecodeOptions::default()
            .in_software()
            .threaded(2)
            .scaled_to(w, h)
            .starting_at(start_rat),
    )
    .map_err(|e| Halt::from(e.to_string()))?;

    let enc_opts = EncodeOptions {
        codec: if alpha {VideoCodec::ProRes4444} else {VideoCodec::H264},
        preset: "medium".to_owned(),
        crf: concat_media::KEEP_CRF,
        rate_mode: RateMode::Vbr,
        bitrate_kbps: 0,
        ten_bit: false,
        color_range: ColorRange::Limited,
        hardware: true,
        threads: 2,
        software_only: false,
    };
    let mut encoder = Encoder::create(&temp_video, w, h, rate, &enc_opts)
        .map_err(|e| Halt::from(e.to_string()))?;

    let target_frames = padded_target_frames(duration, fps);
    let mut smoother = FaceSmoother::new();
    let mut last_frame: Option<Frame> = None;
    let mut pending: Option<(f64,Frame)> = None;
    let mut eof = false;
    let mut decoded = 0usize;
    let mut written = 0usize;
    let encode_result = (|| -> Result<(), Halt> {
        for idx in 0..target_frames {
            if cancel.load(Ordering::Relaxed) { return Err(Halt::Cancelled); }
            // Resample by presentation time. Do not pull in frames after a trim
            // just because the encoder needs two padding frames.
            let time = start + (idx as f64 / fps).min((duration-1e-6).max(0.0));
            loop {
                if pending.is_none() && !eof {
                    match decoder.next_frame().map_err(|e|Halt::from(e.to_string()))? {
                        Some(frame) => {
                            let pts=decoder.position().map_or(start+decoded as f64/fps,|p|p.as_f64());
                            decoded+=1;
                            pending=Some((pts,frame));
                        }
                        None => eof=true,
                    }
                }
                let Some((pts,_))=pending.as_ref() else {break;};
                if last_frame.is_some() && *pts>time+1e-7 {break;}
                last_frame=pending.take().map(|(_,frame)|frame);
            }
            let Some(mut frame)=last_frame.clone() else {break;};
            if let Some(faces)=&faces {
                let detected=faces.find(&frame).map_err(Halt::from)?;
                seen |= !detected.is_empty();
                let tracked=smoother.update(&detected);
                process(&mut frame,&tracked)?;
            } else {process(&mut frame,&[])?;}
            encoder
                .write_frame(&frame)
                .map_err(|e| Halt::from(e.to_string()))?;
            written += 1;
            progress(((idx + 1) as f32 / target_frames as f32).clamp(0.0, 1.0));
        }
        if detect && !seen && written>0 {
            return Err(Halt::from("No face detected. Try a clearer view of the face."));
        }
        encoder.finish().map_err(|e| Halt::from(e.to_string()))?;
        Ok(())
    })();
    drop(encoder);
    drop(decoder);
    if let Err(err) = encode_result {
        let _ = std::fs::remove_file(&temp_video);
        return Err(err);
    }
    if written == 0 {
        let _ = std::fs::remove_file(&temp_video);
        return Err(Halt::from("video clip contains no decodable frames"));
    }

    if has_audio {
        let clip = AudioClip {
            path: media_path.to_path_buf(),
            stream: None,
            start: 0.0,
            duration: duration.max(0.05),
            source_start: start.max(0.0),
            speed: 1.0,
            tempo: Vec::new(),
            preserve_pitch: true,
            volume: 1.0,
            volume_curve: concat_core::animate::Track::new(Vec::new()),
            fade_in: 0.0,
            fade_out: 0.0,
            filter_chain: String::new(),
        };
        let mixed = mix_to_file(&[clip], duration.max(0.05), &temp_audio);
        if mixed.is_ok() {
            let mux_res = mux(&temp_video, &temp_audio, target);
            let _ = std::fs::remove_file(&temp_video);
            let _ = std::fs::remove_file(&temp_audio);
            mux_res.map_err(|e| Halt::from(e.to_string()))?;
            return Ok(target.to_path_buf());
        }
        let _ = std::fs::remove_file(&temp_audio);
        let _ = std::fs::remove_file(&temp_video);
        return Err(Halt::from("Cannot preserve the audio. The original clip was kept."));
    }
    let rename_res = std::fs::rename(&temp_video, target);
    if rename_res.is_err() {
        let _ = std::fs::remove_file(&temp_video);
    }
    rename_res.map_err(|e| Halt::from(e.to_string()))?;
    Ok(target.to_path_buf())
}

/// Applies all enabled `SkinRetouch` adjustments directly to `frame`.
pub fn apply_retouch(frame: &mut Frame, faces: &[Face], params: SkinRetouch) {
    apply_retouch_inner(frame, faces, params.clamped(), None);
}

/// Applies `SkinRetouch` to one chosen face (`face_index`) in multi-face shots,
/// or to all detected faces when `face_index` is `None`.
pub fn apply_retouch_for_face(
    frame: &mut Frame,
    faces: &[Face],
    params: SkinRetouch,
    face_index: Option<usize>,
) {
    match face_index {
        Some(idx) => {
            if let Some(face) = faces.get(idx) {
                apply_retouch_inner(frame, std::slice::from_ref(face), params.clamped(), None);
            }
        }
        None => apply_retouch_inner(frame, faces, params.clamped(), None),
    }
}

pub(crate) fn apply_retouch_inner(
    frame: &mut Frame,
    faces: &[Face],
    p: SkinRetouch,
    gaze: Option<&mut EyeGazeSmoother>,
) {
    if faces.is_empty() || p.is_empty() {
        return;
    }
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    if w == 0 || h == 0 {
        return;
    }
    let px = frame.pixels_mut();
    if p.blemishes > 0.005 {
        apply_clear_blemishes(px, w, h, faces, p.blemishes);
    }
    if p.smooth > 0.005 {
        apply_bilateral_smooth(px, w, h, faces, p.smooth * 0.90);
    }
    if p.smile_lines > 0.005 {
        apply_smile_lines(px, w, h, faces, p.smile_lines);
    }
    if p.dark_circles > 0.005 {
        apply_dark_circles(px, w, h, faces, p.dark_circles);
    }
    if p.even > 0.005 {
        apply_even_tone(px, w, h, faces, p.even);
    }
    if p.whitening > 0.005 {
        apply_whiten(px, w, h, faces, p.whitening);
    }
    if p.plump > 0.005 {
        apply_plump(px, w, h, faces, p.plump);
    }
    if p.clear > 0.005 {
        apply_clear_polish(px, w, h, faces, p.clear);
    }
    if p.eye_brighten > 0.005 {
        apply_eye_enhance(px, w, h, faces, p.eye_brighten);
    }
    if p.eye_contact > 0.005 {
        apply_eye_contact(px, w, h, faces, p.eye_contact, gaze);
    }
}

/// Removes isolated dark spots/blemishes inside the skin oval (protects eyes & lips)
/// by blending dark outlier pixels toward the brighter local ring mean.
fn apply_clear_blemishes(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    let src = px.to_vec();
    let r = (w.min(h) / 140).clamp(2, 6) as isize;
    let ring: [(isize, isize); 8] = [
        (-r, 0),
        (r, 0),
        (0, -r),
        (0, r),
        (-r, -r),
        (r, -r),
        (-r, r),
        (r, r),
    ];
    for face in faces {
        let (x0, y0, x1, y1) = skin_box_bounds(face.bounds, w, h);
        for y in y0..y1 {
            let yf = y as f32 / h as f32;
            for x in x0..x1 {
                let xf = x as f32 / w as f32;
                let base_mask = face_skin_oval(xf, yf, face.bounds);
                if base_mask <= 0.02 {
                    continue;
                }
                let protect = feature_protect_mask(xf, yf, face);
                let mask = base_mask * (1.0 - protect) * strength;
                if mask <= 0.02 {
                    continue;
                }
                let ci = (y * w + x) * 4;
                let cr = src[ci] as f32;
                let cg = src[ci + 1] as f32;
                let cb = src[ci + 2] as f32;
                let c_luma = 0.2126 * cr + 0.7152 * cg + 0.0722 * cb;
                // Keep dark beard hair, eyebrows, and deep shadow edges crisp.
                if c_luma < 42.0 {
                    continue;
                }
                let mut sum = [0.0f32; 3];
                for (dx, dy) in ring {
                    let nx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                    let ny = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                    let ni = (ny * w + nx) * 4;
                    sum[0] += src[ni] as f32;
                    sum[1] += src[ni + 1] as f32;
                    sum[2] += src[ni + 2] as f32;
                }
                let mr = sum[0] / 8.0;
                let mg = sum[1] / 8.0;
                let mb = sum[2] / 8.0;
                let m_luma = 0.2126 * mr + 0.7152 * mg + 0.0722 * mb;
                // Only suppress isolated spots darker than surrounding warm skin.
                let drop_amt = m_luma - c_luma;
                if drop_amt > 10.0 && drop_amt < 68.0 && m_luma > 55.0 && mr >= mg {
                    let hair_fade = ((c_luma - 42.0) / 28.0).clamp(0.0, 1.0);
                    let spot = ((drop_amt - 10.0) / 28.0).clamp(0.0, 1.0) * mask * hair_fade;
                    px[ci] = (cr + (mr - cr) * spot).clamp(0.0, 255.0) as u8;
                    px[ci + 1] = (cg + (mg - cg) * spot).clamp(0.0, 255.0) as u8;
                    px[ci + 2] = (cb + (mb - cb) * spot).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

/// Equalizes blotchy redness/patchiness by pulling skin chroma gently toward
/// each face's average skin chromaticity while preserving luminance shading.
fn apply_even_tone(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    for face in faces {
        let (x0, y0, x1, y1) = skin_box_bounds(face.bounds, w, h);
        let mut sr = 0.0f32;
        let mut sg = 0.0f32;
        let mut sb = 0.0f32;
        let mut count = 0.0f32;
        for y in (y0..y1).step_by(2) {
            let yf = y as f32 / h as f32;
            for x in (x0..x1).step_by(2) {
                let xf = x as f32 / w as f32;
                if face_skin_oval(xf, yf, face.bounds) < 0.35
                    || feature_protect_mask(xf, yf, face) > 0.25
                {
                    continue;
                }
                let i = (y * w + x) * 4;
                let r = px[i] as f32;
                let g = px[i + 1] as f32;
                let b = px[i + 2] as f32;
                let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1.0);
                if luma < 45.0 || luma > 240.0 || r < g {
                    continue;
                }
                sr += r / luma;
                sg += g / luma;
                sb += b / luma;
                count += 1.0;
            }
        }
        if count < 8.0 {
            continue;
        }
        let target_r = sr / count;
        let target_g = sg / count;
        let target_b = sb / count;
        for y in y0..y1 {
            let yf = y as f32 / h as f32;
            for x in x0..x1 {
                let xf = x as f32 / w as f32;
                let base_mask = face_skin_oval(xf, yf, face.bounds);
                if base_mask <= 0.01 {
                    continue;
                }
                let protect = feature_protect_mask(xf, yf, face);
                let i = (y * w + x) * 4;
                let r = px[i] as f32;
                let g = px[i + 1] as f32;
                let b = px[i + 2] as f32;
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                if luma < 38.0 {
                    continue;
                }
                let hair_fade = ((luma - 38.0) / 30.0).clamp(0.0, 1.0);
                let m = base_mask * (1.0 - protect) * hair_fade * strength * 0.55;
                px[i] = (r + (target_r * luma - r) * m).clamp(0.0, 255.0) as u8;
                px[i + 1] = (g + (target_g * luma - g) * m).clamp(0.0, 255.0) as u8;
                px[i + 2] = (b + (target_b * luma - b) * m).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Healthy cheek warmth and soft mid-face highlight lift (`Plump`).
fn apply_plump(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    for face in faces {
        let fw = (face.bounds[2] - face.bounds[0]).max(0.04);
        let fh = (face.bounds[3] - face.bounds[1]).max(0.04);
        let cheek_y = face.nose.1 + fh * 0.03;
        let cheeks = [
            (face.nose.0 - fw * 0.24, cheek_y),
            (face.nose.0 + fw * 0.24, cheek_y),
        ];
        let rx = fw * 0.20;
        let ry = fh * 0.14;
        let (x0, y0, x1, y1) = box_bounds(face.bounds, 0.06, w, h);
        for y in y0..y1 {
            let yf = y as f32 / h as f32;
            for x in x0..x1 {
                let xf = x as f32 / w as f32;
                let mut m = 0.0f32;
                for &(cx, cy) in &cheeks {
                    let d = (((xf - cx) / rx).powi(2) + ((yf - cy) / ry).powi(2)).sqrt();
                    m = m.max((1.0 - d).clamp(0.0, 1.0));
                }
                if m <= 0.01 {
                    continue;
                }
                let blend = m * m * strength * (1.0 - feature_protect_mask(xf, yf, face));
                let i = (y * w + x) * 4;
                let r = px[i] as f32;
                let g = px[i + 1] as f32;
                let b = px[i + 2] as f32;
                // Gentle youthful glow: subtle lift + tiny rosy warmth.
                px[i] = (r + 16.0 * blend).clamp(0.0, 255.0) as u8;
                px[i + 1] = (g + 9.0 * blend).clamp(0.0, 255.0) as u8;
                px[i + 2] = (b + 7.0 * blend).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Softens & lifts shadows along the two nasolabial smile-line arcs between
/// the nose sides and the mouth corners (without softening lips).
fn apply_smile_lines(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    let src = px.to_vec();
    for face in faces {
        let fw = (face.bounds[2] - face.bounds[0]).max(0.04);
        let fh = (face.bounds[3] - face.bounds[1]).max(0.04);
        let zones = [
            (face.nose.0 - fw * 0.16, (face.nose.1 + face.mouth.1) * 0.5),
            (face.nose.0 + fw * 0.16, (face.nose.1 + face.mouth.1) * 0.5),
        ];
        let rx = fw * 0.11;
        let ry = fh * 0.13;
        let (x0, y0, x1, y1) = box_bounds(face.bounds, 0.04, w, h);
        for y in y0..y1 {
            let yf = y as f32 / h as f32;
            for x in x0..x1 {
                let xf = x as f32 / w as f32;
                let mut m = 0.0f32;
                for &(zx, zy) in &zones {
                    let d = (((xf - zx) / rx).powi(2) + ((yf - zy) / ry).powi(2)).sqrt();
                    m = m.max((1.0 - d).clamp(0.0, 1.0));
                }
                if m <= 0.01 {
                    continue;
                }
                let protect = feature_protect_mask(xf, yf, face);
                let blend = m * strength * (1.0 - protect);
                if blend <= 0.01 {
                    continue;
                }
                let i = (y * w + x) * 4;
                let cr = src[i] as f32;
                let cg = src[i + 1] as f32;
                let cb = src[i + 2] as f32;
                let c_luma = 0.2126 * cr + 0.7152 * cg + 0.0722 * cb;
                // Do not wash out dark mustache/beard hair near the mouth corners.
                if c_luma < 42.0 {
                    continue;
                }
                let hair_fade = ((c_luma - 42.0) / 30.0).clamp(0.0, 1.0);
                // Average local neighborhood + gentle shadow lift to soften creases.
                let mut sum = [0.0f32; 3];
                let mut n = 0.0f32;
                let rad = (w.min(h) / 180).clamp(1, 3) as isize;
                for dy in -rad..=rad {
                    for dx in -rad..=rad {
                        let nx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                        let ny = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                        let ni = (ny * w + nx) * 4;
                        sum[0] += src[ni] as f32;
                        sum[1] += src[ni + 1] as f32;
                        sum[2] += src[ni + 2] as f32;
                        n += 1.0;
                    }
                }
                for c in 0..3 {
                    let orig = src[i + c] as f32;
                    let avg = sum[c] / n;
                    let lifted = avg.max(orig) + 4.0;
                    px[i + c] =
                        (orig + (lifted - orig) * blend * hair_fade * 0.65).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

/// Reduces under-eye dark circles by brightening the shadow crescent directly
/// below each BlazeFace eye landmark with subtle warm peach color balancing.
fn apply_dark_circles(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    for face in faces {
        let fw = (face.bounds[2] - face.bounds[0]).max(0.04);
        let fh = (face.bounds[3] - face.bounds[1]).max(0.04);
        let rx = (fw * 0.19).max(0.014);
        let ry = (fh * 0.085).max(0.010);
        let dy_off = fh * 0.095;
        let (x0, y0, x1, y1) = box_bounds(face.bounds, 0.08, w, h);
        for y in y0..y1 {
            let yf = y as f32 / h as f32;
            for x in x0..x1 {
                let xf = x as f32 / w as f32;
                let mut m = 0.0f32;
                for &(ex, ey) in &[face.right_eye, face.left_eye] {
                    let d = (((xf - ex) / rx).powi(2) + ((yf - (ey + dy_off)) / ry).powi(2)).sqrt();
                    let t = (1.0 - d).clamp(0.0, 1.0);
                    m = m.max(t * t * (3.0 - 2.0 * t));
                }
                if m <= 0.01 {
                    continue;
                }
                let i = (y * w + x) * 4;
                let r = px[i] as f32;
                let g = px[i + 1] as f32;
                let b = px[i + 2] as f32;
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                // Soft warmth-preserving gamma lift (no chalky bright crescent patch).
                if luma < 14.0 {
                    continue;
                }
                let blend = m * strength;
                let gain = 1.0 + 0.30 * blend * (1.0 - luma / 255.0);
                px[i] = (r * gain * 1.02).clamp(0.0, 255.0) as u8;
                px[i + 1] = (g * gain).clamp(0.0, 255.0) as u8;
                px[i + 2] = (b * gain * 0.96).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Gentle skin micro-contrast clarity polish (`Clear`).
fn apply_clear_polish(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    let src = px.to_vec();
    let step = (w.min(h) / 360).clamp(1, 2) as isize;
    for face in faces {
        let (x0, y0, x1, y1) = skin_box_bounds(face.bounds, w, h);
        for y in y0..y1 {
            let yf = y as f32 / h as f32;
            for x in x0..x1 {
                let xf = x as f32 / w as f32;
                let m = face_skin_oval(xf, yf, face.bounds) * strength;
                if m <= 0.01 {
                    continue;
                }
                let i = (y * w + x) * 4;
                let mut blur = [0.0f32; 3];
                for &(dx, dy) in &[(-step, 0), (step, 0), (0, -step), (0, step)] {
                    let nx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                    let ny = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                    let ni = (ny * w + nx) * 4;
                    blur[0] += src[ni] as f32;
                    blur[1] += src[ni + 1] as f32;
                    blur[2] += src[ni + 2] as f32;
                }
                for c in 0..3 {
                    let orig = src[i + c] as f32;
                    let high = orig - blur[c] * 0.25;
                    let out = orig + high * 0.35 * m + 4.0 * m;
                    px[i + c] = out.clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

/// Applies `filter` directly in-place onto `frame` at full strength (`1.0`).
pub fn apply_filter(frame: &mut Frame, faces: &[Face], filter: FaceFilter) {
    apply_filter_with_strength(frame, faces, filter, 1.0);
}

/// Applies `filter` directly in-place onto `frame` with configurable `strength`.
pub fn apply_filter_with_strength(
    frame: &mut Frame,
    faces: &[Face],
    filter: FaceFilter,
    strength: f32,
) {
    if faces.is_empty() {
        return;
    }
    let s = if strength.is_finite() {
        strength.clamp(0.1, 1.5)
    } else {
        1.0
    };
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    if w == 0 || h == 0 {
        return;
    }
    match filter {
        FaceFilter::Spotlight => apply_spotlight(frame.pixels_mut(), w, h, faces, s),
        FaceFilter::Blur => apply_privacy_blur(frame.pixels_mut(), w, h, faces, s),
        FaceFilter::Smooth => apply_bilateral_smooth(frame.pixels_mut(), w, h, faces, 0.78 * s),
        FaceFilter::Whiten => apply_whiten(frame.pixels_mut(), w, h, faces, s),
        FaceFilter::Eyes => apply_eye_enhance(frame.pixels_mut(), w, h, faces, s),
        FaceFilter::EyeContact => {
            apply_eye_contact(frame.pixels_mut(), w, h, faces, s, None);
        }
        FaceFilter::Beauty => {
            let px = frame.pixels_mut();
            apply_bilateral_smooth(px, w, h, faces, 0.68 * s);
            apply_whiten(px, w, h, faces, 0.72 * s);
            apply_eye_enhance(px, w, h, faces, 0.85 * s);
        }
    }
}

fn apply_spotlight(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    for y in 0..h {
        let yf = y as f32 / h as f32;
        for x in 0..w {
            let xf = x as f32 / w as f32;
            let mask = faces
                .iter()
                .fold(0.0f32, |m, f| m.max(oval_mask(xf, yf, f.bounds, 1.35)));
            let gain = 1.0 + strength * (mask * 0.63 - 0.38);
            let i = (y * w + x) * 4;
            for c in 0..3 {
                px[i + c] = (px[i + c] as f32 * gain).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn apply_privacy_blur(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    let block = ((w.min(h) / 48).clamp(8, 20) as f32 * strength).round().max(3.0) as usize;
    let src = px.to_vec();
    for face in faces {
        let b = face.bounds;
        let (x0, y0, x1, y1) = box_bounds(b, 0.22, w, h);
        let mut by = y0;
        while by < y1 {
            let ey = (by + block).min(y1);
            let mut bx = x0;
            while bx < x1 {
                let ex = (bx + block).min(x1);
                let mut sum = [0u32; 3];
                let mut n = 0u32;
                for y in by..ey {
                    for x in bx..ex {
                        let i = (y * w + x) * 4;
                        sum[0] += src[i] as u32;
                        sum[1] += src[i + 1] as u32;
                        sum[2] += src[i + 2] as u32;
                        n += 1;
                    }
                }
                if n > 0 {
                    let avg = [
                        sum[0] as f32 / n as f32,
                        sum[1] as f32 / n as f32,
                        sum[2] as f32 / n as f32,
                    ];
                    for y in by..ey {
                        let yf = y as f32 / h as f32;
                        for x in bx..ex {
                            let xf = x as f32 / w as f32;
                            let m = oval_mask(xf, yf, b, 1.2);
                            if m <= 0.01 {
                                continue;
                            }
                            let i = (y * w + x) * 4;
                            for c in 0..3 {
                                let orig = src[i + c] as f32;
                                px[i + c] = (orig + (avg[c] - orig) * m).clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                }
                bx = ex;
            }
            by = ey;
        }
    }
}

/// Edge-preserving two-ring Gaussian bilateral filter inside each face skin
/// oval (extending over forehead). Skips eyes, lips, and dark hair/beard so
/// skin looks silky while brows, lashes, lips, and stubble stay crisp.
fn apply_bilateral_smooth(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    let src = px.to_vec();
    let sigma_color = 30.0f32;
    let inv_two_sigma_c2 = 1.0 / (2.0 * sigma_color * sigma_color);
    let r1 = (w.min(h) / 480).clamp(1, 2) as isize;
    let r2 = r1 * 2;
    let offsets: [(isize, isize, f32); 13] = [
        (0, 0, 1.0),
        (-r1, 0, 0.85),
        (r1, 0, 0.85),
        (0, -r1, 0.85),
        (0, r1, 0.85),
        (-r1, -r1, 0.68),
        (r1, -r1, 0.68),
        (-r1, r1, 0.68),
        (r1, r1, 0.68),
        (-r2, 0, 0.45),
        (r2, 0, 0.45),
        (0, -r2, 0.45),
        (0, r2, 0.45),
    ];

    for face in faces {
        let b = face.bounds;
        let (x0, y0, x1, y1) = skin_box_bounds(b, w, h);
        for y in y0..y1 {
            let yf = y as f32 / h as f32;
            for x in x0..x1 {
                let xf = x as f32 / w as f32;
                let base_mask = face_skin_oval(xf, yf, b);
                if base_mask <= 0.01 {
                    continue;
                }
                let ci = (y * w + x) * 4;
                let cr = src[ci] as f32;
                let cg = src[ci + 1] as f32;
                let cb = src[ci + 2] as f32;
                let c_luma = 0.2126 * cr + 0.7152 * cg + 0.0722 * cb;
                // Preserve dark eyebrows, beard hair, and hairlines.
                let hair_fade = ((c_luma - 28.0) / 28.0).clamp(0.0, 1.0);
                if hair_fade <= 0.01 {
                    continue;
                }
                let protect = feature_protect_mask(xf, yf, face);
                let blend = (base_mask * (1.0 - protect) * hair_fade * strength).clamp(0.0, 1.0);
                if blend <= 0.01 {
                    continue;
                }
                let mut wr = 0.0f32;
                let mut wg = 0.0f32;
                let mut wb = 0.0f32;
                let mut wsum = 0.0f32;
                for (dx, dy, spatial_w) in offsets {
                    let nx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                    let ny = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                    let ni = (ny * w + nx) * 4;
                    let nr = src[ni] as f32;
                    let ng = src[ni + 1] as f32;
                    let nb = src[ni + 2] as f32;
                    let dr = nr - cr;
                    let dg = ng - cg;
                    let db = nb - cb;
                    let dist2 = dr * dr + dg * dg + db * db;
                    let weight = spatial_w * (-dist2 * inv_two_sigma_c2).exp();
                    wr += nr * weight;
                    wg += ng * weight;
                    wb += nb * weight;
                    wsum += weight;
                }
                if wsum > 1e-4 {
                    px[ci] = (cr + (wr / wsum - cr) * blend).clamp(0.0, 255.0) as u8;
                    px[ci + 1] = (cg + (wg / wsum - cg) * blend).clamp(0.0, 255.0) as u8;
                    px[ci + 2] = (cb + (wb / wsum - cb) * blend).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

/// CapCut-style warmth-preserving skin brightening + targeted teeth whitening.
/// Preserves natural golden skin hue (never pushes blue above green on warm or
/// brown skin) and covers the forehead without touching hair, eyes, or lips.
fn apply_whiten(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    for face in faces {
        let b = face.bounds;
        let (x0, y0, x1, y1) = skin_box_bounds(b, w, h);
        let fw = (b[2] - b[0]).max(0.02);
        let fh = (b[3] - b[1]).max(0.02);
        for y in y0..y1 {
            let yf = y as f32 / h as f32;
            for x in x0..x1 {
                let xf = x as f32 / w as f32;
                let base_mask = face_skin_oval(xf, yf, b);
                if base_mask <= 0.01 {
                    continue;
                }
                let i = (y * w + x) * 4;
                let mut r = px[i] as f32 / 255.0;
                let mut g = px[i + 1] as f32 / 255.0;
                let mut bl = px[i + 2] as f32 / 255.0;
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * bl;

                // Skin brightening: blend soft screen lift with warmth-preserving
                // gain so skin gets brighter and clearer without turning pinkish-grey
                // or overly orange/saturated on warm and brown skin tones.
                let protect = feature_protect_mask(xf, yf, face);
                let hair_fade = ((luma - 0.13) / 0.14).clamp(0.0, 1.0);
                let skin_mask = base_mask * (1.0 - protect) * hair_fade * strength;
                if skin_mask > 0.01 {
                    let lift = (1.0 - luma) * 0.22 * skin_mask;
                    let gain = (luma + lift) / luma.max(1e-4);
                    let mr = r * gain;
                    let mg = g * (1.0 + (gain - 1.0) * 0.96);
                    let mb = bl * (1.0 + (gain - 1.0) * 0.92);
                    let s_amt = 0.13 * skin_mask;
                    let sr = r + (1.0 - r) * s_amt;
                    let sg = g + (1.0 - g) * s_amt;
                    let sb = bl + (1.0 - bl) * s_amt;
                    r = (mr * 0.50 + sr * 0.50).clamp(0.0, 1.0);
                    g = (mg * 0.50 + sg * 0.50).clamp(0.0, 1.0);
                    bl = (mb * 0.50 + sb * 0.50).clamp(0.0, 1.0);
                }

                // Teeth whitening: strictly inside mouth ellipse, only bright low-red
                // pixels (teeth), gently reducing yellow tint without touching lips.
                let mdx = (xf - face.mouth.0) / (fw * 0.22).max(0.01);
                let mdy = (yf - face.mouth.1) / (fh * 0.10).max(0.01);
                let md = (mdx * mdx + mdy * mdy).sqrt();
                if md < 1.0 {
                    let red_excess = (r - g.max(bl)).max(0.0);
                    let tooth_gate = ((luma - 0.32) / 0.25).clamp(0.0, 1.0)
                        * (1.0 - (red_excess / 0.14).clamp(0.0, 1.0));
                    let tm = (1.0 - md) * tooth_gate * strength;
                    if tm > 0.01 {
                        let lift = (1.0 - luma) * 0.30 * tm;
                        let yellow = (((r + g) * 0.5) - bl).max(0.0);
                        r = (r + lift - yellow * 0.25 * tm).clamp(0.0, 1.0);
                        g = (g + lift - yellow * 0.12 * tm).clamp(0.0, 1.0);
                        bl = (bl + lift + yellow * 0.38 * tm).clamp(0.0, 1.0);
                    }
                }

                px[i] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
                px[i + 1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
                px[i + 2] = (bl * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Eye brighten, crisp catchlight contrast, and subtle radial enlargement
/// anchored directly on the BlazeFace `right_eye` and `left_eye` landmarks.
fn apply_eye_enhance(px: &mut [u8], w: usize, h: usize, faces: &[Face], strength: f32) {
    let src = px.to_vec();
    for face in faces {
        let eye_dist = face.eye_distance().max((face.bounds[2] - face.bounds[0]) * 0.36);
        let radius_x = (eye_dist * 0.32).clamp(0.015, 0.12);
        let radius_y = radius_x * 0.72 * (w as f32 / h.max(1) as f32).clamp(0.5, 2.0);
        let enlarge = 0.08 * strength; // gentle CapCut-style ~8% radial eye enlargement

        for &(ex, ey) in &[face.right_eye, face.left_eye] {
            if !(0.0..=1.0).contains(&ex) || !(0.0..=1.0).contains(&ey) {
                continue;
            }
            let x0 = (((ex - radius_x).max(0.0)) * w as f32) as usize;
            let y0 = (((ey - radius_y).max(0.0)) * h as f32) as usize;
            let x1 = (((ex + radius_x).min(1.0)) * w as f32).ceil() as usize;
            let y1 = (((ey + radius_y).min(1.0)) * h as f32).ceil() as usize;
            let x1 = x1.min(w);
            let y1 = y1.min(h);

            for y in y0..y1 {
                let yf = y as f32 / h as f32;
                for x in x0..x1 {
                    let xf = x as f32 / w as f32;
                    let nx = (xf - ex) / radius_x;
                    let ny = (yf - ey) / radius_y;
                    let r = (nx * nx + ny * ny).sqrt();
                    if r >= 1.0 {
                        continue;
                    }
                    // Smooth radial warp pulls pixels gently outward near the eye center.
                    let pull = 1.0 - enlarge * (1.0 - r * r);
                    let sx = (ex + (xf - ex) * pull).clamp(0.0, 1.0) * (w - 1) as f32;
                    let sy = (ey + (yf - ey) * pull).clamp(0.0, 1.0) * (h - 1) as f32;
                    let sampled = sample_bilinear(&src, w, h, sx, sy);

                    // Brighten sclera & iris gently, deepen dark pupil slightly for crisp pop.
                    let falloff = (1.0 - r) * strength;
                    let luma = 0.2126 * sampled[0] + 0.7152 * sampled[1] + 0.0722 * sampled[2];
                    let gain = if luma > 0.25 {
                        1.0 + 0.20 * falloff
                    } else {
                        1.0 - 0.08 * falloff
                    };
                    let i = (y * w + x) * 4;
                    for c in 0..3 {
                        let base = src[i + c] as f32 / 255.0;
                        let enhanced = (sampled[c] * gain).clamp(0.0, 1.0);
                        let out = base + (enhanced - base) * falloff.clamp(0.0, 1.0);
                        px[i + c] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }
}

fn apply_eye_contact_tracked(
    frame: &mut Frame,
    faces: &[Face],
    strength: f32,
    gaze: &mut EyeGazeSmoother,
) -> bool {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    gaze.offsets.truncate(faces.len());
    if w < 43 || h < 50 || faces.is_empty() {
        return false;
    }
    let s = if strength.is_finite() {
        strength.clamp(0.1, 1.5)
    } else {
        1.0
    };
    apply_eye_contact(frame.pixels_mut(), w, h, faces, s, Some(gaze))
}

/// Pixel-space geometric gaze correction: computes eye distance, roll angle,
/// and socket ellipses in square pixel coordinates (zero aspect-ratio shear on
/// 9:16 portrait or 16:9 landscape video!). Uses robust `p98 - p10` eye
/// contrast so shadowed open eyes are never mistaken for blinks, locates each
/// eye's bright sclera centroid + dark iris centroid, and shifts the iris
/// smoothly toward the center of the visible eyeball without fake glints.
fn apply_eye_contact(
    px: &mut [u8],
    w: usize,
    h: usize,
    faces: &[Face],
    strength: f32,
    mut smoother: Option<&mut EyeGazeSmoother>,
) -> bool {
    if w < 43 || h < 50 || faces.is_empty() { return false; }
    let mut changed = false;
    let src = px.to_vec();
    let wf = w as f32;
    let hf = h as f32;

    for (face_idx, face) in faces.iter().enumerate() {
        let re_px = (face.right_eye.0 * wf, face.right_eye.1 * hf);
        let le_px = (face.left_eye.0 * wf, face.left_eye.1 * hf);
        let dx_eye = le_px.0 - re_px.0;
        let dy_eye = le_px.1 - re_px.1;
        let eye_dist_px = (dx_eye * dx_eye + dy_eye * dy_eye)
            .sqrt()
            .max((face.bounds[2] - face.bounds[0]) * wf * 0.36);
        let rx_px = (eye_dist_px * 0.24).clamp(6.0, wf * 0.14);
        let ry_px = (rx_px * 0.56).clamp(4.0, hf * 0.08);
        let angle = dy_eye.atan2(dx_eye.max(1e-3));
        let (sin_a, cos_a) = angle.sin_cos();

        let det_r = detect_iris_shift_px(&src, w, h, re_px, rx_px, ry_px, cos_a, sin_a);
        let det_l = detect_iris_shift_px(&src, w, h, le_px, rx_px, ry_px, cos_a, sin_a);

        // Enforce binocular coherence (Hering's Law): real off-axis gaze rotates
        // both eyes in the same direction. If one shadowed eye returns the opposite
        // horizontal sign (e.g., from a specular catchlight), follow the stronger
        // sclera-confidence eye instead of pulling both eyes apart (wall-eyed).
        let (coupled_r, coupled_l) = match (det_r, det_l) {
            (Some((rx_s, ry_s, rc)), Some((lx_s, ly_s, lc))) => {
                if rx_s * lx_s < -0.5 {
                    let best = if lc >= rc { (lx_s, ly_s) } else { (rx_s, ry_s) };
                    (Some(best), Some(best))
                } else {
                    let mx = (rx_s * rc + lx_s * lc) / (rc + lc).max(1e-4);
                    let my = (ry_s * rc + ly_s * lc) / (rc + lc).max(1e-4);
                    (
                        Some((rx_s * 0.60 + mx * 0.40, ry_s * 0.60 + my * 0.40)),
                        Some((lx_s * 0.60 + mx * 0.40, ly_s * 0.60 + my * 0.40)),
                    )
                }
            }
            (Some((rx_s, ry_s, _)), None) => (Some((rx_s, ry_s)), None),
            (None, Some((lx_s, ly_s, _))) => (None, Some((lx_s, ly_s))),
            (None, None) => (None, None),
        };

        let (shift_r, shift_l) = match smoother.as_deref_mut() {
            Some(s) => s.smooth_face(face_idx, coupled_r, coupled_l),
            None => (
                coupled_r.unwrap_or((0.0, 0.0)),
                coupled_l.unwrap_or((0.0, 0.0)),
            ),
        };

        for ((ex_px, ey_px), (ox_px, oy_px)) in [(re_px, shift_r), (le_px, shift_l)] {
            let mag = (ox_px * ox_px + oy_px * oy_px).sqrt();
            if mag < 0.25 || ex_px < 0.0 || ex_px >= wf || ey_px < 0.0 || ey_px >= hf {
                continue;
            }
            let bound_r = rx_px.max(ry_px) * 1.25;
            let x0 = (ex_px - bound_r).max(0.0) as usize;
            let y0 = (ey_px - bound_r).max(0.0) as usize;
            let x1 = (ex_px + bound_r).ceil().min(wf) as usize;
            let y1 = (ey_px + bound_r).ceil().min(hf) as usize;
            let warp_gain = strength.clamp(0.1, 1.35);

            for y in y0..y1 {
                for x in x0..x1 {
                    let dx = x as f32 - ex_px;
                    let dy = y as f32 - ey_px;
                    // Rotate inside square pixel coordinates (zero shear!).
                    let lx = (dx * cos_a + dy * sin_a) / rx_px;
                    let ly = (-dx * sin_a + dy * cos_a) / ry_px;
                    let r2 = lx * lx + ly * ly;
                    if r2 >= 1.0 {
                        continue;
                    }
                    // Quartic falloff `(1 - r^2)^2` peaks at a 32% gentler spatial
                    // derivative than smoothstep, preventing stretched catchlights
                    // and diagonal sclera shear while still fading cleanly to zero.
                    let t = (1.0 - r2).clamp(0.0, 1.0);
                    let fall = t * t;
                    let warp = fall * warp_gain;
                    let sx = (x as f32 - ox_px * warp).clamp(0.0, wf - 1.0);
                    let sy = (y as f32 - oy_px * warp).clamp(0.0, hf - 1.0);
                    let sampled = sample_bilinear(&src, w, h, sx, sy);

                    // Write the smoothly warped pixel directly (`fall == 0` at the
                    // boundary so there is no seam and no ghosted double-exposure).
                    let i = (y * w + x) * 4;
                    for c in 0..3 {
                        let value = (sampled[c] * 255.0).round().clamp(0.0, 255.0) as u8;
                        changed |= value != src[i + c];
                        px[i + c] = value;
                    }
                }
            }
        }
    }
    changed
}

/// Detects `(shift_x_px, shift_y_px, sclera_confidence)` in square pixels needed
/// to steer the dark iris toward the center of the visible white sclera (straight
/// at the camera). Filters out narrow specular catchlights inside the iris so
/// real sclera patches dominate, and returns `None` on closed/blinking eyes.
#[allow(clippy::too_many_arguments)]
fn detect_iris_shift_px(
    src: &[u8],
    w: usize,
    h: usize,
    center_px: (f32, f32),
    rx_px: f32,
    ry_px: f32,
    cos_a: f32,
    sin_a: f32,
) -> Option<(f32, f32, f32)> {
    let (ex, ey) = center_px;
    let wf = w as f32;
    let hf = h as f32;
    if ex < 0.0 || ex >= wf || ey < 0.0 || ey >= hf {
        return None;
    }
    let bound_r = rx_px.max(ry_px) * 1.15;
    let x0 = (ex - bound_r).max(0.0) as usize;
    let y0 = (ey - bound_r).max(0.0) as usize;
    let x1 = (ex + bound_r).ceil().min(wf) as usize;
    let y1 = (ey + bound_r).ceil().min(hf) as usize;

    let mut lumas = Vec::with_capacity(((x1 - x0) * (y1 - y0)).min(8192));
    let mut samples: Vec<(usize, usize, f32, f32)> = Vec::with_capacity(lumas.capacity());
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = x as f32 - ex;
            let dy = y as f32 - ey;
            let lx = (dx * cos_a + dy * sin_a) / rx_px;
            let ly = (-dx * sin_a + dy * cos_a) / ry_px;
            // Stay inside the eyeball slit: excludes upper brow/lash shadow and
            // wet specular reflections on the lower eyelid rim.
            if lx * lx + ly * ly > 0.85 || ly < -0.55 || ly > 0.48 {
                continue;
            }
            let i = (y * w + x) * 4;
            let r = src[i] as f32 / 255.0;
            let g = src[i + 1] as f32 / 255.0;
            let b = src[i + 2] as f32 / 255.0;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let sat = r.max(g).max(b) - r.min(g).min(b);
            lumas.push(luma);
            samples.push((x, y, luma, sat));
        }
    }
    if lumas.len() < 16 {
        return None;
    }
    lumas.sort_by(|a, b| a.total_cmp(b));
    let n = lumas.len();
    let p_dark = lumas[(n as f32 * 0.10) as usize];
    let p_light = lumas[((n as f32 * 0.97) as usize).min(n - 1)];
    let span = p_light - p_dark;
    // Robust blink guard: works in dim side lighting while rejecting flat eyelids.
    if span < 0.14 {
        return None;
    }
    let dark_thresh = p_dark + span * 0.28;
    let light_thresh = p_light - span * 0.30;
    let nbr_step = ((rx_px * 0.08).round() as isize).clamp(1, 5);
    let nbr_luma = |px_x: usize, px_y: usize| -> f32 {
        let mut sum = 0.0f32;
        for &(ox, oy) in &[(-nbr_step, 0), (nbr_step, 0), (0, -nbr_step), (0, nbr_step)] {
            let nx = (px_x as isize + ox).clamp(0, w as isize - 1) as usize;
            let ny = (px_y as isize + oy).clamp(0, h as isize - 1) as usize;
            let ni = (ny * w + nx) * 4;
            sum += (0.2126 * src[ni] as f32
                + 0.7152 * src[ni + 1] as f32
                + 0.0722 * src[ni + 2] as f32)
                / 255.0;
        }
        sum * 0.25
    };

    let mut ix = 0.0f32;
    let mut iy = 0.0f32;
    let mut iw = 0.0f32;
    let mut sx_sum = 0.0f32;
    let mut sy_sum = 0.0f32;
    let mut sw = 0.0f32;

    for (x, y, luma, sat) in samples {
        let xf = x as f32;
        let yf = y as f32;
        if luma <= dark_thresh {
            let depth = ((dark_thresh - luma) / span.max(1e-4)).clamp(0.0, 1.0);
            let wt = depth * depth;
            ix += xf * wt;
            iy += yf * wt;
            iw += wt;
        } else if luma >= light_thresh && sat < 0.26 {
            // Suppress narrow specular glints on a dark iris (real sclera stays
            // bright across its local neighborhood).
            if nbr_luma(x, y) < light_thresh * 0.85 {
                continue;
            }
            let bright = ((luma - light_thresh) / span.max(1e-4)).clamp(0.0, 1.0);
            let wt = bright + 0.1;
            sx_sum += xf * wt;
            sy_sum += yf * wt;
            sw += wt;
        }
    }
    if iw <= 1e-4 {
        return None;
    }
    let iris_x = ix / iw;
    let iris_y = iy / iw;
    let sclera_frac = (sw / n as f32).clamp(0.0, 1.0);
    let conf = (span * (0.05 + sclera_frac * 4.0)).max(0.01);
    let (target_x, target_y) = if sw > 0.5 {
        let scx = sx_sum / sw;
        let scy = sy_sum / sw;
        (ex * 0.45 + scx * 0.55, ey * 0.72 + scy * 0.28)
    } else {
        (ex, ey)
    };
    // Keep warp strictly Jacobian-safe (`max_x * 1.54 / rx_px <= 0.31`) so
    // catchlights never stretch and eye corners never fold or shear.
    let max_x = rx_px * 0.20;
    let max_y = ry_px * 0.16;
    Some((
        (target_x - iris_x).clamp(-max_x, max_x),
        (target_y - iris_y).clamp(-max_y, max_y),
        conf,
    ))
}

pub(crate) fn sample_bilinear(src: &[u8], w: usize, h: usize, sx: f32, sy: f32) -> [f32; 3] {
    let x0 = sx.floor() as usize;
    let y0 = sy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = sx - x0 as f32;
    let fy = sy - y0 as f32;
    let mut out = [0.0f32; 3];
    for c in 0..3 {
        let p00 = src[(y0 * w + x0) * 4 + c] as f32;
        let p10 = src[(y0 * w + x1) * 4 + c] as f32;
        let p01 = src[(y1 * w + x0) * 4 + c] as f32;
        let p11 = src[(y1 * w + x1) * 4 + c] as f32;
        let top = p00 * (1.0 - fx) + p10 * fx;
        let bot = p01 * (1.0 - fx) + p11 * fx;
        out[c] = (top * (1.0 - fy) + bot * fy) / 255.0;
    }
    out
}

/// Mask returning `1.0` near eyes and lips so skin smoothing/whitening leaves
/// facial features crisp.
pub(crate) fn feature_protect_mask(x: f32, y: f32, face: &Face) -> f32 {
    let fw = (face.bounds[2] - face.bounds[0]).max(0.02);
    let fh = (face.bounds[3] - face.bounds[1]).max(0.02);
    let erx = (fw * 0.17).max(0.01);
    let ery = (fh * 0.08).max(0.01);
    let mrx = (fw * 0.23).max(0.01);
    let mry = (fh * 0.10).max(0.01);
    let ellipse = |px: f32, py: f32, rx: f32, ry: f32| {
        let d = (((x - px) / rx).powi(2) + ((y - py) / ry).powi(2)).sqrt();
        (1.0 - (d - 0.65) / 0.45).clamp(0.0, 1.0)
    };
    ellipse(face.right_eye.0, face.right_eye.1, erx, ery)
        .max(ellipse(face.left_eye.0, face.left_eye.1, erx, ery))
        .max(ellipse(face.mouth.0, face.mouth.1, mrx, mry))
}

fn box_bounds(b: [f32; 4], pad: f32, w: usize, h: usize) -> (usize, usize, usize, usize) {
    let bw = (b[2] - b[0]).max(0.01);
    let bh = (b[3] - b[1]).max(0.01);
    let x0 = (((b[0] - bw * pad).max(0.0)) * w as f32) as usize;
    let y0 = (((b[1] - bh * pad).max(0.0)) * h as f32) as usize;
    let x1 = (((b[2] + bw * pad).min(1.0)) * w as f32).ceil() as usize;
    let y1 = (((b[3] + bh * pad).min(1.0)) * h as f32).ceil() as usize;
    (x0.min(w), y0.min(h), x1.min(w), y1.min(h))
}

/// Bounds expanded upward over the forehead for skin retouch passes.
pub(crate) fn skin_box_bounds(b: [f32; 4], w: usize, h: usize) -> (usize, usize, usize, usize) {
    let bw = (b[2] - b[0]).max(0.01);
    let bh = (b[3] - b[1]).max(0.01);
    let x0 = (((b[0] - bw * 0.12).max(0.0)) * w as f32) as usize;
    let y0 = (((b[1] - bh * 0.30).max(0.0)) * h as f32) as usize;
    let x1 = (((b[2] + bw * 0.12).min(1.0)) * w as f32).ceil() as usize;
    let y1 = (((b[3] + bh * 0.08).min(1.0)) * h as f32).ceil() as usize;
    (x0.min(w), y0.min(h), x1.min(w), y1.min(h))
}

/// Smooth feathered face skin mask that extends above the eyebrows to cover the
/// forehead naturally (while hair guards fade out on dark hair/beard pixels).
pub(crate) fn face_skin_oval(x: f32, y: f32, b: [f32; 4]) -> f32 {
    let bh = (b[3] - b[1]).max(0.01);
    let extended = [b[0], (b[1] - bh * 0.24).max(0.0), b[2], b[3]];
    let cx = (extended[0] + extended[2]) * 0.5;
    let cy = (extended[1] + extended[3]) * 0.5;
    let rx = ((extended[2] - extended[0]) * 0.56).max(0.01);
    let ry = ((extended[3] - extended[1]) * 0.54).max(0.01);
    let d = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
    let t = (1.0 - ((d - 0.62) / 0.44)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn oval_mask(x: f32, y: f32, b: [f32; 4], scale: f32) -> f32 {
    let cx = (b[0] + b[2]) * 0.5;
    let cy = (b[1] + b[3]) * 0.5;
    let rx = ((b[2] - b[0]) * 0.5 * scale).max(0.01);
    let ry = ((b[3] - b[1]) * 0.5 * scale).max(0.01);
    let dx = (x - cx) / rx;
    let dy = (y - cy) / ry;
    let d = (dx * dx + dy * dy).sqrt();
    (1.0 - ((d - 0.72) / 0.33)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_face() -> Face {
        Face {
            bounds: [0.25, 0.15, 0.75, 0.85],
            right_eye: (0.40, 0.38),
            left_eye: (0.60, 0.38),
            nose: (0.50, 0.54),
            mouth: (0.50, 0.70),
            sure: 0.99,
        }
    }

    fn skin_frame(w: u32, h: u32) -> Frame {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                // Slightly warm skin tone with fine checkerboard noise inside the face.
                let noise: i16 = if (x + y) % 2 == 0 { 10 } else { -10 };
                px[i] = (205 + noise).clamp(0, 255) as u8;
                px[i + 1] = (172 + noise).clamp(0, 255) as u8;
                px[i + 2] = (132 + noise).clamp(0, 255) as u8;
                px[i + 3] = 255;
            }
        }
        Frame::from_rgba(w, h, px).expect("frame")
    }

    #[test]
    fn whiten_lifts_skin_and_reduces_yellow_without_touching_corners() {
        let mut frame = skin_frame(120, 120);
        let corner_before = frame.pixels()[0..3].to_vec();
        let cheek_idx = (60 * 120 + 42) * 4;
        let luma_before = frame.pixels()[cheek_idx] as f32 * 0.2126
            + frame.pixels()[cheek_idx + 1] as f32 * 0.7152
            + frame.pixels()[cheek_idx + 2] as f32 * 0.0722;
        apply_filter(&mut frame, &[test_face()], FaceFilter::Whiten);
        let luma_after = frame.pixels()[cheek_idx] as f32 * 0.2126
            + frame.pixels()[cheek_idx + 1] as f32 * 0.7152
            + frame.pixels()[cheek_idx + 2] as f32 * 0.0722;
        assert!(luma_after > luma_before + 3.0, "expected whiten lift: {luma_before} -> {luma_after}");
        assert_eq!(&frame.pixels()[0..3], corner_before.as_slice());
    }

    #[test]
    fn bilateral_smooth_reduces_cheek_noise_and_keeps_corners_untouched() {
        let mut frame = skin_frame(120, 120);
        let corner_before = frame.pixels()[0..3].to_vec();
        let diff_before = (frame.pixels()[(60 * 120 + 40) * 4] as i32
            - frame.pixels()[(60 * 120 + 41) * 4] as i32)
            .abs();
        apply_filter(&mut frame, &[test_face()], FaceFilter::Smooth);
        let diff_after = (frame.pixels()[(60 * 120 + 40) * 4] as i32
            - frame.pixels()[(60 * 120 + 41) * 4] as i32)
            .abs();
        assert!(diff_after < diff_before, "expected cheek smoothing: {diff_before} -> {diff_after}");
        assert_eq!(&frame.pixels()[0..3], corner_before.as_slice());
    }

    #[test]
    fn eye_enhance_brightens_eye_region_selectively() {
        let mut frame = skin_frame(120, 120);
        let corner_before = frame.pixels()[0..3].to_vec();
        let eye_idx = ((0.38 * 120.0) as usize * 120 + (0.40 * 120.0) as usize) * 4;
        let before = frame.pixels()[eye_idx] as u32
            + frame.pixels()[eye_idx + 1] as u32
            + frame.pixels()[eye_idx + 2] as u32;
        apply_filter(&mut frame, &[test_face()], FaceFilter::Eyes);
        let after = frame.pixels()[eye_idx] as u32
            + frame.pixels()[eye_idx + 1] as u32
            + frame.pixels()[eye_idx + 2] as u32;
        assert!(after > before, "expected eye brighten: {before} -> {after}");
        assert_eq!(&frame.pixels()[0..3], corner_before.as_slice());
    }

    fn iris_centroid_x(frame: &Frame, center: (f32, f32), r_norm: f32) -> f32 {
        let (w, h) = (frame.width() as usize, frame.height() as usize);
        let px = frame.pixels();
        let mut num = 0.0f32;
        let mut den = 0.0f32;
        for y in 0..h {
            let yf = y as f32 / h as f32;
            for x in 0..w {
                let xf = x as f32 / w as f32;
                let d = ((xf - center.0).powi(2) + (yf - center.1).powi(2)).sqrt();
                if d > r_norm {
                    continue;
                }
                let i = (y * w + x) * 4;
                let luma = (px[i] as f32 + px[i + 1] as f32 + px[i + 2] as f32) / (3.0 * 255.0);
                // Measure actual dark iris/pupil pixels (not surrounding skin).
                let dark = (0.35 - luma).max(0.0);
                num += xf * dark;
                den += dark;
            }
        }
        num / den.max(1e-5)
    }

    #[test]
    fn eye_contact_recenters_off_axis_irises_and_skips_closed_eyes() {
        let (w, h) = (200u32, 200u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let f = test_face();
        // Draw bright sclera ellipses with dark pupils looking noticeably RIGHT (+0.025).
        for y in 0..h {
            let yf = y as f32 / h as f32;
            for x in 0..w {
                let xf = x as f32 / w as f32;
                let i = ((y * w + x) * 4) as usize;
                let mut rgb = [180u8, 150, 128];
                for &(ex, ey) in &[f.right_eye, f.left_eye] {
                    let s_dist = (((xf - ex) / 0.048).powi(2) + ((yf - ey) / 0.026).powi(2)).sqrt();
                    if s_dist < 1.0 {
                        rgb = [242, 240, 238];
                    }
                    let p_dist =
                        (((xf - (ex + 0.020)) / 0.015).powi(2) + ((yf - ey) / 0.015).powi(2)).sqrt();
                    if p_dist < 1.0 {
                        rgb = [25, 22, 22];
                    }
                }
                px[i..i + 3].copy_from_slice(&rgb);
                px[i + 3] = 255;
            }
        }
        let mut frame = Frame::from_rgba(w, h, px).expect("frame");
        let corner_before = frame.pixels()[0..3].to_vec();
        let before_err = (iris_centroid_x(&frame, f.right_eye, 0.055) - f.right_eye.0).abs();

        let mut smoother = EyeGazeSmoother::default();
        assert!(apply_eye_contact_tracked(&mut frame, &[f], 1.0, &mut smoother));
        let after_err = (iris_centroid_x(&frame, f.right_eye, 0.055) - f.right_eye.0).abs();
        assert!(
            after_err < before_err - 0.002,
            "expected iris shifted toward center: before_err={before_err:.4}, after_err={after_err:.4}"
        );
        assert_eq!(&frame.pixels()[0..3], corner_before.as_slice());

        // Blink guard: flat skin frame must remain untouched.
        let flat = Frame::from_rgba(w, h, vec![180u8; (w * h * 4) as usize]).expect("flat");
        let mut closed = flat.clone();
        assert!(!apply_eye_contact_tracked(&mut closed, &[f], 1.0, &mut smoother));
        assert_eq!(closed.pixels(), flat.pixels());
    }

    #[test]
    fn eye_contact_enforces_binocular_coherence_on_dim_catchlight() {
        let (w, h) = (240u32, 240u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let f = test_face();
        for y in 0..h {
            let yf = y as f32 / h as f32;
            for x in 0..w {
                let xf = x as f32 / w as f32;
                let i = ((y * w + x) * 4) as usize;
                let mut rgb = [85u8, 60, 50];
                // Right-side eye (viewer right) has clear wide white sclera on the right
                // (subject looking LEFT -> needs +x shift).
                let le = f.left_eye;
                if (((xf - le.0) / 0.055).powi(2) + ((yf - le.1) / 0.030).powi(2)).sqrt() < 1.0 {
                    rgb = [225, 222, 220];
                    if (((xf - (le.0 - 0.022)) / 0.018).powi(2) + ((yf - le.1) / 0.018).powi(2)).sqrt() < 1.0 {
                        rgb = [18, 16, 16];
                    }
                }
                // Left-side eye (viewer left) is shadowed with a misleading bright spot on the LEFT.
                let re = f.right_eye;
                if (((xf - re.0) / 0.055).powi(2) + ((yf - re.1) / 0.030).powi(2)).sqrt() < 1.0 {
                    rgb = [24, 20, 20];
                    if (((xf - (re.0 - 0.036)) / 0.012).powi(2) + ((yf - re.1) / 0.012).powi(2)).sqrt() < 1.0 {
                        rgb = [180, 185, 190];
                    }
                }
                px[i..i + 3].copy_from_slice(&rgb);
                px[i + 3] = 255;
            }
        }
        let mut frame = Frame::from_rgba(w, h, px).expect("frame");
        let re_before = iris_centroid_x(&frame, f.right_eye, 0.06);
        let le_before = iris_centroid_x(&frame, f.left_eye, 0.06);
        apply_filter_with_strength(&mut frame, &[f], FaceFilter::EyeContact, 1.0);
        let re_after = iris_centroid_x(&frame, f.right_eye, 0.06);
        let le_after = iris_centroid_x(&frame, f.left_eye, 0.06);
        // Both eyes must move right (+x), never diverging apart!
        assert!(le_after > le_before + 0.001, "viewer-right eye should shift right: {le_before:.4} -> {le_after:.4}");
        assert!(re_after >= re_before - 0.0005, "viewer-left eye must not diverge left: {re_before:.4} -> {re_after:.4}");
    }

    #[test]
    fn padded_frames_cover_vfr_phone_clip_duration() {
        // Real regression from `video_20261219_112817.mp4` (`5625/187` fps, 7.519344 s).
        let fps = 5625.0 / 187.0;
        let source_dur = 7.519344;
        let frames = padded_target_frames(source_dur, fps);
        let out_dur = frames as f64 / fps;
        assert!(
            out_dur > source_dur + 0.03,
            "padded duration {out_dur:.6}s must exceed source {source_dur:.6}s"
        );
    }

    #[test]
    fn skin_retouch_sliders_modify_targeted_regions_safely() {
        let mut frame = skin_frame(120, 120);
        // Paint a small dark blemish on the left cheek and dark under-eye band.
        let blemish_idx = (60 * 120 + 42) * 4;
        frame.pixels_mut()[blemish_idx..blemish_idx + 3].copy_from_slice(&[145, 118, 88]);
        let under_eye_idx = ((0.44 * 120.0) as usize * 120 + (0.40 * 120.0) as usize) * 4;
        frame.pixels_mut()[under_eye_idx..under_eye_idx + 3].copy_from_slice(&[120, 110, 115]);
        let corner_before = frame.pixels()[0..3].to_vec();
        let blemish_before = frame.pixels()[blemish_idx];
        let under_eye_before = frame.pixels()[under_eye_idx];

        let params = SkinRetouch {
            clear: 0.4,
            smooth: 0.6,
            whitening: 0.4,
            blemishes: 1.0,
            even: 0.5,
            plump: 0.6,
            smile_lines: 0.5,
            dark_circles: 1.0,
            eye_brighten: 0.0,
            eye_contact: 0.0,
        };
        apply_retouch(&mut frame, &[test_face()], params);

        assert!(
            frame.pixels()[blemish_idx] > blemish_before + 10,
            "blemish should lift: {blemish_before} -> {}",
            frame.pixels()[blemish_idx]
        );
        assert!(
            frame.pixels()[under_eye_idx] > under_eye_before + 10,
            "under-eye should brighten: {under_eye_before} -> {}",
            frame.pixels()[under_eye_idx]
        );
        assert_eq!(&frame.pixels()[0..3], corner_before.as_slice());
    }
}
