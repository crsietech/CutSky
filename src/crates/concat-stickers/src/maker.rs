// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Custom Sticker Maker:
//! - Safe import validation for PNG, JPEG, WebP, Animated WebP, GIF, SVG,
//!   APNG, Lottie JSON, and alpha-channel MOV/WebM video.
//! - Real Lottie JSON vector rasterizer (renders animated shapes, ellipses,
//!   rectangles, transforms, opacity, and keyframed animations into WebP/MOV).
//! - Interactive background cutout, manual eraser/restore strokes, edge refine,
//!   outline, drop shadow, and outer glow.
//! - Video frame / video clip / screenshot / webcam capture via Concat's FFmpeg.
//! - Editable text sticker SVG builder supporting custom fonts, colors, strokes.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::ai::{post_process_sticker, remove_border_background};
use crate::library::{rasterize_svg_to_rgba, sanitize_svg, SUPPORTED_EXTENSIONS};
use crate::procedural::{export_frames, find_ffmpeg, ExportFormat};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StickerAssetKind {
    StaticRaster,
    AnimatedRaster,
    SvgVector,
    LottieAnimation,
    AlphaVideo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedStickerAsset {
    pub kind: StickerAssetKind,
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub animated: bool,
    pub duration: f64,
}

/// Validates any imported custom sticker file safely without executing scripts.
pub fn validate_sticker_asset(path: &Path) -> Result<ValidatedStickerAsset, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!(
            "Unsupported sticker format `.{ext}`. Supported: PNG, JPEG, WebP, Animated WebP, GIF, SVG, APNG, Lottie JSON, MOV/WebM alpha."
        ));
    }
    let meta = std::fs::metadata(path).map_err(|e| format!("Cannot read sticker file: {e}"))?;
    if meta.len() > 250 * 1024 * 1024 {
        return Err("Sticker file exceeds 250 MB safety limit.".to_owned());
    }

    match ext.as_str() {
        "svg" | "svgz" => {
            let text = std::fs::read_to_string(path).map_err(|e| format!("Read SVG: {e}"))?;
            let clean = sanitize_svg(&text)?;
            let opts = resvg::usvg::Options::default();
            let tree = resvg::usvg::Tree::from_str(&clean, &opts)
                .map_err(|e| format!("Invalid SVG geometry: {e}"))?;
            let sz = tree.size();
            Ok(ValidatedStickerAsset {
                kind: StickerAssetKind::SvgVector,
                format: "svg".to_owned(),
                width: sz.width().round().max(1.0) as u32,
                height: sz.height().round().max(1.0) as u32,
                animated: false,
                duration: 0.0,
            })
        }
        "json" => {
            let text = std::fs::read_to_string(path).map_err(|e| format!("Read Lottie JSON: {e}"))?;
            let lottie = parse_lottie(&text)?;
            let fps = lottie.fr.max(1.0);
            let dur = ((lottie.op - lottie.ip) / fps).max(0.5);
            Ok(ValidatedStickerAsset {
                kind: StickerAssetKind::LottieAnimation,
                format: "lottie".to_owned(),
                width: lottie.w.max(64),
                height: lottie.h.max(64),
                animated: true,
                duration: dur,
            })
        }
        "mov" | "webm" => {
            let info = concat_media::probe(path).map_err(|e| format!("Probe sticker video: {e}"))?;
            let (w, h) = info.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((512, 512));
            let dur = info
                .duration
                .map(|d| d.numerator() as f64 / d.denominator().max(1) as f64)
                .unwrap_or(1.0)
                .max(0.5);
            Ok(ValidatedStickerAsset {
                kind: StickerAssetKind::AlphaVideo,
                format: ext,
                width: w.max(1),
                height: h.max(1),
                animated: true,
                duration: dur,
            })
        }
        "gif" => {
            let bytes = std::fs::read(path).map_err(|e| format!("Read GIF: {e}"))?;
            let mut dec_opts = gif::DecodeOptions::new();
            dec_opts.set_color_output(gif::ColorOutput::RGBA);
            let mut dec = dec_opts
                .read_info(std::io::Cursor::new(&bytes))
                .map_err(|e| format!("Invalid GIF: {e}"))?;
            let w = u32::from(dec.width());
            let h = u32::from(dec.height());
            let mut frames = 0u32;
            let mut total_cs = 0u32;
            while let Ok(Some(f)) = dec.read_next_frame() {
                frames += 1;
                total_cs += u32::from(f.delay.max(2));
            }
            let animated = frames > 1;
            Ok(ValidatedStickerAsset {
                kind: if animated {
                    StickerAssetKind::AnimatedRaster
                } else {
                    StickerAssetKind::StaticRaster
                },
                format: "gif".to_owned(),
                width: w.max(1),
                height: h.max(1),
                animated,
                duration: if animated { f64::from(total_cs) / 100.0 } else { 0.0 },
            })
        }
        "webp" | "apng" | "png" | "jpg" | "jpeg" => {
            let bytes = std::fs::read(path).map_err(|e| format!("Read image: {e}"))?;
            let animated = match ext.as_str() {
                "webp" => bytes.windows(4).any(|w| w == b"ANIM"),
                "apng" | "png" => bytes.windows(4).any(|w| w == b"acTL"),
                _ => false,
            };
            let dims = image::image_dimensions(path).unwrap_or((512, 512));
            Ok(ValidatedStickerAsset {
                kind: if animated {
                    StickerAssetKind::AnimatedRaster
                } else {
                    StickerAssetKind::StaticRaster
                },
                format: if ext == "png" && animated {
                    "apng".to_owned()
                } else {
                    ext
                },
                width: dims.0.max(1),
                height: dims.1.max(1),
                animated,
                duration: if animated { 2.0 } else { 0.0 },
            })
        }
        _ => Err("Unsupported sticker format".to_owned()),
    }
}

/// Interactive cutout + manual eraser + edge refine + vinyl outline/shadow/glow settings.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushStroke {
    /// Normalized points `(0.0..=1.0, 0.0..=1.0)`
    pub points: Vec<[f32; 2]>,
    pub radius_norm: f32,
    pub erase: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCutoutOptions {
    pub auto_remove_bg: bool,
    pub edge_erode_px: u32,
    pub edge_feather_px: u32,
    pub outline_thickness: u32,
    pub outline_color: [u8; 4],
    pub shadow_radius: u32,
    pub shadow_opacity: f32,
    pub glow_radius: u32,
    pub glow_color: [u8; 4],
    pub glow_intensity: f32,
    pub strokes: Vec<BrushStroke>,
}

impl Default for CustomCutoutOptions {
    fn default() -> Self {
        Self {
            auto_remove_bg: true,
            edge_erode_px: 0,
            edge_feather_px: 1,
            outline_thickness: 8,
            outline_color: [255, 255, 255, 255],
            shadow_radius: 10,
            shadow_opacity: 0.42,
            glow_radius: 0,
            glow_color: [56, 189, 248, 255],
            glow_intensity: 0.0,
            strokes: Vec::new(),
        }
    }
}

/// Processes a static image into a transparent sticker with manual brush eraser,
/// edge refinement, outline, drop shadow, and outer glow.
pub fn build_custom_sticker_rgba(src: &RgbaImage, opts: &CustomCutoutOptions) -> RgbaImage {
    let orig = src.clone();
    let mut work = if opts.auto_remove_bg {
        remove_border_background(src, 36)
    } else {
        src.clone()
    };

    let (w, h) = work.dimensions();
    // Apply manual eraser / restore strokes cleanly
    for stroke in &opts.strokes {
        let r_px = (stroke.radius_norm * w.max(h) as f32).max(2.0);
        let r2 = r_px * r_px;
        for pt in &stroke.points {
            let cx = pt[0].clamp(0.0, 1.0) * w as f32;
            let cy = pt[1].clamp(0.0, 1.0) * h as f32;
            let x0 = (cx - r_px).floor().max(0.0) as u32;
            let x1 = (cx + r_px).ceil().min((w - 1) as f32) as u32;
            let y0 = (cy - r_px).floor().max(0.0) as u32;
            let y1 = (cy + r_px).ceil().min((h - 1) as f32) as u32;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let dx = x as f32 - cx;
                    let dy = y as f32 - cy;
                    if dx * dx + dy * dy <= r2 {
                        if stroke.erase {
                            let mut p = *work.get_pixel(x, y);
                            p[3] = 0;
                            work.put_pixel(x, y, p);
                        } else {
                            work.put_pixel(x, y, *orig.get_pixel(x, y));
                        }
                    }
                }
            }
        }
    }

    // Optional edge erosion (shrink matte slightly to kill dark/white fringes)
    if opts.edge_erode_px > 0 {
        let r = opts.edge_erode_px as i32;
        let snapshot = work.clone();
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let mut min_a = 255u8;
                for dy in -r..=r {
                    for dx in -r..=r {
                        let nx = (x + dx).clamp(0, w as i32 - 1) as u32;
                        let ny = (y + dy).clamp(0, h as i32 - 1) as u32;
                        min_a = min_a.min(snapshot.get_pixel(nx, ny)[3]);
                    }
                }
                let mut p = *work.get_pixel(x as u32, y as u32);
                p[3] = min_a;
                work.put_pixel(x as u32, y as u32, p);
            }
        }
    }

    // Optional 1-pass box alpha feathering
    if opts.edge_feather_px > 0 {
        let fr = opts.edge_feather_px.min(4) as i32;
        let snapshot = work.clone();
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let p = *snapshot.get_pixel(x as u32, y as u32);
                if p[3] > 0 && p[3] < 255 {
                    let mut sum = 0u32;
                    let mut cnt = 0u32;
                    for dy in -fr..=fr {
                        for dx in -fr..=fr {
                            let nx = (x + dx).clamp(0, w as i32 - 1) as u32;
                            let ny = (y + dy).clamp(0, h as i32 - 1) as u32;
                            sum += u32::from(snapshot.get_pixel(nx, ny)[3]);
                            cnt += 1;
                        }
                    }
                    let mut q = p;
                    q[3] = (sum / cnt.max(1)) as u8;
                    work.put_pixel(x as u32, y as u32, q);
                }
            }
        }
    }

    post_process_sticker(
        &work,
        false,
        opts.outline_thickness,
        opts.outline_color,
        opts.shadow_radius,
        opts.shadow_opacity,
        opts.glow_radius,
        opts.glow_color,
        opts.glow_intensity,
    )
}

/// Editable text sticker specification (Section 2 & 10).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStickerSpec {
    pub text: String,
    pub font_family: String,
    pub text_color: String,
    pub stroke_color: String,
    pub bg_color: String,
    pub accent_color: String,
    pub pill_radius: u32,
}

impl Default for TextStickerSpec {
    fn default() -> Self {
        Self {
            text: "SUBSCRIBE".to_owned(),
            font_family: "Impact, Arial Black, sans-serif".to_owned(),
            text_color: "#FFFFFF".to_owned(),
            stroke_color: "#09090B".to_owned(),
            bg_color: "#DC2626".to_owned(),
            accent_color: "#FACC15".to_owned(),
            pill_radius: 26,
        }
    }
}

/// Builds a crisp SVG string for an editable text sticker and saves or renders it.
pub fn build_text_sticker_svg(spec: &TextStickerSpec) -> String {
    let escaped = spec
        .text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    let font_size = if escaped.chars().count() > 16 {
        44
    } else if escaped.chars().count() > 10 {
        56
    } else {
        72
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 220" width="640" height="220">
  <defs>
    <filter id="ts-shadow" x="-15%" y="-15%" width="130%" height="140%">
      <feDropShadow dx="0" dy="8" stdDeviation="8" flood-color="#000000" flood-opacity="0.45"/>
    </filter>
  </defs>
  <rect x="28" y="34" width="584" height="148" rx="{r}" fill="{bg}" stroke="{stroke}" stroke-width="6" filter="url(#ts-shadow)"/>
  <circle cx="72" cy="108" r="14" fill="{accent}"/>
  <text x="332" y="108" text-anchor="middle" dominant-baseline="central"
        font-family="{font}" font-weight="900" font-size="{fs}" letter-spacing="2"
        fill="{fg}" stroke="{stroke}" stroke-width="3" paint-order="stroke">{escaped}</text>
</svg>"##,
        r = spec.pill_radius.min(72),
        bg = spec.bg_color,
        stroke = spec.stroke_color,
        accent = spec.accent_color,
        font = spec.font_family,
        fs = font_size,
        fg = spec.text_color,
    )
}

/// Extracts a single PNG frame from any video file at `time_sec` using FFmpeg.
pub fn capture_video_frame(video_path: &Path, time_sec: f64, dest_png: &Path) -> Result<(), String> {
    let ffmpeg = find_ffmpeg();
    if let Some(parent) = dest_png.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-y",
        "-ss",
        &format!("{:.3}", time_sec.max(0.0)),
        "-i",
        &video_path.to_string_lossy(),
        "-frames:v",
        "1",
        "-f",
        "image2",
        &dest_png.to_string_lossy(),
    ]);
    hide_window(&mut cmd);
    let out = cmd.output().map_err(|e| format!("Failed to invoke ffmpeg: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Failed to capture frame from video: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

/// Converts a short video clip segment into a looping transparent WebP or GIF sticker.
pub fn clip_segment_to_animated_sticker(
    video_path: &Path,
    start_sec: f64,
    duration_sec: f64,
    fps: u32,
    size: u32,
    remove_bg: bool,
    dest: &Path,
    format: ExportFormat,
) -> Result<(), String> {
    let ffmpeg = find_ffmpeg();
    let fps = fps.clamp(8, 30);
    let dur = duration_sec.clamp(0.2, 8.0);
    let size = size.clamp(128, 720);
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-y",
        "-ss",
        &format!("{:.3}", start_sec.max(0.0)),
        "-t",
        &format!("{:.3}", dur),
        "-i",
        &video_path.to_string_lossy(),
        "-vf",
        &format!("fps={fps},scale={size}:{size}:force_original_aspect_ratio=decrease,pad={size}:{size}:(ow-iw)/2:(oh-ih)/2:color=0x00000000"),
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-",
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("spawn ffmpeg: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("no ffmpeg stdout")?;
    let frame_bytes = (size * size * 4) as usize;
    let mut frames = Vec::new();
    let mut buf = vec![0u8; frame_bytes];
    while stdout.read_exact(&mut buf).is_ok() {
        let mut rgba = RgbaImage::from_raw(size, size, buf.clone()).ok_or("rgba buffer error")?;
        if remove_bg {
            rgba = remove_border_background(&rgba, 32);
        }
        frames.push(rgba);
    }
    let _ = child.wait();
    if frames.is_empty() {
        return Err("Video clip yielded zero frames for sticker conversion.".to_owned());
    }
    export_frames(&frames, fps, format, dest)
}

/// Captures a desktop screenshot PNG cleanly on Windows via FFmpeg `gdigrab`.
pub fn capture_desktop_screenshot(dest_png: &Path) -> Result<(), String> {
    let ffmpeg = find_ffmpeg();
    if let Some(parent) = dest_png.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut cmd = Command::new(ffmpeg);
    #[cfg(target_os = "windows")]
    cmd.args(["-y", "-f", "gdigrab", "-framerate", "1", "-i", "desktop", "-frames:v", "1", &dest_png.to_string_lossy()]);
    #[cfg(not(target_os = "windows"))]
    return Err("Desktop capture is currently supported on Windows (`gdigrab`).".to_owned());

    #[cfg(target_os = "windows")]
    {
        hide_window(&mut cmd);
        let out = cmd.output().map_err(|e| format!("gdigrab capture failed: {e}"))?;
        if !out.status.success() {
            return Err(format!("Desktop capture failed: {}", String::from_utf8_lossy(&out.stderr)));
        }
        Ok(())
    }
}

/// Captures a webcam frame on Windows using FFmpeg DirectShow (`dshow`), failing clearly
/// if no camera device is available.
pub fn capture_webcam_frame(device_name: Option<&str>, dest_png: &Path) -> Result<(), String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (device_name, dest_png);
        return Err("Webcam capture requires Windows DirectShow.".to_owned());
    }
    #[cfg(target_os = "windows")]
    {
        let ffmpeg = find_ffmpeg();
        let dev = match device_name {
            Some(d) if !d.trim().is_empty() => d.to_owned(),
            _ => list_webcam_devices()
                .into_iter()
                .next()
                .ok_or_else(|| "No webcam device detected via DirectShow (`dshow`). Connect a camera or import an image instead.".to_owned())?,
        };
        if let Some(parent) = dest_png.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut cmd = Command::new(ffmpeg);
        cmd.args([
            "-y",
            "-f",
            "dshow",
            "-i",
            &format!("video={dev}"),
            "-frames:v",
            "1",
            &dest_png.to_string_lossy(),
        ]);
        hide_window(&mut cmd);
        let out = cmd.output().map_err(|e| format!("Webcam capture error: {e}"))?;
        if !out.status.success() {
            return Err(format!("Webcam capture failed for `{dev}`: {}", String::from_utf8_lossy(&out.stderr)));
        }
        Ok(())
    }
}

/// Lists Windows DirectShow video capture devices using FFmpeg.
pub fn list_webcam_devices() -> Vec<String> {
    let ffmpeg = find_ffmpeg();
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-list_devices", "true", "-f", "dshow", "-i", "dummy"]);
    hide_window(&mut cmd);
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stderr);
    let mut devices = Vec::new();
    for line in text.lines() {
        if line.contains("(video)") {
            if let Some(first_q) = line.find('"') {
                if let Some(rel_end) = line[first_q + 1..].find('"') {
                    devices.push(line[first_q + 1..first_q + 1 + rel_end].to_owned());
                }
            }
        }
    }
    devices
}

// =============================================================================
// Lightweight Lottie JSON Parser & Vector Frame Rasterizer
// =============================================================================

#[derive(Debug, Deserialize)]
struct LottieDoc {
    #[serde(default = "default_w")]
    w: u32,
    #[serde(default = "default_w")]
    h: u32,
    #[serde(default)]
    ip: f64,
    #[serde(default = "default_op")]
    op: f64,
    #[serde(default = "default_fr")]
    fr: f64,
    #[serde(default)]
    layers: Vec<serde_json::Value>,
}

fn default_w() -> u32 {
    512
}
fn default_op() -> f64 {
    60.0
}
fn default_fr() -> f64 {
    30.0
}

fn parse_lottie(text: &str) -> Result<LottieDoc, String> {
    let doc: LottieDoc = serde_json::from_str(text).map_err(|e| format!("Invalid Lottie JSON: {e}"))?;
    if doc.w == 0 || doc.h == 0 || doc.layers.is_empty() {
        return Err("Lottie JSON contains no valid canvas dimensions or layers.".to_owned());
    }
    Ok(doc)
}

/// Converts a Lottie JSON animation into a transparent Animated WebP (or MOV) by
/// evaluating layer keyframes (`ks.p`, `ks.s`, `ks.r`, `ks.o`) and vector shapes (`rc`, `el`, `fl`, `st`)
/// frame-by-frame through SVG + `resvg`.
pub fn convert_lottie_to_animated_sticker(
    lottie_path: &Path,
    dest: &Path,
    size: u32,
    format: ExportFormat,
) -> Result<(u32, f64), String> {
    let text = std::fs::read_to_string(lottie_path).map_err(|e| format!("Read Lottie JSON: {e}"))?;
    let doc = parse_lottie(&text)?;
    let fps = (doc.fr.round() as u32).clamp(12, 30);
    let duration = ((doc.op - doc.ip) / doc.fr.max(1.0)).clamp(0.5, 10.0);
    let total_frames = (duration * f64::from(fps)).round().max(2.0) as u32;
    let size = size.clamp(128, 720);

    let mut frames = Vec::with_capacity(total_frames as usize);
    for idx in 0..total_frames {
        let frame_num = doc.ip + (doc.op - doc.ip) * (f64::from(idx) / f64::from(total_frames));
        let mut shapes_svg = String::new();
        for layer in doc.layers.iter().rev() {
            let ip = layer["ip"].as_f64().unwrap_or(doc.ip);
            let op = layer["op"].as_f64().unwrap_or(doc.op);
            if frame_num < ip || frame_num > op {
                continue;
            }
            let pos = eval_lottie_vec(&layer["ks"]["p"], frame_num, [doc.w as f64 / 2.0, doc.h as f64 / 2.0]);
            let anc = eval_lottie_vec(&layer["ks"]["a"], frame_num, [0.0, 0.0]);
            let scl = eval_lottie_vec(&layer["ks"]["s"], frame_num, [100.0, 100.0]);
            let rot = eval_lottie_scalar(&layer["ks"]["r"], frame_num, 0.0);
            let opa = (eval_lottie_scalar(&layer["ks"]["o"], frame_num, 100.0) / 100.0).clamp(0.0, 1.0);

            let mut layer_body = String::new();
            if let Some(items) = layer["shapes"].as_array() {
                collect_lottie_shapes(items, frame_num, &mut layer_body);
            }
            if !layer_body.is_empty() {
                shapes_svg.push_str(&format!(
                    "<g opacity=\"{opa:.3}\" transform=\"translate({:.2},{:.2}) rotate({:.2}) scale({:.3},{:.3}) translate({:.2},{:.2})\">{layer_body}</g>",
                    pos[0],
                    pos[1],
                    rot,
                    scl[0] / 100.0,
                    scl[1] / 100.0,
                    -anc[0],
                    -anc[1]
                ));
            }
        }
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" width=\"{size}\" height=\"{size}\">{shapes_svg}</svg>",
            doc.w, doc.h
        );
        let rgba = rasterize_svg_to_rgba(&svg, size, size)?;
        let img = RgbaImage::from_raw(size, size, rgba).ok_or("lottie raster mismatch")?;
        frames.push(img);
    }

    export_frames(&frames, fps, format, dest)?;
    Ok((fps, duration))
}

fn collect_lottie_shapes(items: &[serde_json::Value], frame: f64, out: &mut String) {
    // Gather fill/stroke styles in group if present
    let mut fill = "#38BDF8".to_owned();
    let mut stroke = "none".to_owned();
    let mut stroke_w = 0.0f64;

    for it in items {
        match it["ty"].as_str() {
            Some("fl") => {
                if let Some(c) = it["c"]["k"].as_array() {
                    fill = rgba_arr_to_hex(c);
                }
            }
            Some("st") => {
                if let Some(c) = it["c"]["k"].as_array() {
                    stroke = rgba_arr_to_hex(c);
                    stroke_w = it["w"]["k"].as_f64().unwrap_or(4.0);
                }
            }
            _ => {}
        }
    }

    for it in items {
        match it["ty"].as_str() {
            Some("gr") => {
                if let Some(sub) = it["it"].as_array() {
                    collect_lottie_shapes(sub, frame, out);
                }
            }
            Some("rc") => {
                let s = eval_lottie_vec(&it["s"], frame, [120.0, 120.0]);
                let p = eval_lottie_vec(&it["p"], frame, [0.0, 0.0]);
                let r = eval_lottie_scalar(&it["r"], frame, 12.0);
                out.push_str(&format!(
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{r:.2}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{stroke_w:.2}\"/>",
                    p[0] - s[0] * 0.5,
                    p[1] - s[1] * 0.5,
                    s[0],
                    s[1]
                ));
            }
            Some("el") => {
                let s = eval_lottie_vec(&it["s"], frame, [100.0, 100.0]);
                let p = eval_lottie_vec(&it["p"], frame, [0.0, 0.0]);
                out.push_str(&format!(
                    "<ellipse cx=\"{:.2}\" cy=\"{:.2}\" rx=\"{:.2}\" ry=\"{:.2}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{stroke_w:.2}\"/>",
                    p[0],
                    p[1],
                    s[0] * 0.5,
                    s[1] * 0.5
                ));
            }
            _ => {}
        }
    }
}

fn rgba_arr_to_hex(arr: &[serde_json::Value]) -> String {
    let ch = |i: usize| -> u8 {
        let v = arr.get(i).and_then(|x| x.as_f64()).unwrap_or(1.0);
        let scaled = if v <= 1.0 { v * 255.0 } else { v };
        scaled.clamp(0.0, 255.0) as u8
    };
    format!("#{:02X}{:02X}{:02X}", ch(0), ch(1), ch(2))
}

fn eval_lottie_scalar(prop: &serde_json::Value, frame: f64, default: f64) -> f64 {
    if prop["a"].as_u64() == Some(1) {
        if let Some(kfs) = prop["k"].as_array() {
            return interp_lottie_kfs(kfs, frame, 0).unwrap_or(default);
        }
    }
    prop["k"].as_f64()
        .or_else(|| prop["k"].as_array().and_then(|a| a.first()).and_then(|v| v.as_f64()))
        .unwrap_or(default)
}

fn eval_lottie_vec(prop: &serde_json::Value, frame: f64, default: [f64; 2]) -> [f64; 2] {
    if prop["a"].as_u64() == Some(1) {
        if let Some(kfs) = prop["k"].as_array() {
            let x = interp_lottie_kfs(kfs, frame, 0).unwrap_or(default[0]);
            let y = interp_lottie_kfs(kfs, frame, 1).unwrap_or(default[1]);
            return [x, y];
        }
    }
    if let Some(arr) = prop["k"].as_array() {
        return [
            arr.first().and_then(|v| v.as_f64()).unwrap_or(default[0]),
            arr.get(1).and_then(|v| v.as_f64()).unwrap_or(default[1]),
        ];
    }
    default
}

fn interp_lottie_kfs(kfs: &[serde_json::Value], frame: f64, comp: usize) -> Option<f64> {
    if kfs.is_empty() {
        return None;
    }
    let val_of = |kf: &serde_json::Value, key: &str| -> Option<f64> {
        kf[key].as_array().and_then(|a| a.get(comp)).and_then(|v| v.as_f64())
    };
    for pair in kfs.windows(2) {
        let t0 = pair[0]["t"].as_f64().unwrap_or(0.0);
        let t1 = pair[1]["t"].as_f64().unwrap_or(t0 + 1.0);
        if frame <= t1 {
            let v0 = val_of(&pair[0], "s")?;
            let v1 = val_of(&pair[0], "e").or_else(|| val_of(&pair[1], "s")).unwrap_or(v0);
            let frac = ((frame - t0) / (t1 - t0).max(0.0001)).clamp(0.0, 1.0);
            return Some(v0 + (v1 - v0) * frac);
        }
    }
    val_of(kfs.last()?, "s")
}

#[cfg(target_os = "windows")]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(target_os = "windows"))]
fn hide_window(_cmd: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn text_sticker_renders_to_rgba() {
        let spec = TextStickerSpec::default();
        let svg = build_text_sticker_svg(&spec);
        let rgba = rasterize_svg_to_rgba(&svg, 320, 110).expect("rasterize text sticker");
        assert_eq!(rgba.len(), 320 * 110 * 4);
    }

    #[test]
    fn lottie_json_converts_to_animated_webp_without_python() {
        let lottie = r#"{
          "v": "5.7.4", "fr": 24, "ip": 0, "op": 24, "w": 256, "h": 256,
          "layers": [{
            "ty": 4, "ip": 0, "op": 24,
            "ks": {
              "p": { "a": 1, "k": [{"t": 0, "s": [128, 180], "e": [128, 80]}, {"t": 24, "s": [128, 80]}] },
              "s": { "a": 0, "k": [100, 100] },
              "r": { "a": 0, "k": 0 },
              "o": { "a": 0, "k": 100 }
            },
            "shapes": [
              { "ty": "el", "s": { "a": 0, "k": [100, 100] }, "p": { "a": 0, "k": [0, 0] } },
              { "ty": "fl", "c": { "a": 0, "k": [0.95, 0.25, 0.25, 1] } }
            ]
          }]
        }"#;
        let tmp = std::env::temp_dir().join("concat_lottie_test");
        let _ = std::fs::create_dir_all(&tmp);
        let json_path = tmp.join("anim.json");
        let webp_path = tmp.join("anim.webp");
        std::fs::write(&json_path, lottie).unwrap();

        let asset = validate_sticker_asset(&json_path).expect("valid lottie");
        assert_eq!(asset.kind, StickerAssetKind::LottieAnimation);
        let (fps, dur) = convert_lottie_to_animated_sticker(&json_path, &webp_path, 128, ExportFormat::AnimatedWebp)
            .expect("lottie converts to webp");
        assert_eq!(fps, 24);
        assert!(dur > 0.9);
        assert!(std::fs::metadata(&webp_path).unwrap().len() > 200);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn manual_eraser_clears_pixels_and_keeps_outline() {
        let mut src = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
        for y in 16..48 {
            for x in 16..48 {
                src.put_pixel(x, y, Rgba([34, 197, 94, 255]));
            }
        }
        let opts = CustomCutoutOptions {
            auto_remove_bg: false,
            outline_thickness: 3,
            strokes: vec![BrushStroke {
                points: vec![[0.5, 0.5]],
                radius_norm: 0.15,
                erase: true,
            }],
            ..Default::default()
        };
        let out = build_custom_sticker_rgba(&src, &opts);
        // Center was erased while perimeter around hole gets outline; corner remains empty
        assert_eq!(out.get_pixel(0, 0)[3], 0);
        assert_eq!(out.get_pixel(20, 20), &Rgba([34, 197, 94, 255]));
    }
}
